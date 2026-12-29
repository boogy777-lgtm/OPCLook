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
fn session_list_reports_truncation_only_if_another_visible_session_exists() {
    let (mut app, _) = desktop();
    for i in 2..=MAX_LISTED_SESSIONS + 1 {
        app.seed_session(
            SessionId::new(i as u64).unwrap(),
            EndpointSpec::da("host", "Demo"),
        );
    }
    let list = session_list(&app, None);
    assert_eq!(
        list["sessions"].as_array().unwrap().len(),
        MAX_LISTED_SESSIONS
    );
    assert_eq!(list["truncated"], true);
    app.sessions.last_mut().unwrap().visible = false;
    assert_eq!(session_list(&app, None)["truncated"], false);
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

// The external browser/stdio harness supplies a disposable profile. This is
// the real GUI model + IPC server, with synthetic OPC dispatch replies only.
#[test]
#[ignore = "Driven by the Live Monitor integration harness in an isolated profile"]
fn monitor_fixture() {
    use crate::app::RowQuality;
    use crate::bff::model::{
        CommandKind, DataValue, ItemInfo, Owner, Quality, ValueOrigin, ValueTimes,
    };
    use chrono::Utc;
    use std::io::Write;

    let home = std::env::var_os("OPCLOOK_MONITOR_PROFILE").unwrap();
    assert!(std::path::Path::new(&home).is_absolute());
    for name in ["HOME", "LOCALAPPDATA"] {
        assert_eq!(std::env::var_os(name).as_ref(), Some(&home));
    }
    let count = std::env::var("OPCLOOK_MONITOR_FIXTURE")
        .unwrap()
        .parse::<usize>()
        .unwrap();
    assert!(matches!(count, 10 | 100 | 1000 | 10000));
    let mut app = App::new_test();
    app.record_dispatches_for_test();
    let da = ONE.successor().unwrap();
    app.seed_session(
        ONE,
        EndpointSpec::ua("opc.tcp://plc-01.example.invalid:4840/MPD"),
    );
    app.seed_session(da, EndpointSpec::da("SCADA-02", "Demo.OPC.2"));
    app.active_session = Some(ONE);
    let tags = [
        ("PT101", "Давление на входе", 12.48),
        ("PT102", "Давление на выходе", 9.18),
        ("FT103", "Расход раствора", 31.7),
        ("TT104", "Температура масла", 42.0),
        ("ZT105", "Положение штуцера", 66.5),
        ("CNT106", "Счётчик импульсов", 0.0),
        ("ST107", "Обороты насоса", 85.0),
        ("LT108", "Уровень в ёмкости", 74.2),
        ("PT109", "Давление масла", 2.85),
        ("TT110", "Температура раствора", 27.1),
    ];
    for (sid, size, prefix) in [(ONE, count, "ns=2;s="), (da, 10, "")] {
        for i in 0..size {
            let (tag, name, value) = tags[i % tags.len()];
            let id = format!("{prefix}Line{:03}.{tag}", 1 + i / tags.len());
            let name = if i == 127 {
                "INERT <img src=x onerror=alert(1)>"
            } else {
                name
            };
            let signal = if i == 5 {
                Signal::U64(u64::MAX)
            } else {
                Signal::F64(value)
            };
            app.seed_row(sid, &id, name, signal);
        }
    }
    let now = Utc::now();
    for (idx, row) in app.rows_mut_for_test().iter_mut().enumerate() {
        let i = if row.session == da { idx - count } else { idx };
        let (ua, label, classic) = match i % 100 {
            1 => (0x808a_0000, "BadNotConnected", 0x08),
            2 => (0x4090_0000, "UncertainLastUsableValue", 0x44),
            3 => (0x8032_0000, "BadWaitingForInitialData", 0x20),
            _ => (0, "Good", 0xc0),
        };
        row.quality = if i % 100 == 4 {
            RowQuality::Error("BadNoCommunication".into())
        } else if row.session == ONE {
            RowQuality::Server(Quality::from_ua(ua, label))
        } else {
            RowQuality::Server(Quality::from_da(classic))
        };
        row.data_type = Some(if i == 5 { "UInt64" } else { "Double" }.into());
        row.timestamp = Some(now - chrono::Duration::milliseconds((i % 41 + 3) as i64));
        row.times.received_at = Some(now);
    }
    app.sync_fixture_sessions();
    let inbox = if std::env::var("OPCLOOK_MONITOR_INBOX").as_deref() == Ok("1") {
        // Explicit test-only mode for CI sandboxes without OS sockets.
        // Keep the actual request decoder, queue, deadlines and GUI handler.
        let (sender, inbox) = mpsc::sync_channel(16);
        app.control = Some(Box::new(Control::new(inbox, None)));
        Some(sender)
    } else {
        app.start_control();
        assert!(app.control.is_some());
        None
    };

    fn children(node: &str, protocol: Protocol) -> Vec<BrowseNode> {
        let prefix = if protocol == Protocol::OpcUa {
            "ns=2;s="
        } else {
            ""
        };
        let definitions: &[(&str, &str, bool)] = match node.strip_prefix(prefix).unwrap_or(node) {
            "" => &[
                ("Pump", "Насосная станция", true),
                ("Choke", "Дроссельный манифольд", true),
                ("Diag", "Диагностика", true),
            ],
            "Pump" => &[
                ("Pump.Drive", "Привод", true),
                ("Pump.PT201", "Давление нагнетания", false),
                ("Pump.FT202", "Подача насоса", false),
            ],
            "Pump.Drive" => &[
                ("Pump.Drive.ST203", "Частота вращения", false),
                ("Pump.Drive.IT204", "Ток двигателя", false),
            ],
            "Choke" => &[
                ("Choke.ZT301", "Положение клапана", false),
                ("Choke.PT302", "Давление перед клапаном", false),
            ],
            "Diag" => &[
                ("Diag.Counter", "Счётчик циклов", false),
                ("Diag.ScanMs", "Время цикла", false),
            ],
            _ => &[],
        };
        definitions
            .iter()
            .map(|(id, name, branch)| BrowseNode {
                node_id: format!("{prefix}{id}"),
                name: (*name).into(),
                kind: if *branch {
                    NodeKind::Branch
                } else {
                    NodeKind::Item
                },
                has_children: *branch,
            })
            .collect()
    }

    let (done, stop) = mpsc::sync_channel(1);
    println!("OPCLOOK_FIXTURE_READY");
    std::io::stdout().flush().unwrap();
    std::thread::spawn(move || {
        use std::io::{BufRead, Read};
        let mut input = std::io::stdin().lock();
        let mut frame = Vec::new();
        loop {
            frame.clear();
            let mut reader = input.by_ref().take(opclook_control::MAX_REQUEST as u64 + 2);
            if reader.read_until(b'\n', &mut frame).is_err() || !frame.ends_with(b"\n") {
                break;
            }
            let Some(tx) = &inbox else {
                break;
            };
            frame.pop();
            if frame.last() == Some(&b'\r') {
                frame.pop();
            }
            let response = host::encode(host::forward(tx, &frame));
            let mut output = std::io::stdout().lock();
            if output.write_all(&response).is_err()
                || output.write_all(b"\n").is_err()
                || output.flush().is_err()
            {
                break;
            }
        }
        let _ = done.try_send(());
    });
    let until = Instant::now() + Duration::from_secs(240);
    let mut processed = 0;
    while Instant::now() < until && matches!(stop.try_recv(), Err(mpsc::TryRecvError::Empty)) {
        // Drive only GUI automation and the real folder state machine. Never
        // schedule background OPC reads, reconnects or physical adapters.
        if app.poll_control() | app.pump_tree_browses()
            || !app.add_children.is_empty()
            || app.control.as_ref().is_some_and(|c| !c.jobs.is_empty())
        {
            let commands = app.dispatched_for_test();
            let start = processed;
            processed = commands.len();
            for cmd in commands.into_iter().skip(start) {
                let (Owner::Session(sid), Some(request)) = (cmd.owner, cmd.request_id) else {
                    continue;
                };
                match cmd.kind {
                    CommandKind::Browse { node_id, .. } => {
                        let children = children(&node_id, cmd.protocol);
                        app.on_event_for_test_with_request(
                            sid,
                            request,
                            EventKind::Browse { node_id, children },
                        );
                    }
                    CommandKind::AddItems { items } => {
                        let results = items
                            .iter()
                            .map(|item| {
                                (
                                    item.key,
                                    Ok(ItemInfo {
                                        da_access_rights: (cmd.protocol == Protocol::OpcDa)
                                            .then_some(1),
                                        ua_binding: None,
                                        data_type: Some("Double".into()),
                                        type_id: None,
                                        writable: false,
                                    }),
                                )
                            })
                            .collect();
                        app.on_event_for_test_with_request(
                            sid,
                            request,
                            EventKind::AddItems { results },
                        );
                        let now = Utc::now();
                        let values = items
                            .iter()
                            .map(|item| {
                                (
                                    item.key,
                                    DataValue {
                                        value: Signal::F64(18.25),
                                        quality: if cmd.protocol == Protocol::OpcUa {
                                            Quality::from_ua(0, "Good")
                                        } else {
                                            Quality::from_da(0xc0)
                                        },
                                        timestamp: Some(now),
                                        times: if cmd.protocol == Protocol::OpcUa {
                                            ValueTimes::ua(
                                                Some(now),
                                                Some(now),
                                                now,
                                                ValueOrigin::Subscription,
                                            )
                                        } else {
                                            ValueTimes::da(
                                                Some(now),
                                                now,
                                                ValueOrigin::Subscription,
                                            )
                                        },
                                        reason: None,
                                    },
                                )
                            })
                            .collect();
                        app.on_synced_event_for_test_at(sid, EventKind::Values { values });
                    }
                    _ => {}
                }
            }
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    drop(app);
}

fn ui_epoch(app: &mut App, tx: &SyncSender<Incoming>) -> String {
    let list = enqueue(tx, Operation::UiSessions, deadline());
    assert!(!app.poll_control());
    let data = list.try_recv().unwrap().unwrap();
    data["sessions"][0]["epoch"].as_str().unwrap().to_owned()
}

fn ui_snapshot(epoch: &str, keys: Vec<u64>) -> Operation {
    Operation::UiSnapshot {
        session: ONE.get(),
        epoch: epoch.to_owned(),
        offset: 0,
        limit: 20,
        keys,
        filter: None,
        quality: None,
        sort: None,
        desc: false,
    }
}

#[test]
fn monitor_cache_read_is_quiet_and_cannot_retarget_selection_after_restart() {
    let (mut app, tx) = desktop();
    let other = ONE.successor().unwrap();
    let key = app.seed_row(ONE, "A", "A", Signal::I64(i64::MIN));
    app.seed_session(other, EndpointSpec::ua(URL));
    let foreign = app.seed_row(other, "A", "A", Signal::I64(5));
    let journal_size = app.journal.entries().len();
    let epoch = ui_epoch(&mut app, &tx);
    let read = |key| ui_snapshot(&epoch, vec![u64::from(key)]);
    let ok = enqueue(&tx, read(key.get()), deadline());
    let wrong = enqueue(&tx, read(foreign.get()), deadline());
    let late = enqueue(&tx, read(key.get()), Instant::now());
    assert!(!app.poll_control());
    let data = ok.try_recv().unwrap().unwrap();
    assert_eq!(data["rows"][0][4], i64::MIN.to_string());
    assert_eq!(data["total"], 1);
    assert_eq!(wrong.try_recv().unwrap(), Err("watch_changed"));
    assert_eq!(late.try_recv().unwrap(), Err("timeout"));
    assert_eq!(app.journal.entries().len(), journal_size);
    assert!(app.dispatched_for_test().is_empty());
    assert_eq!(app.active_session, Some(other));

    let (mut replacement, fresh_tx) = desktop();
    assert_eq!(replacement.seed_row(ONE, "A", "A", Signal::I64(77)), key);
    let stale = enqueue(&fresh_tx, read(key.get()), deadline());
    assert!(!replacement.poll_control());
    assert_eq!(stale.try_recv().unwrap(), Err("session_changed"));
    assert!(replacement.dispatched_for_test().is_empty());

    app.session_mut(ONE).unwrap().context_generation = Some(2);
    let changed = enqueue(
        &tx,
        Operation::UiWatch {
            session: ONE.get(),
            epoch,
            nodes: vec!["B".into()],
            folder: None,
            limit: 0,
        },
        deadline(),
    );
    assert!(app.poll_control());
    assert_eq!(changed.try_recv().unwrap(), Err("session_changed"));
    assert!(app.dispatched_for_test().is_empty());
}

#[test]
fn monitor_browse_pages_use_the_same_correlated_response_and_validate_epoch() {
    let (mut app, tx) = desktop();
    let epoch = ui_epoch(&mut app, &tx);
    let browse = || Operation::UiBrowse {
        session: ONE.get(),
        epoch: epoch.clone(),
        node: None,
        offset: 1,
        limit: 1,
    };
    let page = enqueue(&tx, browse(), deadline());
    assert!(app.poll_control());
    let id = app.pending_request_ids_for_test(ONE)[0];
    let children = ["A", "B", "C"]
        .into_iter()
        .map(|name| BrowseNode {
            node_id: name.into(),
            name: name.into(),
            kind: NodeKind::Item,
            has_children: false,
        })
        .collect();
    app.on_event_for_test_with_request(
        ONE,
        id,
        EventKind::Browse {
            node_id: String::new(),
            children,
        },
    );
    app.poll_control();
    let data = page.try_recv().unwrap().unwrap();
    assert_eq!(data["rows"][0][0], "B");
    assert_eq!(data["offset"], 1);
    assert_eq!(data["next"], 2);
    assert_eq!(data["total"], 3);
    app.session_mut(ONE).unwrap().visible = false;
    let hidden = enqueue(&tx, browse(), deadline());
    app.poll_control();
    assert_eq!(hidden.try_recv().unwrap(), Err("session_hidden"));
    assert_eq!(app.dispatched_for_test().len(), 1);
}
