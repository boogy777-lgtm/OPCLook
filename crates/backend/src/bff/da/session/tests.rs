//! Exercise the real Ronbb client/server COM boundary on Windows CI without
//! requiring registration, an external server, or writes to a physical device.
use super::*;
use opc_classic_types::{
    Error, ErrorCode, Result as NativeResult, Timestamp, Value as Native, ValueType,
};
use opc_da_bindings::{
    client::{ClientItemHandle, ServerStatus},
    server::{
        DaGroupService, DaServer, DaService, ServerAddedItem, ServerItemResult as Reply,
        ServerSample,
    },
};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct State {
    add_sizes: Vec<usize>,
    validations: Vec<(usize, bool)>,
    remove_sizes: Vec<usize>,
    reject_remove: Option<u32>,
    fail_remove: bool,
    activity: Vec<(bool, usize)>,
    reads: Vec<DataSource>,
    removed: Vec<u32>,
    closed: Vec<u32>,
    value: i32,
}

#[derive(Default)]
struct TestServer(Arc<Mutex<State>>);

impl DaService for TestServer {
    fn status(&self) -> NativeResult<ServerStatus> {
        Err(Error::from_code(ErrorCode::NOT_IMPLEMENTED))
    }
    fn error_string(&self, _: ErrorCode, _: u32) -> NativeResult<String> {
        Err(Error::from_code(ErrorCode::NOT_IMPLEMENTED))
    }
    fn add_group(&self, _: u32, _: GroupOptions) -> NativeResult<Arc<dyn DaGroupService>> {
        Ok(Arc::new(Self(self.0.clone())))
    }
    fn remove_group(&self, group: u32, _: bool) -> NativeResult<()> {
        self.0.lock().unwrap().closed.push(group);
        Ok(())
    }
}

impl DaGroupService for TestServer {
    fn add_items(&self, items: &[NativeItem]) -> NativeResult<Vec<Reply<ServerAddedItem>>> {
        self.0.lock().unwrap().add_sizes.push(items.len());
        if items.iter().any(|item| item.item_id == "call failure") {
            return Err(Error::from_code(ErrorCode::UNEXPECTED));
        }
        Ok(items
            .iter()
            .map(|item| {
                let handle = match item.item_id.as_str() {
                    "rejected" => return Reply::failure(ErrorCode::INVALID_ARGUMENT),
                    "alias" | "same handle" => 77,
                    "another alias" | "another handle" => 78,
                    _ => !item.client_handle.0,
                };
                Reply::success(ServerAddedItem {
                    server_handle: ServerItemHandle::from_raw(handle),
                    canonical_data_type: ValueType::I32,
                    access_rights: opc_da_abi::OPC_READABLE | OPC_WRITEABLE,
                    blob: Vec::new(),
                })
            })
            .collect())
    }

    fn validate_items(
        &self,
        items: &[NativeItem],
        update_blob: bool,
    ) -> NativeResult<Vec<Reply<ServerAddedItem>>> {
        self.0
            .lock()
            .unwrap()
            .validations
            .push((items.len(), update_blob));
        Ok(items
            .iter()
            .map(|item| {
                if item.item_id == "bad" {
                    return Reply::failure(ErrorCode::INVALID_ARGUMENT);
                }
                Reply::success(ServerAddedItem {
                    server_handle: ServerItemHandle::from_raw(0),
                    canonical_data_type: ValueType::I32,
                    access_rights: opc_da_abi::OPC_READABLE,
                    blob: Vec::new(),
                })
            })
            .collect())
    }

    fn remove_items(&self, handles: &[ServerItemHandle]) -> NativeResult<Vec<Reply<()>>> {
        let mut state = self.0.lock().unwrap();
        state.remove_sizes.push(handles.len());
        if state.fail_remove {
            return Err(Error::from_code(ErrorCode::UNEXPECTED));
        }
        Ok(handles
            .iter()
            .map(|h| {
                if state.reject_remove == Some(h.raw()) {
                    return Reply::failure(ErrorCode::INVALID_ARGUMENT);
                }
                state.removed.push(h.raw());
                Reply::success(())
            })
            .collect())
    }

