//! Opt-in Windows integration test. Use an isolated DA simulator and a
//! dedicated, stable, writable test point. Writing back the same value still
//! performs a real device write. Never choose a write target from Browse.
use opclook::bff::model::{
    Command, CommandKind, EndpointSpec, EventKind, ItemKey, ItemSpec, NodeClassFilter, Origin,
    Owner, Protocol, QualityKind, RequestId, SessionId, Value, VarType, WriteRequest,
};
use opclook_backend::bff::Gateway;
use std::time::{Duration, Instant};

fn setting(name: &str) -> String {
    std::env::var(name)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| panic!("set {name} for the isolated DA test server"))
}

#[test]
#[ignore = "performs a real DA write to DA_TEST_ITEM_ID on the local DA_TEST_PROGID test server"]
fn da_write_roundtrip() {
    let prog_id = setting("DA_TEST_PROGID");
    let item_id = setting("DA_TEST_ITEM_ID");
    let gateway = Gateway::new();
    let mut next = RequestId::FIRST;
    let mut request = |kind: CommandKind| {
        let operation = kind.operation();
        let owner = Owner::Session(SessionId::FIRST);
        let id = next;
        next = id.successor().expect("test request ID");
        gateway
            .send(Command {
                owner,
                kind,
                request_id: Some(id),
                protocol: Protocol::OpcDa,
            })
            .expect("gateway send");
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            let Some(event) = gateway.try_recv() else {
                std::thread::sleep(Duration::from_millis(25));
                continue;
            };
            if event.origin == Origin::Reply(id) && event.owner == owner {
                if let EventKind::Error { message, .. } = &event.kind {
                    panic!("DA {operation:?} failed: {message:?}");
                }
                return event.kind;
            }
        }
        panic!("DA {operation:?} timed out")
    };

    let connected = request(CommandKind::Connect {
        endpoint: EndpointSpec::da("", &prog_id),
    });
    assert!(matches!(connected, EventKind::Connected { .. }));
    let browse = request(CommandKind::Browse {
        node_id: String::new(),
        filter: NodeClassFilter::All,
        view_id: None,
    });
    assert!(matches!(browse, EventKind::Browse { .. }));

    let key = ItemKey::FIRST;
    let EventKind::AddItems { results } = request(CommandKind::AddItems {
        items: vec![ItemSpec {
            ua_revision: 0,
            ua_expected: None,
            key,
            item_id,
        }],
    }) else {
        panic!("missing DA AddItems response")
    };
    let [(added, result)] = results.as_slice() else {
        panic!("expected exactly one DA item registration")
    };
    assert_eq!(*added, key);
    let info = result.as_ref().expect("register DA test item");
    assert!(info.writable, "DA test item must allow writes");

    let read = || CommandKind::ReadFresh { keys: vec![key] };
    let extract = |response| {
        let EventKind::Values { values } = response else {
            panic!("missing DA values")
        };
        let [(returned, data)] = values.as_slice() else {
            panic!("expected exactly one DA sample")
        };
        assert_eq!(*returned, key);
        assert!(matches!(data.quality.kind, QualityKind::Good));
        assert!(!matches!(data.value, Value::Empty));
        data.value.clone()
    };
    let original = extract(request(read()));
    let EventKind::Wrote {
        key: written,
        result,
    } = request(CommandKind::Write {
        request: WriteRequest {
            ua_revision: 0,
            key,
            value: original.clone(),
            type_hint: info.type_id.map(VarType),
        },
    })
    else {
        panic!("missing DA write response")
    };
    assert_eq!(written, key);
    assert!(
        result.as_ref().is_ok_and(|outcome| outcome.accepted()),
        "DA write failed: {result:?}"
    );
    let observed = extract(request(read()));
    assert!(
        original == observed,
        "the DA readback differed from the value written"
    );
    assert!(matches!(
        request(CommandKind::Disconnect),
        EventKind::Disconnected { .. }
    ));
}
