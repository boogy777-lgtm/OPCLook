//! Explicit, read-only DA integration test. The operator supplies a registered
//! server and a readable scalar ItemID. No service is started and no values
//! are written. Add DA_TEST_SUBSCRIBE=1 to require a real data callback.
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

fn verify_sample(event: EventKind, expected: ValueOrigin) {
    let EventKind::Values { values } = event else {
        panic!("expected a DA sample, received {event:?}");
    };
    let (key, sample) = values.first().expect("server returned no sample");
    assert_eq!(*key, ItemKey::FIRST);
    assert_eq!(sample.times.origin, expected);
    assert!(sample.reason.is_none(), "{:?}", sample.reason);
    assert!(u16::try_from(sample.quality.code).is_ok());
}

fn settings() -> (EndpointSpec, String, bool) {
    let prog_id = std::env::var("DA_TEST_PROGID").expect("supply a test server ProgID");
    let item_id = std::env::var("DA_TEST_ITEM_ID").expect("supply a readable scalar ItemID");
    assert!(!prog_id.trim().is_empty() && !item_id.trim().is_empty());
    let host = std::env::var("DA_TEST_HOST").unwrap_or_default();
    let mut endpoint = EndpointSpec::da(host, prog_id);
    let subscribe = std::env::var("DA_TEST_SUBSCRIBE").as_deref() == Ok("1");
    if subscribe {
        endpoint.acquisition = Some(AcquisitionConfig {
            update_mode: UpdateMode::Subscription,
            ..AcquisitionConfig::da_available()
        });
    }
    (endpoint, item_id, subscribe)
}

fn connect(gateway: &Gateway, sequence: u64, endpoint: EndpointSpec, subscribe: bool) -> Origin {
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
    stream
}

#[test]
#[ignore = "requires DA_TEST_PROGID and DA_TEST_ITEM_ID on a Windows DA test stand"]
fn browse_and_read_scalar() {
    let (endpoint, item_id, subscribe) = settings();
    let mut gateway = Gateway::new();
    let stream = connect(&gateway, 1, endpoint, subscribe);
    let browse = request(
        &gateway,
        2,
        CommandKind::Browse {
            node_id: String::new(),
            filter: NodeClassFilter::All,
            view_id: None,
        },
    );
    assert!(matches!(browse,EventKind::Browse {children,..} if !children.is_empty()));
    let key = ItemKey::FIRST;
    let add = request(
        &gateway,
        3,
        CommandKind::AddItems {
            items: vec![ItemSpec {
                ua_revision: 0,
                ua_expected: None,
                key,
                item_id,
            }],
        },
    );
    assert!(
        matches!(&add,EventKind::AddItems {results} if matches!(results.as_slice(),[(k,Ok(_))] if *k==key)),
        "{add:?}"
    );
    if subscribe {
        verify_sample(
            await_event(&gateway, stream, IO_TIMEOUT),
            ValueOrigin::Subscription,
        );
    }
    verify_sample(
        request(&gateway, 4, CommandKind::ReadFresh { keys: vec![key] }),
        ValueOrigin::Read,
    );
    verify_sample(
        request(
            &gateway,
            5,
            CommandKind::ReadCached {
                keys: vec![key],
                max_age_ms: u32::MAX,
            },
        ),
        ValueOrigin::Read,
    );
    assert!(matches!(
        request(&gateway, 6, CommandKind::RemoveItems { keys: vec![key] }),
        EventKind::DaRemoved { results } if results == [(key, Ok(()))]
    ));
    assert!(matches!(
        request(&gateway, 7, CommandKind::Disconnect),
        EventKind::Disconnected { .. }
    ));
    assert_eq!(gateway.shutdown().da, ShutdownOutcome::Joined);
}

#[test]
#[ignore = "requires a Windows DA test stand with ValidateItems and SetActiveState"]
fn validate_pause_and_restore_in_a_new_group() {
    let (endpoint, item_id, subscribe) = settings();
    let mut gateway = Gateway::new();
    let key = ItemKey::FIRST;
    for epoch in [10, 20] {
        let stream = connect(&gateway, epoch, endpoint.clone(), subscribe);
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
        if subscribe {
            verify_sample(
                await_event(&gateway, stream, IO_TIMEOUT),
                ValueOrigin::Subscription,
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
        verify_sample(
            request(
                &gateway,
                epoch + 4,
                CommandKind::ReadFresh { keys: vec![key] },
            ),
            ValueOrigin::Read,
        );
        if epoch == 20 {
            set_active(5, true);
            verify_sample(
                request(
                    &gateway,
                    epoch + 6,
                    CommandKind::ReadFresh { keys: vec![key] },
                ),
                ValueOrigin::Read,
            );
            let removed = request(
                &gateway,
                epoch + 7,
                CommandKind::RemoveItems { keys: vec![key] },
            );
            assert!(
                matches!(removed, EventKind::DaRemoved { results } if results == [(key, Ok(()))])
            );
        }
        assert!(matches!(
            request(&gateway, epoch + 8, CommandKind::Disconnect),
            EventKind::Disconnected { .. }
        ));
    }
    assert_eq!(gateway.shutdown().da, ShutdownOutcome::Joined);
}