    fn set_active(
        &self,
        handles: &[ServerItemHandle],
        active: bool,
    ) -> NativeResult<Vec<Reply<()>>> {
        self.0
            .lock()
            .unwrap()
            .activity
            .push((active, handles.len()));
        Ok(handles
            .iter()
            .map(|h| {
                if !h.raw() == 2 {
                    Reply::failure(ErrorCode::INVALID_ARGUMENT)
                } else {
                    Reply::success(())
                }
            })
            .collect())
    }
    fn set_client_handles(
        &self,
        _: &[(ServerItemHandle, ClientItemHandle)],
    ) -> NativeResult<Vec<Reply<()>>> {
        Err(Error::from_code(ErrorCode::NOT_IMPLEMENTED))
    }
    fn set_data_types(&self, _: &[(ServerItemHandle, ValueType)]) -> NativeResult<Vec<Reply<()>>> {
        Err(Error::from_code(ErrorCode::NOT_IMPLEMENTED))
    }

    fn read(
        &self,
        source: DataSource,
        handles: &[ServerItemHandle],
    ) -> NativeResult<Vec<Reply<ServerSample>>> {
        let mut state = self.0.lock().unwrap();
        state.reads.push(source);
        Ok(handles
            .iter()
            .map(|handle| {
                let client = !handle.raw();
                if client == 2 {
                    return Reply::failure(ErrorCode::INVALID_ARGUMENT);
                }
                Reply::success(ServerSample {
                    client_handle: ClientItemHandle(client),
                    quality: 0xC0C0,
                    timestamp: Timestamp::from_ticks(Timestamp::UNIX_EPOCH_TICKS + 1),
                    value: Native::I32(state.value),
                })
            })
            .collect())
    }

    fn write(&self, writes: &[(ServerItemHandle, Native)]) -> NativeResult<Vec<Reply<()>>> {
        Ok(writes
            .iter()
            .map(|(handle, value)| match value {
                Native::I32(v) if !handle.raw() == 1 => {
                    self.0.lock().unwrap().value = *v;
                    Reply::success(())
                }
                _ => Reply::failure(ErrorCode::TYPE_MISMATCH),
            })
            .collect())
    }
}

fn test_session<'a>(apartment: &'a ComApartment, service: &Arc<TestServer>) -> Session<'a> {
    let server = DaServer::new(service.clone());
    let client = DaClient::from_object(apartment, &server.object()).unwrap();
    let group = client.add_group(GroupOptions::new("")).unwrap();
    Session {
        subscription: None,
        epoch: Some(RequestId::FIRST),
        requested_ms: 100,
        group,
        client,
        items: HashMap::new(),
        server_handles: HashSet::new(),
        uncertain_adds: HashSet::new(),
        last_client_handle: 0,
    }
}

fn spec(key: ItemKey) -> ItemSpec {
    ItemSpec {
        ua_revision: 0,
        ua_expected: None,
        key,
        item_id: key.to_string(),
    }
}

