use super::*;
use crate::bff::model::{BrowseNode, EndpointSpec, Value as Signal};
use crate::i18n::Lang;
use crate::net::{AdapterId, AdapterSelection, AdapterState, synthetic_loopback};
use opclook_control::{Request, VERSION};
use std::sync::mpsc;
use std::time::Duration;

const ONE: SessionId = SessionId::FIRST;
const URL: &str = "opc.tcp://192.0.2.10:4840";
const CLIENT: &str = "ses_opencode-test";

fn desktop() -> (App, SyncSender<Incoming>) {
    let mut app = App::new_test();
    app.seed_session(ONE, EndpointSpec::da("host", "Demo"));
    app.record_dispatches_for_test();
    let (tx, rx) = mpsc::sync_channel(16);
    app.control = Some(Box::new(Control::new(rx, None)));
    (app, tx)
}

fn enqueue(tx: &SyncSender<Incoming>, op: Operation, deadline: Instant) -> Receiver<Outcome> {
    let (reply, rx) = mpsc::sync_channel(1);
    let request = Request {
        v: VERSION,
        source: Source::Mcp,
        client: Some(CLIENT.into()),
        timeout_ms: 15000,
        op,
    };
    request.validate().unwrap();
    tx.try_send(Incoming {
        request,
        inventory: Ok(Vec::new()),
        deadline,
        reply,
    })
    .unwrap();
    rx
}

fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(10)
}

#[test]
fn rejects_stale_and_conflicting_calls_before_dispatch() {
    let (mut app, tx) = desktop();
    let op = || Operation::Watch {
        session: 1,
        nodes: vec![],
        folder: Some("Area".into()),
        limit: 0,
    };
    let late = enqueue(&tx, op(), Instant::now());
    let first = enqueue(&tx, op(), deadline());
    let second = enqueue(&tx, op(), deadline());
    assert!(app.poll_control());
    assert_eq!(late.try_recv().unwrap(), Err("timeout"));
    assert_eq!(second.try_recv().unwrap(), Err("session_busy"));
    assert_eq!(app.dispatched_for_test().len(), 1);
    app.session_mut(ONE).unwrap().context_generation = Some(27);
    app.poll_control();
    assert_eq!(first.try_recv().unwrap(), Err("session_changed"));
    assert!(app.add_children.is_empty());
    assert!(
        app.journal
            .entries()
            .iter()
            .any(|e| e.render(Lang::Ru).contains(CLIENT))
    );
    assert!(!app.poll_control());
}

#[test]
fn explicit_session_and_correlated_browse_reply_survive_tab_switch() {
    let (mut app, tx) = desktop();
    let other = ONE.successor().unwrap();
    app.seed_session(other, EndpointSpec::da("other", "Demo"));
    let rx = enqueue(
        &tx,
        Operation::Browse {
            session: 1,
            node: None,
            limit: 1,
        },
        deadline(),
    );
    app.poll_control();
    let cmd = app.dispatched_for_test().pop().unwrap();
    let id = app.pending_request_ids_for_test(ONE)[0];
    assert_eq!(cmd.owner, crate::bff::model::Owner::Session(ONE));
    let node = BrowseNode {
        node_id: "a".into(),
        name: "a".into(),
        kind: NodeKind::Item,
        has_children: false,
    };
    app.on_event_for_test_with_request(
        ONE,
        id,
        EventKind::Browse {
            node_id: String::new(),
            children: vec![node; 2],
        },
    );
    app.poll_control();
    let result = rx.try_recv().unwrap().unwrap();
    assert_eq!(result["session"], 1);
    assert_eq!(result["total"], 2);
    assert_eq!(result["rows"].as_array().unwrap().len(), 1);
    assert_eq!(result["truncated"], true);
    assert_eq!(app.active_session, Some(other));
}

