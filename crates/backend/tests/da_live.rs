//! Explicit, read-only DA integration test. The operator supplies a registered
//! server and a readable scalar ItemID. No service is started and no values
//! are written. Add DA_TEST_SUBSCRIBE=1 to require a real data callback.
//! OPCLOOK_DA_MOCK=2 or 3 additionally checks the OPC Foundation test
//! server's OpcTestServer.config.xml fixture. The COM interface probe
//! identifies the DA revision independently of the server product version.
#![cfg(windows)]

use opclook_backend::{
    bff::Gateway,
    constants::{CONNECT_TIMEOUT, IO_TIMEOUT},
};
use opclook_contract::model::*;
use std::time::{Duration, Instant};

fn await_event(gateway: &Gateway, origin: Origin, timeout: Duration) -> EventKind {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Some(event) = gateway.try_recv() {
            if event.owner == Owner::Session(SessionId::FIRST) && event.origin == origin {
                return event.kind;
            }
        } else {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    panic!("DA timeout waiting for {origin:?}");
}

fn request(gateway: &Gateway, sequence: u64, kind: CommandKind) -> EventKind {
    let request_id = RequestId::new(sequence).unwrap();
    let timeout = if matches!(kind, CommandKind::Connect { .. }) {
        CONNECT_TIMEOUT
    } else {
        IO_TIMEOUT
    };
    gateway
        .send(Command {
            protocol: Protocol::OpcDa,
            owner: Owner::Session(SessionId::FIRST),
            request_id: Some(request_id),
            kind,
        })
        .unwrap();
    let reply = await_event(gateway, Origin::Reply(request_id), timeout);
    assert!(!matches!(reply, EventKind::Error { .. }), "{reply:?}");
    reply
}

const GOOD: u16 = 0xc0;
const OUT_OF_SERVICE: u16 = 0x1c;

fn verify_sample(event: EventKind, expected: ValueOrigin, mock_quality: Option<u16>) {
    let EventKind::Values { values } = event else {
        panic!("expected a DA sample, received {event:?}");
    };
    let (key, sample) = values.first().expect("server returned no sample");
    assert_eq!(*key, ItemKey::FIRST);
    assert_eq!(sample.times.origin, expected);
    assert!(sample.reason.is_none(), "{:?}", sample.reason);
    assert!(u16::try_from(sample.quality.code).is_ok());
    if let Some(code) = mock_quality {
        assert_eq!(values.len(), 1);
        assert_eq!(sample.value, Value::I64(42));
        assert_eq!(sample.quality, Quality::from_da(code));
        let time = sample.times.da_timestamp.expect("missing DA FILETIME");
        assert_eq!(sample.timestamp, Some(time));
        println!("OPCF Test/Int32 {expected:?} value=42 quality={code:#06x} timestamp={time}");
    }
}

fn settings() -> (EndpointSpec, String, bool, bool) {
    let prog_id = std::env::var("DA_TEST_PROGID").expect("supply a test server ProgID");
    let item_id = std::env::var("DA_TEST_ITEM_ID").expect("supply a readable scalar ItemID");
    assert!(!prog_id.trim().is_empty() && !item_id.trim().is_empty());
    let host = std::env::var("DA_TEST_HOST").unwrap_or_default();
    let subscribe = std::env::var("DA_TEST_SUBSCRIBE").as_deref() == Ok("1");
    let mock = match std::env::var("OPCLOOK_DA_MOCK").as_deref() {
        Ok(version @ ("2" | "3")) => {
            assert!(host.is_empty(), "the OPCF fixture must be local");
            assert_eq!(item_id, "Test/Int32");
            assert!(subscribe, "OPCF requires DA_TEST_SUBSCRIBE=1");
            println!("OPCF DA {version} server={prog_id}");
            true
        }
        Err(std::env::VarError::NotPresent) => false,
        _ => panic!("OPCLOOK_DA_MOCK must be 2 or 3"),
    };
    let mut endpoint = EndpointSpec::da(host, prog_id);
    if subscribe {
        endpoint.acquisition = Some(AcquisitionConfig {
            update_mode: UpdateMode::Subscription,
            ..AcquisitionConfig::da_available()
        });
    }
    (endpoint, item_id, subscribe, mock)
}

fn connect(
    gateway: &Gateway,
    sequence: u64,
    endpoint: EndpointSpec,
    subscribe: bool,
    mock: bool,
) -> Origin {
    assert!(matches!(
        request(gateway, sequence, CommandKind::Connect { endpoint }),
        EventKind::Connected { .. }
    ));
    let stream = Origin::Session(RequestId::new(sequence).unwrap());
    if subscribe {
        assert!(matches!(
            await_event(gateway, stream, IO_TIMEOUT),
            EventKind::SubscriptionState {
                state: SubscriptionState::Active
            }
        ));
    }
    let EventKind::DaSnapshot { snapshot } = await_event(gateway, stream, IO_TIMEOUT) else {
        panic!("missing DA snapshot")
    };
    assert_eq!(snapshot.subscribed, subscribe);
    println!("DA epoch={sequence} {snapshot:?}");
    if mock {
        assert_eq!(snapshot.state, 1, "expected OPC_STATUS_RUNNING");
        assert_eq!(snapshot.group_count, 1);
        assert!(snapshot.started.is_some());
        assert!(snapshot.requested_ms > 0 && snapshot.revised_ms > 0);
    }
    stream
}

fn verify_mock_item(info: &ItemInfo) {
    assert_eq!(info.type_id, Some(VarType::I4.0));
    assert_eq!(
        info.da_access_rights,
        Some(3),
        "OPC_READABLE | OPC_WRITEABLE"
    );
    assert!(info.writable);
}

#[test]
#[ignore = "requires DA_TEST_PROGID and DA_TEST_ITEM_ID on a Windows DA test stand"]
fn browse_and_read_scalar() {
    let (endpoint, item_id, subscribe, mock) = settings();
    let good = mock.then_some(GOOD);
    let mut gateway = Gateway::new();
    let stream = connect(&gateway, 1, endpoint, subscribe, mock);
    let browse = request(
        &gateway,
        2,
        CommandKind::Browse {
            node_id: String::new(),
            filter: NodeClassFilter::All,
            view_id: None,
        },
    );
    let EventKind::Browse { children, .. } = browse else {
        panic!("{browse:?}");
    };
    assert!(!children.is_empty());
    if mock {
        let branch = children
            .into_iter()
            .find(|node| node.kind == NodeKind::Branch && node.name == "Test")
            .expect("OPCF Test branch missing");
        let leaves = request(
            &gateway,
            3,
            CommandKind::Browse {
                node_id: branch.node_id,
                filter: NodeClassFilter::All,
                view_id: None,
            },
        );
        assert!(
            matches!(&leaves, EventKind::Browse { children, .. }
            if children.iter().any(|node| node.kind == NodeKind::Item && node.node_id == item_id)),
            "{leaves:?}"
        );
    }
    let key = ItemKey::FIRST;
    let add = request(
        &gateway,
        4,
        CommandKind::AddItems {
            items: vec![ItemSpec {
                ua_revision: 0,
                ua_expected: None,
                key,
                item_id,
            }],
        },
    );
    let EventKind::AddItems { results } = add else {
        panic!("{add:?}")
    };
    let [(registered, Ok(info))] = results.as_slice() else {
        panic!("{results:?}")
    };
    assert_eq!(*registered, key);
    if mock {
        verify_mock_item(info);
    }
    if subscribe {
        verify_sample(
            await_event(&gateway, stream, IO_TIMEOUT),
            ValueOrigin::Subscription,
            good,
        );
    }
    verify_sample(
        request(&gateway, 5, CommandKind::ReadFresh { keys: vec![key] }),
        ValueOrigin::Read,
        good,
    );
    verify_sample(
        request(
            &gateway,
            6,
            CommandKind::ReadCached {
                keys: vec![key],
                max_age_ms: u32::MAX,
            },
        ),
        ValueOrigin::Read,
        good,
    );
    assert!(matches!(
        request(&gateway, 7, CommandKind::RemoveItems { keys: vec![key] }),
        EventKind::DaRemoved { results } if results == [(key, Ok(()))]
    ));
    if mock {
        verify_mock_batch(&gateway);
    }
    assert!(matches!(
        request(&gateway, 35, CommandKind::Disconnect),
        EventKind::Disconnected {
            reason: BackendMsg::ConnectionClosed
        }
    ));
    assert_eq!(gateway.shutdown().da, ShutdownOutcome::Joined);
}

#[test]
#[ignore = "requires a Windows DA test stand with ValidateItems and SetActiveState"]
fn validate_pause_and_restore_in_a_new_group() {
    let (endpoint, item_id, subscribe, mock) = settings();
    let good = mock.then_some(GOOD);
    let mut gateway = Gateway::new();
    let key = ItemKey::FIRST;
    for epoch in [10, 30] {
        let stream = connect(&gateway, epoch, endpoint.clone(), subscribe, mock);
        let validated = request(
            &gateway,
            epoch + 1,
            CommandKind::DaValidate {
                items: vec![(3, item_id.clone())],
            },
        );
        let EventKind::DaValidated { results } = validated else {
            panic!("{validated:?}")
        };
        println!("ValidateItems {results:?}");
        let [(3, Ok((vt, rights)))] = results.as_slice() else {
            panic!("{results:?}")
        };
        let added = request(
            &gateway,
            epoch + 2,
            CommandKind::AddItems {
                items: vec![ItemSpec {
                    ua_revision: 0,
                    ua_expected: None,
                    key,
                    item_id: item_id.clone(),
                }],
            },
        );
        let EventKind::AddItems { results } = added else {
            panic!("{added:?}")
        };
        let [(registered, Ok(info))] = results.as_slice() else {
            panic!("{results:?}")
        };
        assert_eq!(*registered, key);
        assert_eq!(info.type_id, Some(*vt));
        assert_eq!(info.da_access_rights, Some(*rights));
        if mock {
            verify_mock_item(info);
        }
        if subscribe {
            verify_sample(
                await_event(&gateway, stream, IO_TIMEOUT),
                ValueOrigin::Subscription,
                good,
            );
        }
        let set_active = |offset: u64, active: bool| {
            let reply = request(
                &gateway,
                epoch + offset,
                CommandKind::DaActive {
                    keys: vec![key],
                    active,
                },
            );
            println!("SetActiveState {reply:?}");
            assert!(
                matches!(reply, EventKind::DaActive {active: state, results} if state == active && results == [(key, Ok(()))])
            );
        };
        // Reapply explicitly after reconnect. The live test exercises the
        // worker, while restoration policy is covered at the App boundary.
        set_active(3, false);
        // The OPCF server preserves the last value on pause. Its cache
        // reports OUT_OF_SERVICE, while a device read is still GOOD.
        // A steady 42 need not trigger another callback upon reactivation.
        let check_cache = |offset: u64, code: u16| {
            verify_sample(
                request(
                    &gateway,
                    epoch + offset,
                    CommandKind::ReadCached {
                        keys: vec![key],
                        max_age_ms: u32::MAX,
                    },
                ),
                ValueOrigin::Read,
                Some(code),
            );
        };
        if mock {
            check_cache(4, OUT_OF_SERVICE);
        }
        verify_sample(
            request(
                &gateway,
                epoch + 5,
                CommandKind::ReadFresh { keys: vec![key] },
            ),
            ValueOrigin::Read,
            good,
        );
        if epoch == 30 {
            set_active(6, true);
            if mock {
                check_cache(7, GOOD);
            }
            verify_sample(
                request(
                    &gateway,
                    epoch + 8,
                    CommandKind::ReadFresh { keys: vec![key] },
                ),
                ValueOrigin::Read,
                good,
            );
            let removed = request(
                &gateway,
                epoch + 9,
                CommandKind::RemoveItems { keys: vec![key] },
            );
            assert!(
                matches!(removed, EventKind::DaRemoved { results } if results == [(key, Ok(()))])
            );
        }
        assert!(matches!(
            request(&gateway, epoch + 10, CommandKind::Disconnect),
            EventKind::Disconnected {
                reason: BackendMsg::ConnectionClosed
            }
        ));
    }
    assert_eq!(gateway.shutdown().da, ShutdownOutcome::Joined);
}

// Exercise S_FALSE across the real proxy/stub boundary. The failed slot
// must not shift the handle or value of the next accepted item.
fn verify_mock_batch(gateway: &Gateway) {
    let ids = [(2, "Test/Int32"), (3, "Test/Missing"), (4, "Test/String")];
    let [first, missing, last] = ids.map(|(n, _)| ItemKey::new(n).unwrap());
    let keys = [first, missing, last];
    let checked = request(
        gateway,
        30,
        CommandKind::DaValidate {
            items: ids.map(|(row, id)| (row as usize, id.to_owned())).into(),
        },
    );
    let EventKind::DaValidated { results } = checked else {
        panic!("{checked:?}");
    };
    println!("Mixed ValidateItems {results:?}");
    const OPC_E_UNKNOWNITEMID: i32 = 0xc0040007u32 as i32;
    assert!(
        matches!(
            results.as_slice(),
            [
                (2, Ok(_)),
                (
                    3,
                    Err(BackendMsg::DaHresult {
                        code: OPC_E_UNKNOWNITEMID,
                        ..
                    })
                ),
                (4, Ok(_))
            ]
        ),
        "{results:?}"
    );
    let added = request(
        gateway,
        31,
        CommandKind::AddItems {
            items: ids
                .map(|(n, id)| ItemSpec {
                    key: ItemKey::new(n).unwrap(),
                    item_id: id.to_owned(),
                    ua_revision: 0,
                    ua_expected: None,
                })
                .into(),
        },
    );
    let EventKind::AddItems { results } = added else {
        panic!("{added:?}");
    };
    println!("Mixed AddItems {results:?}");
    assert!(results.iter().map(|(key, _)| *key).eq(keys));
    assert!(
        matches!(
            results.as_slice(),
            [
                (_, Ok(_)),
                (
                    _,
                    Err(BackendMsg::DaHresult {
                        code: OPC_E_UNKNOWNITEMID,
                        ..
                    })
                ),
                (_, Ok(_))
            ]
        ),
        "{results:?}"
    );

    let read = request(gateway, 32, CommandKind::ReadFresh { keys: keys.into() });
    let EventKind::Values { values } = read else {
        panic!("{read:?}")
    };
    assert!(values.iter().map(|(key, _)| *key).eq(keys));
    let [(_, integer), (_, rejected), (_, text)] = values.as_slice() else {
        panic!("{values:?}");
    };
    assert_eq!(integer.value, Value::I64(42));
    assert_eq!(integer.quality.kind, QualityKind::Good);
    assert_eq!(rejected.reason, Some(BackendMsg::SignalNotSubscribed));
    assert_eq!(text.value, Value::Str("OPC Test".into()));
    assert_eq!(text.quality.kind, QualityKind::Good);

    let properties = request(
        gateway,
        33,
        CommandKind::DaProperties {
            key: first,
            item_id: ids[0].1.into(),
            locale: 0x0409,
        },
    );
    let EventKind::DaProperties { key, properties } = properties else {
        panic!("{properties:?}")
    };
    assert_eq!(key, first);
    println!("IOPCItemProperties {properties:?}");
    assert!(
        properties
            .iter()
            .any(|row| row.id == 6 && row.value.as_deref() == Ok("100")),
        "{properties:?}"
    );

    let removed = request(
        gateway,
        34,
        CommandKind::RemoveItems {
            keys: vec![first, last],
        },
    );
    assert!(
        matches!(&removed, EventKind::DaRemoved { results }
        if results.as_slice() == [(first, Ok(())), (last, Ok(()))]),
        "{removed:?}"
    );
}