#[test]
fn in_process_da_roundtrip_preserves_handle_error_source_and_cleanup() {
    let apartment = ComApartment::mta().unwrap();
    let service = Arc::new(TestServer::default());
    let mut session = test_session(&apartment, &service);
    let handle = session.group.state().unwrap().server_handle;
    let keys = [ItemKey::new(37).unwrap(), ItemKey::new(92).unwrap()];
    let (results, _) = session.add(&keys.map(spec));
    assert_eq!(results.len(), keys.len());
    for ((key, result), expected) in results.into_iter().zip(keys) {
        let info = result.unwrap();
        assert_eq!(key, expected);
        assert_eq!(info.type_id, Some(VarType::I4.0));
        assert_eq!(
            info.da_access_rights,
            Some(opc_da_abi::OPC_READABLE | OPC_WRITEABLE)
        );
        assert!(info.writable);
    }
    let write = |key| {
        session
            .write(&WriteRequest {
                ua_revision: 0,
                key,
                value: Value::I64(83),
                type_hint: None,
            })
            .unwrap()
    };
    let accepted = write(keys[0]);
    assert!(accepted.accepted());
    assert_eq!(accepted.raw, None);
    let rejected = write(keys[1]);
    assert_eq!(
        rejected.raw,
        Some(NativeWriteStatus::Da(ErrorCode::TYPE_MISMATCH.raw()))
    );
    for source in [DataSource::Device, DataSource::Cache] {
        let EventKind::Values { values } = session.read(&keys, source) else {
            panic!("missing values")
        };
        assert_eq!(values.len(), 2);
        let (key, good) = &values[0];
        assert_eq!(*key, keys[0]);
        assert_eq!(good.value, Value::I64(83));
        assert_eq!(good.quality, Quality::from_da(0xc0c0));
        assert_eq!(good.timestamp.unwrap().timestamp_subsec_nanos(), 100);
        assert!(
            matches!(values[1].1.reason,Some(BackendMsg::DaReadFailure {item:Some(code), ..}) if code==ErrorCode::INVALID_ARGUMENT.raw())
        );
    }
    assert!(session.remove(&keys).iter().all(|(_, r)| r.is_ok()));
    session.close().unwrap();
    let state = service.0.lock().unwrap();
    assert_eq!(state.add_sizes, [2]);
    assert_eq!(state.reads, [DataSource::Device, DataSource::Cache]);
    assert_eq!(state.removed, [!1u32, !2u32]);
    assert_eq!(state.closed, [handle]);
}

#[test]
fn packet_failures_keep_positions_retire_aliases_and_never_retry() {
    let apartment = ComApartment::mta().unwrap();
    let service = Arc::new(TestServer::default());
    let mut session = test_session(&apartment, &service);
    let mut input: Vec<_> = (1..=513).map(|n| spec(ItemKey::new(n).unwrap())).collect();
    input[1].item_id = "rejected".into();
    input[2].item_id = "bad\0id".into();
    input[3].item_id = "alias".into();
    input[7].item_id = "alias".into();
    input[256].item_id = "call failure".into();
    let (results, _) = session.add(&input);
    assert_eq!(service.0.lock().unwrap().add_sizes, [255, 256, 1]);
    assert_eq!(results.len(), input.len());
    for (i, ((key, result), expected)) in results.iter().zip(&input).enumerate() {
        assert_eq!(*key, expected.key);
        match i {
            1 => assert!(
                matches!(result, Err(BackendMsg::DaHresult {code, ..}) if *code == ErrorCode::INVALID_ARGUMENT.raw())
            ),
            2 => assert!(matches!(result, Err(BackendMsg::Raw(_)))),
            3 | 7 | 256..=511 => {
                assert!(matches!(result, Err(BackendMsg::DaOutcomeUnknown { .. })))
            }
            _ => assert!(result.is_ok()),
        }
        assert_eq!(session.items.contains_key(key), result.is_ok());
    }
    assert_eq!(session.items[&input[512].key].target.client, 512);
    assert_eq!(session.items[&input[512].key].target.server.raw(), !512u32);

    // Remove queued behind Add: an explicit rejection is safe to forget.
    // Neither an ambiguous handle nor a whole-call failure is a local row.
    let keys = [3, 1, 512, 256].map(|i| input[i].key);
    let removed = session.remove(&keys);
    assert_eq!(removed.len(), keys.len());
    for ((key, result), expected) in removed.into_iter().zip(keys) {
        assert_eq!(key, expected);
        if key == input[3].key || key == input[256].key {
            assert!(matches!(result, Err(BackendMsg::DaOutcomeUnknown { .. })));
        } else {
            assert_eq!(result, Ok(()));
        }
    }
    assert!(matches!(
        session.add(&input[256..257]).0[0].1,
        Err(BackendMsg::DaOutcomeUnknown { .. })
    ));
    session.close().unwrap();
    let state = service.0.lock().unwrap();
    assert_eq!(state.add_sizes, [255, 256, 1]);
    assert_eq!(state.removed, [!512u32]);
}