#[test]
fn eight_parallel_mcp_clients_receive_only_their_own_reply() {
    let (mut app, tx) = desktop();
    for i in 0..8 {
        app.seed_row(ONE, &format!("tag-{i}"), "", Signal::I64(i));
    }
    let workers: Vec<_> = (0..8)
        .map(|i| {
            let tx = tx.clone();
            std::thread::spawn(move || {
                let bytes = serde_json::to_vec(
                    &json!({"v":VERSION,"client":format!("ses_{i}"),"source":"mcp",
                "timeout_ms":5000,"op":{"op":"inspect","session":1,"filter":format!("tag-{i}")}}),
                )
                .unwrap();
                let reply = host::forward(&tx, &bytes).unwrap();
                assert_eq!(reply["total"], 1);
                assert_eq!(reply["rows"][0][4], i.to_string());
            })
        })
        .collect();
    let until = deadline();
    while workers.iter().any(|w| !w.is_finished()) && Instant::now() < until {
        app.poll_control();
        std::thread::sleep(Duration::from_millis(1));
    }
    for worker in workers {
        worker.join().unwrap();
    }
    assert!(app.dispatched_for_test().is_empty());
}

#[test]
fn no_gui_no_secrets_and_bounded_frames() {
    let (mut app, tx) = desktop();
    let mut spec = EndpointSpec::ua("opc.tcp://example.invalid:4840?secret");
    spec.user = "secret-user".into();
    spec.password = "secret-password".into();
    app.seed_session(ONE.successor().unwrap(), spec);
    let data = sessions(&app);
    assert!(!data.to_string().contains("secret"));
    let payload = host::encode(Ok(json!("x".repeat(opclook_control::MAX_RESPONSE))));
    assert_eq!(
        serde_json::from_slice::<Value>(&payload).unwrap()["error"],
        "response_too_large"
    );
    assert_eq!(host::forward(&tx, b"{}"), Err("invalid_request"));
    let oversized = vec![b' '; opclook_control::MAX_REQUEST + 1];
    assert_eq!(host::forward(&tx, &oversized), Err("request_too_large"));
    drop(app);
    let valid = br#"{"v":1,"source":"cli","op":{"op":"sessions"},"timeout_ms":1000}"#;
    assert_eq!(host::forward(&tx, valid), Err("gui_not_running"));
}

fn card(n: u8) -> crate::net::AdapterInfo {
    let mut c = synthetic_loopback();
    c.id = AdapterId::from_bytes([n; 16]);
    c.is_loopback = false;
    c.state = AdapterState::Up;
    c.name = format!("Adapter {n}");
    c.if_index = std::num::NonZeroU32::new(n.into());
    c.addresses = vec![crate::net::AdapterAddress {
        ip: format!("192.0.2.{n}").parse().unwrap(),
        prefix: 24,
        scope_id: None,
    }];
    c
}

#[test]
fn explicit_binding_is_local_to_request_and_bad_inventory_never_falls_back() {
    let (mut app, _) = desktop();
    let a = card(1);
    let b = card(2);
    let ip = b.addresses[0].ip;
    app.apply_network_inventory(vec![a.clone(), b.clone()]);
    app.apply_network_selection(AdapterSelection::Adapter(a.id), Some(a.addresses[0].ip));
    let result = network::refresh(
        &mut app,
        Ok(vec![a.clone(), b.clone()]),
        Some(b.id.to_string()),
        Some(ip),
    )
    .unwrap();
    assert_eq!(result["resolved"]["index"], 2);
    assert_eq!(app.network.lease.as_ref().unwrap().adapter.id, a.id);
    assert_eq!(app.settings.preferred_adapter_id(), Some(a.id));
    assert_eq!(
        network::connect(&mut app, Err("refresh_failed"), URL.into(), None, None),
        Err("refresh_failed")
    );
    assert_eq!(
        network::connect(&mut app, Ok(vec![b.clone()]), URL.into(), None, None),
        Err("adapter_missing")
    );
    assert_eq!(
        network::connect(
            &mut app,
            Ok(vec![a.clone()]),
            URL.into(),
            Some(a.id.to_string()),
            Some(ip)
        ),
        Err("address_missing")
    );
    let mut spec = EndpointSpec::ua(URL);
    spec.ua_bind = a.network_binding();
    app.seed_session(ONE.successor().unwrap(), spec);
    assert_eq!(
        network::connect(
            &mut app,
            Ok(vec![b.clone()]),
            URL.into(),
            Some(b.id.to_string()),
            Some(ip)
        ),
        Err("binding_conflict")
    );
    assert!(app.dispatched_for_test().is_empty());
}

