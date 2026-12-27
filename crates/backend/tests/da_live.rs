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

#[test]
#[ignore = "requires DA_TEST_PROGID and DA_TEST_ITEM_ID on a Windows DA test stand"]
fn browse_and_read_scalar() {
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
    let mut gateway = Gateway::new();
    assert!(matches!(
        request(&gateway, 1, CommandKind::Connect { endpoint }),
        EventKind::Connected { .. }
    ));
    let stream = Origin::Session(RequestId::FIRST);
    if subscribe {
        assert!(matches!(
            await_event(&gateway, stream, IO_TIMEOUT),
            EventKind::SubscriptionState {
                state: SubscriptionState::Active
            }
        ));
    }
    assert!(matches!(
        await_event(&gateway, stream, IO_TIMEOUT),
        EventKind::DaSnapshot { snapshot } if snapshot.subscribed == subscribe
    ));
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