#[test]
fn a_repeated_server_handle_cannot_redirect_an_earlier_registration() {
    let apartment = ComApartment::mta().unwrap();
    let service = Arc::new(TestServer::default());
    let mut session = test_session(&apartment, &service);
    let mut input: Vec<_> = (1..=257).map(|n| spec(ItemKey::new(n).unwrap())).collect();
    input[0].item_id = "alias".into();
    input[1].item_id = "another alias".into();
    input[256].item_id = "same handle".into();
    let (results, _) = session.add(&input);
    for (i, (_, result)) in results.iter().enumerate() {
        if i == 0 || i == 256 {
            assert!(matches!(result, Err(BackendMsg::DaOutcomeUnknown { .. })));
        } else {
            assert!(result.is_ok());
        }
    }

    let mut later = spec(ItemKey::new(258).unwrap());
    later.item_id = "another handle".into();
    let (results, _) = session.add(&[later]);
    assert!(matches!(
        results[0].1,
        Err(BackendMsg::DaOutcomeUnknown { .. })
    ));
    let keys = [input[0].key, input[1].key, input[256].key, results[0].0];
    assert!(keys.iter().all(|key| !session.items.contains_key(key)));
    assert!(
        session
            .remove(&keys)
            .iter()
            .all(|(_, result)| { matches!(result, Err(BackendMsg::DaOutcomeUnknown { .. })) })
    );
    assert_eq!(session.items.len(), 254);
    session.close().unwrap();
    let state = service.0.lock().unwrap();
    assert_eq!(state.add_sizes, [256, 1, 1]);
    assert!(state.remove_sizes.is_empty());
}

#[test]
fn malformed_reply_lengths_never_confirm_an_ambiguous_slot() {
    for reply in [vec![Ok(())], vec![Ok(()); 3]] {
        assert!(matches!(
            checked_reply(2, Ok(reply)),
            Err(BackendMsg::DaOutcomeUnknown { .. })
        ));
    }
}

#[test]
fn diagnostics_keep_requested_and_revised_rates_and_connection_identity() {
    let apartment = ComApartment::mta().unwrap();
    let service = Arc::new(TestServer::default());
    let session = test_session(&apartment, &service);
    let status = ServerStatus {
        start_time: Timestamp::from_ticks(Timestamp::UNIX_EPOCH_TICKS),
        current_time: Timestamp::from_ticks(0),
        last_update_time: Timestamp::from_ticks(0),
        state: opc_da_bindings::client::ServerState::Failed,
        group_count: 7,
        bandwidth: 0,
        version: (4, 3, 2),
        vendor_info: "測".repeat(4096),
    };
    let (tx, rx) = std::sync::mpsc::channel();
    session.announce(SessionId::FIRST, snapshot(status, 100, 500, false), &tx);
    let event = rx.try_recv().unwrap();
    assert_eq!(event.origin, Origin::Session(RequestId::FIRST));
    assert_eq!(event.owner, Owner::Session(SessionId::FIRST));
    let EventKind::DaSnapshot { snapshot } = event.kind else {
        panic!("missing snapshot")
    };
    assert_eq!((snapshot.requested_ms, snapshot.revised_ms), (100, 500));
    assert!(!snapshot.subscribed);
    assert_eq!(snapshot.group_count, 7);
    assert_eq!(snapshot.version, (4, 3, 2));
    assert_eq!(snapshot.state, 2);
    assert_eq!(snapshot.started.unwrap().timestamp(), 0);
    assert_eq!(snapshot.vendor.len(), 2046);
    session.close().unwrap();
}

#[test]
fn unavailable_property_interface_keeps_existing_registration_usable() {
    // Ronbb's in-process server exposes IOPCServer, not IOPCItemProperties.
    let apartment = ComApartment::mta().unwrap();
    let service = Arc::new(TestServer::default());
    let mut session = test_session(&apartment, &service);
    let key = ItemKey::FIRST;
    let (results, _) = session.add(&[spec(key)]);
    assert!(results[0].1.is_ok());
    assert!(matches!(
        properties::read(&session.client, "1", 0x0419),
        Err(BackendMsg::DaHresult { code, .. }) if code == ErrorCode::NO_INTERFACE.raw()
    ));
    let EventKind::Values { values } = session.read(&[key], DataSource::Cache) else {
        panic!()
    };
    assert_eq!(values[0].1.value, Value::I64(0));
    session.close().unwrap();
}