#[test]
fn ambiguous_or_disabled_adapter_is_rejected() {
    let (mut app, _) = desktop();
    let mut a = card(1);
    let id = Some(a.id.to_string());
    a.addresses.push(card(2).addresses[0]);
    assert_eq!(
        network::refresh(&mut app, Ok(vec![a.clone()]), id.clone(), None),
        Err("ambiguous_address")
    );
    a.state = AdapterState::Down;
    assert_eq!(
        network::refresh(&mut app, Ok(vec![a]), id, None),
        Err("adapter_down")
    );
}

#[test]
fn an_agent_refresh_never_picks_a_replacement_ip_for_the_operator() {
    let (mut app, _) = desktop();
    let mut a = card(1);
    let original = a.addresses[0].ip;
    app.apply_network_inventory(vec![a.clone()]);
    app.apply_network_selection(AdapterSelection::Adapter(a.id), Some(original));
    a.addresses = card(2).addresses;
    let data = network::refresh(&mut app, Ok(vec![a]), None, None).unwrap();
    assert_eq!(data["adapters"][0]["selected"], false);
    assert_eq!(app.settings.selected_local_ip(), Some(original));
    assert!(app.network.lease.is_none());
}

#[test]
fn log_filter_pairs_each_open_code_request_and_result_without_matching_text() {
    use crate::journal::{JournalMessage, LogSource};
    let (mut app, tx) = desktop();
    let mut replies = Vec::new();
    for (client, source) in [
        ("ses_a", Source::Mcp),
        ("ses_b", Source::Mcp),
        ("ses_a", Source::Cli),
    ] {
        let (reply, rx) = mpsc::sync_channel(1);
        tx.try_send(Incoming {
            request: Request {
                v: VERSION,
                source,
                client: Some(client.into()),
                timeout_ms: 5000,
                op: Operation::Sessions,
            },
            inventory: Ok(vec![]),
            deadline: deadline(),
            reply,
        })
        .unwrap();
        replies.push(rx);
    }
    app.journal.filter(LogSource::Mcp, "ses_b", "");
    app.journal.info("Request #2 · MCP · ses_b");
    app.poll_control();
    assert!(replies.iter().all(|rx| rx.try_recv().unwrap().is_ok()));
    assert_eq!(app.journal.visible_len(), 2);
    for i in [0, 1] {
        let entry = app.journal.visible(i).unwrap();
        let JournalMessage::Control { request, .. } = &entry.message else {
            panic!()
        };
        assert_eq!(request.id, 2);
        for lang in Lang::ALL {
            assert!(entry.render(lang).contains('2'));
        }
    }
    app.journal.filter(LogSource::Cli, "ses_a", "");
    assert_eq!(app.journal.visible_len(), 2);
    app.journal.filter(LogSource::Control, "", "2");
    assert_eq!(app.journal.visible_len(), 2);
    app.journal.filter(LogSource::Control, "", "");
    assert_eq!(app.journal.visible_len(), 6);
    app.journal.filter(LogSource::All, "", "invalid");
    assert_eq!(app.journal.visible_len(), 0);
    app.journal.filter(LogSource::All, "", "");
    assert_eq!(app.journal.visible_len(), app.journal.entries().len());
}
