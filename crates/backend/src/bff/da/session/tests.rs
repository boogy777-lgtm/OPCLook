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
        Ok(items
            .iter()
            .map(|item| {
                Reply::success(ServerAddedItem {
                    // Derive a distinct opaque server handle for each client handle.
                    server_handle: ServerItemHandle::from_raw(!item.client_handle.0),
                    canonical_data_type: ValueType::I32,
                    access_rights: opc_da_abi::OPC_READABLE | OPC_WRITEABLE,
                    blob: Vec::new(),
                })
            })
            .collect())
    }

    fn remove_items(&self, handles: &[ServerItemHandle]) -> NativeResult<Vec<Reply<()>>> {
        self.0
            .lock()
            .unwrap()
            .removed
            .extend(handles.iter().map(|h| h.raw()));
        Ok(handles.iter().map(|_| Reply::success(())).collect())
    }

    fn set_active(&self, _: &[ServerItemHandle], _: bool) -> NativeResult<Vec<Reply<()>>> {
        Err(Error::from_code(ErrorCode::NOT_IMPLEMENTED))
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

#[test]
fn in_process_da_roundtrip_preserves_handle_error_source_and_cleanup() {
    let apartment = ComApartment::mta().unwrap();
    let service = Arc::new(TestServer::default());
    let server = DaServer::new(service.clone());
    let client = DaClient::from_object(&apartment, &server.object()).unwrap();
    let group = client.add_group(GroupOptions::new("")).unwrap();
    let handle = group.state().unwrap().server_handle;
    let mut session = Session {
        subscription: None,
        group,
        client,
        items: HashMap::new(),
        last_client_handle: 0,
    };
    let keys = [ItemKey::new(37).unwrap(), ItemKey::new(92).unwrap()];
    for key in keys {
        let (_, info) = session
            .add(&ItemSpec {
                ua_revision: 0,
                ua_expected: None,
                key,
                item_id: key.to_string(),
            })
            .unwrap();
        assert_eq!(info.type_id, Some(VarType::I4.0));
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
    session.remove(&keys).unwrap();
    session.close().unwrap();
    let state = service.0.lock().unwrap();
    assert_eq!(state.reads, [DataSource::Device, DataSource::Cache]);
    assert_eq!(state.removed, [!1u32, !2u32]);
    assert_eq!(state.closed, [handle]);
}