#[test]
fn remove_only_retires_confirmed_handles_and_skips_local_rows() {
    let apartment = ComApartment::mta().unwrap();
    let service = Arc::new(TestServer::default());
    let mut session = test_session(&apartment, &service);
    let keys = [1, 2, 3, 4].map(|n| ItemKey::new(n).unwrap());
    let (added, _) = session.add(&keys.map(spec)[..3]);
    assert!(added.iter().all(|(_, r)| r.is_ok()));
    service.0.lock().unwrap().reject_remove = Some(!2u32);
    let order = [keys[0], keys[3], keys[1], keys[2]];
    let results = session.remove(&order);
    assert_eq!(results.len(), 4);
    for ((key, result), expected) in results.into_iter().zip(order) {
        assert_eq!(key, expected);
        assert_eq!(result.is_err(), key == keys[1]);
        assert_eq!(session.items.contains_key(&key), key == keys[1]);
    }
    assert_eq!(service.0.lock().unwrap().remove_sizes, [3]);
    assert_eq!(session.server_handles.len(), 1);
    service.0.lock().unwrap().fail_remove = true;
    let results = session.remove(&keys);
    assert!(matches!(
        results[1].1,
        Err(BackendMsg::DaOutcomeUnknown { .. })
    ));
    assert!(session.items.contains_key(&keys[1]));
    assert_eq!(service.0.lock().unwrap().remove_sizes, [3, 1]);
    session.close().unwrap();
}

#[test]
fn validate_preserves_csv_rows_and_does_not_mutate_the_group() {
    let apartment = ComApartment::mta().unwrap();
    let service = Arc::new(TestServer::default());
    let session = test_session(&apartment, &service);
    let mut items: Vec<_> = (1..=257).map(|row| (3 * row, "same".to_string())).collect();
    items[1].1 = "bad".into();
    items[2].1 = "bad\0id".into();
    let results = session.validate(&items);
    assert_eq!(results.len(), items.len());
    for ((line, result), (expected, id)) in results.into_iter().zip(&items) {
        assert_eq!(line, *expected);
        if id == "same" {
            assert_eq!(result, Ok((ValueType::I32.raw(), opc_da_abi::OPC_READABLE)));
        } else {
            assert!(result.is_err());
        }
    }
    assert!(session.items.is_empty() && session.server_handles.is_empty());
    assert_eq!(session.last_client_handle, 0);
    session.close().unwrap();
    let state = service.0.lock().unwrap();
    assert!(state.add_sizes.is_empty());
    assert_eq!(state.validations, [(255, false), (1, false)]);
}

mod bench;

#[test]
fn active_state_keeps_registrations_and_returns_partial_status_per_key() {
    let apartment = ComApartment::mta().unwrap();
    let service = Arc::new(TestServer::default());
    let mut session = test_session(&apartment, &service);
    let keys = [1, 2, 3, 4].map(|n| ItemKey::new(n).unwrap());
    assert!(
        session
            .add(&keys.map(spec)[..3])
            .0
            .iter()
            .all(|(_, r)| r.is_ok())
    );
    let (results, _) = session.set_active(&keys, false);
    assert_eq!(results.len(), keys.len());
    assert!(results[0].1.is_ok() && results[2].1.is_ok());
    assert!(matches!(results[1].1, Err(BackendMsg::DaHresult { .. })));
    assert_eq!(results[3], (keys[3], Err(BackendMsg::SignalNotSubscribed)));
    assert_eq!(session.items.len(), 3);
    let _ = session.read(&keys[..1], DataSource::Device);
    assert!(session.remove(&keys[2..3])[0].1.is_ok());
    assert!(session.set_active(&keys[..1], true).0[0].1.is_ok());
    assert_eq!(session.items.len(), 2);
    session.close().unwrap();
    let state = service.0.lock().unwrap();
    assert_eq!(state.activity, [(false, 3), (true, 1)]);
    assert_eq!(state.reads, [DataSource::Device]);
    assert_eq!(state.removed, [!3u32]);
}
