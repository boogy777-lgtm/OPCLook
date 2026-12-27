//! R2 G/D matrix: actual Engine state transitions, mocked Gateway boundary.
use super::*;
use opclook_contract::model::{AcquisitionConfig, BackendMsg, ItemInfo, ItemSpec};

fn setup(now: Instant) -> (Engine<()>, SessionId, ItemKey) {
    let mut engine = Engine::<()>::default();
    engine.test_skip_dispatch = true;
    let session = SessionId::FIRST;
    let key = ItemKey::FIRST;
    let mut endpoint = EndpointSpec::ua("opc.tcp://127.0.0.1:4840");
    let mut profile = AcquisitionConfig::ua_default();
    profile.update_mode = opclook_contract::model::UpdateMode::Poll;
    profile.interval_ms = 1000;
    endpoint.acquisition = Some(profile);
    let connect = engine
        .send(
            session,
            Protocol::OpcUa,
            CommandKind::Connect {
                endpoint: endpoint.clone(),
            },
            (),
        )
        .unwrap();
    engine
        .accept_at(
            &Event {
                owner: session.into(),
                origin: Origin::Reply(connect),
                kind: EventKind::Connected {
                    endpoint,
                    info: BackendMsg::Raw(String::new()),
                },
            },
            now,
        )
        .unwrap();
    let add = engine
        .send(
            session,
            Protocol::OpcUa,
            CommandKind::AddItems {
                items: vec![ItemSpec {
                    ua_revision: 0,
                    ua_expected: None,
                    key,
                    item_id: "ns=2;s=tag".into(),
                }],
            },
            (),
        )
        .unwrap();
    engine
        .accept_at(
            &Event {
                owner: session.into(),
                origin: Origin::Reply(add),
                kind: EventKind::AddItems {
                    results: vec![(
                        key,
                        Ok(ItemInfo {
                            da_access_rights: None,
                            ua_binding: None,
                            data_type: None,
                            type_id: None,
                            writable: true,
                        }),
                    )],
                },
            },
            now,
        )
        .unwrap();
    (engine, session, key)
}

#[test]
fn disconnect_pending_does_not_schedule_a_read_without_a_current_epoch() {
    use opclook_contract::model::{ReadCancelReason, ReadNeed, ReadTerminalStatus};
    use std::sync::{Arc, Mutex};
    let now = Instant::now();
    let (mut engine, session, key) = setup(now);
    let observed = Arc::new(Mutex::new(Vec::new()));
    let sink = observed.clone();
    engine.set_read_terminal_sink(Some(Box::new(move |_, _, terminal| {
        sink.lock().unwrap().push(terminal.clone())
    })));
    engine.request_refresh(session, key).unwrap();
    engine
        .send(session, Protocol::OpcUa, CommandKind::Disconnect, ())
        .unwrap();
    assert_eq!(engine.connection_id(session), None);
    let permit_before = engine.next_permit;
    let due = engine.due(now + Duration::from_secs(10), Duration::from_secs(1), None);
    assert!(
        !due.iter().any(|event| matches!(event, Due::Read { .. })),
        "Read scheduled during pending Disconnect"
    );
    assert_eq!(engine.next_permit, permit_before);
    let observed = observed.lock().unwrap();
    assert_eq!(observed.len(), 1);
    assert!(observed[0].needs.contains(&ReadNeed::Initial));
    assert!(observed[0].needs.contains(&ReadNeed::ExplicitRefresh));
    assert!(matches!(
        observed[0].status,
        ReadTerminalStatus::Cancelled(ReadCancelReason::Disconnected)
    ));
}

fn csv_rows(data: &str) -> Vec<Vec<&str>> {
    data.lines()
        .skip(1)
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.split(',').collect())
        .collect()
}
fn bit(row: &[&str], i: usize) -> bool {
    assert!(row[i] == "0" || row[i] == "1");
    row[i] == "1"
}

fn reset(engine: &mut Engine<()>) {
    engine.sessions.clear();
    engine.requests.clear();
    engine.pending_adds.clear();
    engine.timeout_queued.clear();
    engine.route_events.clear();
    engine.next = Some(RequestId::FIRST);
    engine.next_permit = Some(1);
    engine.test_commands.borrow_mut().clear();
}

fn register(
    engine: &mut Engine<()>,
    now: Instant,
    profile: AcquisitionConfig,
    add: bool,
) -> (SessionId, ItemKey) {
    register_as(engine, now, profile, add, SessionId::FIRST)
}
fn register_as(
    engine: &mut Engine<()>,
    now: Instant,
    profile: AcquisitionConfig,
    add: bool,
    session: SessionId,
) -> (SessionId, ItemKey) {
    let key = ItemKey::FIRST;
    let mut endpoint = EndpointSpec::ua("opc.tcp://127.0.0.1:4840");
    endpoint.acquisition = Some(profile);
    let id = engine
        .send(
            session,
            Protocol::OpcUa,
            CommandKind::Connect {
                endpoint: endpoint.clone(),
            },
            (),
        )
        .unwrap();
    engine
        .accept_at(
            &Event {
                owner: session.into(),
                origin: Origin::Reply(id),
                kind: EventKind::Connected {
                    endpoint,
                    info: BackendMsg::Raw(String::new()),
                },
            },
            now,
        )
        .unwrap();
    if add {
        let id = engine
            .send(
                session,
                Protocol::OpcUa,
                CommandKind::AddItems {
                    items: vec![ItemSpec {
                        ua_revision: 0,
                        ua_expected: None,
                        key,
                        item_id: "ns=2;s=tag".into(),
                    }],
                },
                (),
            )
            .unwrap();
        engine
            .accept_at(
                &Event {
                    owner: session.into(),
                    origin: Origin::Reply(id),
                    kind: EventKind::AddItems {
                        results: vec![(
                            key,
                            Ok(ItemInfo {
                                da_access_rights: None,
                                ua_binding: None,
                                data_type: None,
                                type_id: None,
                                writable: true,
                            }),
                        )],
                    },
                },
                now,
            )
            .unwrap();
    }
    (session, key)
}
fn finish_read(
    engine: &mut Engine<()>,
    session: SessionId,
    id: RequestId,
    now: Instant,
) -> PendingRequest<()> {
    engine
        .accept_at(
            &Event {
                owner: session.into(),
                origin: Origin::Reply(id),
                kind: EventKind::Values { values: vec![] },
            },
            now,
        )
        .unwrap()
        .unwrap()
}

#[test]
fn d_csv_128_cases_exercise_real_demand_creation_and_dispatch() {
    use opclook_contract::model::{ReadNeed, UpdateMode, Value, WriteOutcome, WriteRequest};
    let rows = csv_rows(include_str!("../../../docs/testing/acquisition-demand.csv"));
    assert_eq!(rows.len(), 128);
    let mut engine = Engine::<()>::default();
    engine.test_skip_dispatch = true;
    let now = Instant::now();
    let mut issued = 0;
    for (index, row) in rows.iter().enumerate() {
        assert_eq!(row.len(), 9);
        assert_eq!(row[0], format!("D{index:03}"));
        let (poll, timer, initial, grace, wrote, readback, refresh, expected) = (
            bit(row, 1),
            bit(row, 2),
            bit(row, 3),
            bit(row, 4),
            bit(row, 5),
            bit(row, 6),
            bit(row, 7),
            bit(row, 8),
        );
        reset(&mut engine);
        let mut profile = AcquisitionConfig::ua_default();
        profile.update_mode = if poll {
            UpdateMode::Poll
        } else {
            UpdateMode::Subscription
        };
        profile.interval_ms = 1000;
        profile.read_after_write = readback;
        let registered_at = if grace {
            now - Duration::from_secs(2)
        } else {
            now
        };
        let (session, key) = register(&mut engine, registered_at, profile, true);
        if !initial {
            let id = engine
                .send(
                    session,
                    Protocol::OpcUa,
                    CommandKind::Read { keys: vec![key] },
                    (),
                )
                .unwrap();
            finish_read(&mut engine, session, id, now);
        }
        if wrote {
            let id = engine
                .send(
                    session,
                    Protocol::OpcUa,
                    CommandKind::Write {
                        request: WriteRequest {
                            ua_revision: 0,
                            key,
                            value: Value::I64(42),
                            type_hint: None,
                        },
                    },
                    (),
                )
                .unwrap();
            engine
                .accept_at(
                    &Event {
                        owner: session.into(),
                        origin: Origin::Reply(id),
                        kind: EventKind::Wrote {
                            key,
                            result: Ok(WriteOutcome::from_ua(0, "Good")),
                        },
                    },
                    now,
                )
                .unwrap();
        }
        if refresh {
            engine.request_refresh(session, key).unwrap();
        }
        engine.sessions.get_mut(&session).unwrap().last_poll = if timer {
            now - Duration::from_secs(2)
        } else {
            now
        };
        let due = engine.due(now, Duration::from_secs(1), None);
        let read = due.iter().find_map(|v| match v {
            Due::Read {
                session: s,
                keys,
                permit,
                ..
            } if *s == session => Some((keys.clone(), *permit)),
            _ => None,
        });
        assert_eq!(read.is_some(), expected, "{}", row[0]);
        if let Some((keys, permit)) = read {
            assert_eq!(keys, vec![key], "{}", row[0]);
            let id = engine
                .send_due_read(session, Protocol::OpcUa, keys, permit, ())
                .unwrap();
            let terminal = finish_read(&mut engine, session, id, now);
            let needs = &terminal.read_terminals[0].needs;
            if refresh {
                assert!(needs.contains(&ReadNeed::ExplicitRefresh), "{}", row[0]);
            }
            if wrote && readback {
                assert!(needs.contains(&ReadNeed::WriteReadback), "{}", row[0]);
            }
            if initial && (poll || grace) {
                assert!(needs.contains(&ReadNeed::Initial), "{}", row[0]);
            }
            if poll && timer {
                assert!(needs.contains(&ReadNeed::Poll), "{}", row[0]);
            }
            issued += 1;
        }
    }
    eprintln!(
        "D: {} CSV rows, {} actual dispatched reads, {} no-read",
        rows.len(),
        issued,
        rows.len() - issued
    );
}

#[test]
fn g_csv_128_rows_check_reachable_admission_and_early_guards() {
    use opclook_contract::model::{AcquisitionConfig, NodeClassFilter, PollFreshness, UpdateMode};
    let rows = csv_rows(include_str!(
        "../../../docs/testing/acquisition-read-gate.csv"
    ));
    assert_eq!(rows.len(), 128);
    let mut engine = Engine::<()>::default();
    engine.test_skip_dispatch = true;
    let now = Instant::now();
    let mut reachable = 0;
    let mut disconnected = 0;
    let mut stale_epoch = 0;
    let mut empty_keys = 0;
    let mut unsupported = 0;
    let mut unavailable_capability = 0;
    for (index, row) in rows.iter().enumerate() {
        assert_eq!(row.len(), 9);
        assert_eq!(row[0], format!("G{index:03}"));
        let (connected, epoch, keys, in_flight, browsing, demand, supported, expected) = (
            bit(row, 1),
            bit(row, 2),
            bit(row, 3),
            bit(row, 4),
            bit(row, 5),
            bit(row, 6),
            bit(row, 7),
            bit(row, 8),
        );
        reset(&mut engine);
        if !supported {
            assert!(!expected, "{}", row[0]);
            if supports_fresh_source(Protocol::OpcDa) {
                unavailable_capability += 1;
                continue;
            }
            let mut endpoint = EndpointSpec::da("", "test");
            let mut profile = AcquisitionConfig::da_available();
            profile.poll_freshness = PollFreshness::FreshSource;
            endpoint.acquisition = Some(profile);
            assert!(
                matches!(
                    engine.send(
                        SessionId::FIRST,
                        Protocol::OpcDa,
                        CommandKind::Connect { endpoint },
                        ()
                    ),
                    Err(DispatchError::InvalidAcquisition(
                        AcquisitionError::FreshnessUnsupported
                    ))
                ),
                "{}",
                row[0]
            );
            assert!(engine.requests.is_empty());
            unsupported += 1;
            continue;
        }
        let mut profile = AcquisitionConfig::ua_default();
        profile.update_mode = UpdateMode::Subscription;
        profile.read_after_write = false;
        profile.interval_ms = 1000;
        let (session, key) = register(&mut engine, now, profile, keys);
        engine.sessions.get_mut(&session).unwrap().last_poll = now;
        if !connected || !epoch {
            if demand && keys {
                engine.request_refresh(session, key).unwrap();
            }
            let id = engine
                .send(session, Protocol::OpcUa, CommandKind::Disconnect, ())
                .unwrap();
            if !connected {
                engine
                    .accept_at(
                        &Event {
                            owner: session.into(),
                            origin: Origin::Reply(id),
                            kind: EventKind::Disconnected {
                                reason: BackendMsg::Raw(String::new()),
                            },
                        },
                        now,
                    )
                    .unwrap();
                assert!(matches!(
                    engine.request_refresh(session, key),
                    Err(DemandError::SessionUnavailable)
                ));
                disconnected += 1;
            } else {
                assert_eq!(engine.connection_id(session), None);
                stale_epoch += 1;
            }
            assert!(!expected, "{}", row[0]);
            assert!(
                !engine
                    .due(now + Duration::from_secs(2), Duration::from_secs(1), None)
                    .iter()
                    .any(|e| matches!(e, Due::Read { .. })),
                "{}",
                row[0]
            );
            continue;
        }
        if !keys {
            if demand {
                assert!(matches!(
                    engine.request_refresh(session, key),
                    Err(DemandError::ItemNotRegistered)
                ));
            }
            assert!(!expected, "{}", row[0]);
            assert!(
                !engine
                    .due(now, Duration::from_secs(1), None)
                    .iter()
                    .any(|e| matches!(e, Due::Read { .. })),
                "{}",
                row[0]
            );
            empty_keys += 1;
            continue;
        }
        // Settle the registration's initial read before arranging these bits.
        let initial = engine
            .send(
                session,
                Protocol::OpcUa,
                CommandKind::Read { keys: vec![key] },
                (),
            )
            .unwrap();
        finish_read(&mut engine, session, initial, now);
        // Start Browse before the demand: an already accepted Browse may
        // coexist with a later demand under the fairness policy.
        if browsing {
            engine
                .send(
                    session,
                    Protocol::OpcUa,
                    CommandKind::Browse {
                        node_id: String::new(),
                        filter: NodeClassFilter::All,
                        view_id: None,
                    },
                    (),
                )
                .unwrap();
        }
        // Exercise the slot through an actual direct Read, not a synthetic flag.
        if in_flight {
            engine
                .send(
                    session,
                    Protocol::OpcUa,
                    CommandKind::Read { keys: vec![key] },
                    (),
                )
                .unwrap();
        }
        if demand {
            engine.request_refresh(session, key).unwrap();
        }
        let due = engine.due(now, Duration::from_secs(1), None);
        let read = due.iter().find_map(|event| match event {
            Due::Read { keys, permit, .. } => Some((keys.clone(), *permit)),
            _ => None,
        });
        assert_eq!(read.is_some(), expected, "{}", row[0]);
        if let Some((batch, permit)) = read {
            assert_eq!(batch, vec![key]);
            let id = engine
                .send_due_read(session, Protocol::OpcUa, batch, permit, ())
                .unwrap();
            let terminal = finish_read(&mut engine, session, id, now);
            assert_eq!(terminal.read_terminals.len(), 1);
        }
        reachable += 1;
    }
    assert_eq!(
        reachable + disconnected + stale_epoch + empty_keys + unsupported + unavailable_capability,
        128
    );
    eprintln!(
        "G: {} fully reachable; early disconnected={disconnected}, epoch={stale_epoch}, empty={empty_keys}, unsupported={unsupported}, capability unavailable={unavailable_capability}",
        reachable
    );
}

#[test]
fn pending_refresh_must_not_starve_under_continuous_browse_and_other_session_progresses() {
    use opclook_contract::model::{NodeClassFilter, UpdateMode};
    let now = Instant::now();
    let mut engine = Engine::<()>::default();
    engine.test_skip_dispatch = true;
    let mut profile = AcquisitionConfig::ua_default();
    profile.update_mode = UpdateMode::Subscription;
    profile.read_after_write = false;
    let (a, key) = register_as(&mut engine, now, profile.clone(), true, SessionId::FIRST);
    let (b, _) = register_as(&mut engine, now, profile, true, SessionId::new(2).unwrap());
    for session in [a, b] {
        let id = engine
            .send(
                session,
                Protocol::OpcUa,
                CommandKind::Read { keys: vec![key] },
                (),
            )
            .unwrap();
        finish_read(&mut engine, session, id, now);
        engine.request_refresh(session, key).unwrap();
    }
    let mut a_progress = false;
    let mut b_progress = false;
    for n in 0..8 {
        let browse = engine.send(
            a,
            Protocol::OpcUa,
            CommandKind::Browse {
                node_id: String::new(),
                filter: NodeClassFilter::All,
                view_id: None,
            },
            (),
        );
        if let Err(error) = &browse {
            assert_eq!(
                format!("{error:?}"),
                "ActionUnavailable(ReadPending)",
                "unexpected rejection"
            );
        }
        let at = now + Duration::from_millis(n * 100);
        for work in engine.due(at, Duration::from_secs(60), None) {
            if let Due::Read {
                session,
                protocol,
                keys,
                permit,
            } = work
            {
                let id = engine
                    .send_due_read(session, protocol, keys, permit, ())
                    .unwrap();
                let terminal = finish_read(&mut engine, session, id, at);
                assert!(!terminal.read_terminals.is_empty());
                if session == a {
                    a_progress = true;
                }
                if session == b {
                    b_progress = true;
                }
            }
        }
        if let Ok(id) = browse {
            engine
                .accept_at(
                    &Event {
                        owner: a.into(),
                        origin: Origin::Reply(id),
                        kind: EventKind::Browse {
                            node_id: String::new(),
                            children: vec![],
                        },
                    },
                    at,
                )
                .unwrap();
        }
    }
    assert!(b_progress, "session B must progress while A is busy");
    assert!(
        a_progress,
        "continuous Browse starves A's previously queued Refresh"
    );
}

#[test]
fn ua_read_timeout_does_not_schedule_pending_write_readback_before_disconnect() {
    use opclook_contract::model::{
        DataValue, ReadCancelReason, ReadNeed, ReadTerminalStatus, UpdateMode, Value, WriteOutcome,
        WriteRequest,
    };
    use std::sync::{Arc, Mutex};
    let now = Instant::now();
    let mut engine = Engine::<()>::default();
    engine.test_skip_dispatch = true;
    let mut profile = AcquisitionConfig::ua_default();
    profile.update_mode = UpdateMode::Subscription;
    profile.read_after_write = true;
    let (session, key) = register(&mut engine, now, profile.clone(), true);
    let initial = engine
        .send(
            session,
            Protocol::OpcUa,
            CommandKind::Read { keys: vec![key] },
            (),
        )
        .unwrap();
    finish_read(&mut engine, session, initial, now);
    let observed = Arc::new(Mutex::new(Vec::new()));
    let sink = observed.clone();
    engine.set_read_terminal_sink(Some(Box::new(move |_, epoch, terminal| {
        sink.lock().unwrap().push((epoch, terminal.clone()))
    })));
    let epoch = engine.connection_id(session).unwrap();
    // UA actor can process W1 first, then hold R1; consume W1 reply only after R1 dispatch.
    let write = engine
        .send(
            session,
            Protocol::OpcUa,
            CommandKind::Write {
                request: WriteRequest {
                    ua_revision: 0,
                    key,
                    value: Value::I64(42),
                    type_hint: None,
                },
            },
            (),
        )
        .unwrap();
    engine.request_refresh(session, key).unwrap();
    let work = engine.due(now, Duration::from_secs(60), None);
    let [Due::Read { keys, permit, .. }] = work.as_slice() else {
        panic!("first read due")
    };
    let read = engine
        .send_due_read(session, Protocol::OpcUa, keys.clone(), *permit, ())
        .unwrap();
    engine
        .accept_at(
            &Event {
                owner: session.into(),
                origin: Origin::Reply(write),
                kind: EventKind::Wrote {
                    key,
                    result: Ok(WriteOutcome::from_ua(0, "good")),
                },
            },
            now,
        )
        .unwrap();
    let timeout_reply = Event {
        owner: session.into(),
        origin: Origin::Reply(read),
        kind: EventKind::Values {
            values: vec![(
                key,
                DataValue::bad(BackendMsg::context("read", BackendMsg::TimeoutRead)),
            )],
        },
    };
    let timed = engine.accept_at(&timeout_reply, now).unwrap().unwrap();
    assert_eq!(timed.read_terminals.len(), 1);
    assert!(
        timed.read_terminals[0]
            .needs
            .contains(&ReadNeed::ExplicitRefresh)
    );
    assert!(
        matches!(&timed.read_terminals[0].status, ReadTerminalStatus::Received(v) if matches!(&v.reason, Some(BackendMsg::Context { cause, .. }) if matches!(cause.as_ref(), BackendMsg::TimeoutRead)))
    );
    assert!(
        engine.due(now, Duration::from_secs(60), None).is_empty(),
        "pending write readback must not dispatch after a UA timeout while worker closes"
    );
    engine
        .accept_at(
            &Event {
                owner: session.into(),
                origin: Origin::Session(epoch),
                kind: EventKind::SubscriptionState {
                    state: SubscriptionState::Active,
                },
            },
            now,
        )
        .unwrap();
    assert!(engine.due(now, Duration::from_secs(60), None).is_empty());
    assert!(matches!(
        engine.send(
            session,
            Protocol::OpcUa,
            CommandKind::Read { keys: vec![key] },
            ()
        ),
        Err(DispatchError::ReadBusy)
    ));
    assert!(engine.request_refresh(session, key).is_err());
    engine
        .accept_at(
            &Event {
                owner: session.into(),
                origin: Origin::Session(epoch),
                kind: EventKind::Disconnected {
                    reason: BackendMsg::SessionClosedAfterTimeout,
                },
            },
            now,
        )
        .unwrap();
    let seen = observed.lock().unwrap();
    assert_eq!(seen.len(), 2);
    assert_eq!(
        seen.iter()
            .filter(|(e, t)| *e == Some(epoch)
                && t.needs == vec![ReadNeed::WriteReadback]
                && matches!(
                    t.status,
                    ReadTerminalStatus::Cancelled(ReadCancelReason::Disconnected)
                ))
            .count(),
        1
    );
    drop(seen);
    assert!(engine.accept_at(&timeout_reply, now).is_err());
    let (same, same_key) = register_as(&mut engine, now, profile, true, session);
    assert_eq!((same, same_key), (session, key));
    assert_ne!(engine.connection_id(session), Some(epoch));
    let due = engine.due(now + Duration::from_secs(10), Duration::from_secs(60), None);
    let [Due::Read { keys, permit, .. }] = due.as_slice() else {
        panic!("new registration needs initial snapshot")
    };
    let snapshot = engine
        .send_due_read(session, Protocol::OpcUa, keys.clone(), *permit, ())
        .unwrap();
    let terminal = finish_read(&mut engine, session, snapshot, now);
    assert!(
        terminal.read_terminals[0]
            .needs
            .contains(&ReadNeed::Initial)
    );
}

#[test]
fn ua_read_timeout_gate_ignores_unrequested_key_and_other_failures() {
    use opclook_contract::model::{DataValue, UpdateMode};
    for (bad_key, reason) in [
        (true, BackendMsg::TimeoutRead),
        (false, BackendMsg::ServerReturnedNoValue),
    ] {
        let now = Instant::now();
        let mut engine = Engine::<()>::default();
        engine.test_skip_dispatch = true;
        let mut profile = AcquisitionConfig::ua_default();
        profile.update_mode = UpdateMode::Subscription;
        let (session, key) = register(&mut engine, now, profile, true);
        let initial = engine
            .send(
                session,
                Protocol::OpcUa,
                CommandKind::Read { keys: vec![key] },
                (),
            )
            .unwrap();
        finish_read(&mut engine, session, initial, now);
        engine.request_refresh(session, key).unwrap();
        let due = engine.due(now, Duration::from_secs(60), None);
        let [Due::Read { keys, permit, .. }] = due.as_slice() else {
            panic!("read due")
        };
        let read = engine
            .send_due_read(session, Protocol::OpcUa, keys.clone(), *permit, ())
            .unwrap();
        engine.request_refresh(session, key).unwrap();
        engine
            .accept_at(
                &Event {
                    owner: session.into(),
                    origin: Origin::Reply(read),
                    kind: EventKind::Values {
                        values: vec![(
                            if bad_key {
                                ItemKey::new(2).unwrap()
                            } else {
                                key
                            },
                            DataValue::bad(BackendMsg::context("read", reason)),
                        )],
                    },
                },
                now,
            )
            .unwrap();
        assert!(matches!(
            engine.session(session).unwrap().ua_recovery_phase,
            UaRecoveryPhase::Normal
        ));
        assert!(matches!(
            engine.due(now, Duration::from_secs(60), None).as_slice(),
            [Due::Read { .. }]
        ));
    }
}

#[test]
fn ua_read_timeout_gate_is_scoped_to_current_ua_read() {
    use opclook_contract::model::{DataValue, UpdateMode};
    for (da, wrong_epoch) in [(true, false), (false, true)] {
        let now = Instant::now();
        let mut engine = Engine::<()>::default();
        engine.test_skip_dispatch = true;
        let mut profile = AcquisitionConfig::ua_default();
        profile.update_mode = UpdateMode::Subscription;
        let (session, key) = register(&mut engine, now, profile, true);
        let initial = engine
            .send(
                session,
                Protocol::OpcUa,
                CommandKind::Read { keys: vec![key] },
                (),
            )
            .unwrap();
        finish_read(&mut engine, session, initial, now);
        engine.request_refresh(session, key).unwrap();
        let due = engine.due(now, Duration::from_secs(60), None);
        let [Due::Read { keys, permit, .. }] = due.as_slice() else {
            panic!("read due")
        };
        let read = engine
            .send_due_read(session, Protocol::OpcUa, keys.clone(), *permit, ())
            .unwrap();
        let reply = |id| Event {
            owner: session.into(),
            origin: Origin::Reply(id),
            kind: EventKind::Values {
                values: vec![(
                    key,
                    DataValue::bad(BackendMsg::context("read", BackendMsg::TimeoutRead)),
                )],
            },
        };
        assert!(
            engine
                .accept_at(&reply(RequestId::new(999_999).unwrap()), now)
                .is_err()
        );
        assert_eq!(
            engine.session(session).unwrap().ua_recovery_phase,
            UaRecoveryPhase::Normal
        );
        if da {
            engine.sessions.get_mut(&session).unwrap().endpoint.protocol = Protocol::OpcDa;
        }
        if wrong_epoch {
            engine
                .requests
                .get_mut(&(session.into(), read))
                .unwrap()
                .read_epoch = None;
        }
        engine.accept_at(&reply(read), now).unwrap();
        assert_eq!(
            engine.session(session).unwrap().ua_recovery_phase,
            UaRecoveryPhase::Normal
        );
    }
}

#[test]
fn ua_timeout_for_removed_inflight_key_still_stops_other_pending_read() {
    use opclook_contract::model::{
        DataValue, ReadCancelReason, ReadNeed, ReadTerminalStatus, UpdateMode,
    };
    use std::sync::{Arc, Mutex};
    let now = Instant::now();
    let mut engine = Engine::<()>::default();
    engine.test_skip_dispatch = true;
    let mut profile = AcquisitionConfig::ua_default();
    profile.update_mode = UpdateMode::Subscription;
    let (session, removed) = register(&mut engine, now, profile, true);
    let other = ItemKey::new(2).unwrap();
    let add = engine
        .send(
            session,
            Protocol::OpcUa,
            CommandKind::AddItems {
                items: vec![ItemSpec {
                    ua_revision: 0,
                    ua_expected: None,
                    key: other,
                    item_id: "ns=2;s=other".into(),
                }],
            },
            (),
        )
        .unwrap();
    engine
        .accept_at(
            &Event {
                owner: session.into(),
                origin: Origin::Reply(add),
                kind: EventKind::AddItems {
                    results: vec![(
                        other,
                        Ok(ItemInfo {
                            da_access_rights: None,
                            ua_binding: None,
                            data_type: None,
                            type_id: None,
                            writable: true,
                        }),
                    )],
                },
            },
            now,
        )
        .unwrap();
    let initial = engine
        .send(
            session,
            Protocol::OpcUa,
            CommandKind::Read {
                keys: vec![removed, other],
            },
            (),
        )
        .unwrap();
    finish_read(&mut engine, session, initial, now);
    let observed = Arc::new(Mutex::new(Vec::new()));
    let sink = observed.clone();
    engine.set_read_terminal_sink(Some(Box::new(move |_, _, terminal| {
        sink.lock().unwrap().push(terminal.clone());
    })));
    let epoch = engine.connection_id(session).unwrap();
    engine.request_refresh(session, removed).unwrap();
    let due = engine.due(now, Duration::from_secs(60), None);
    let [Due::Read { keys, permit, .. }] = due.as_slice() else {
        panic!("read due")
    };
    let read = engine
        .send_due_read(session, Protocol::OpcUa, keys.clone(), *permit, ())
        .unwrap();
    engine
        .send(
            session,
            Protocol::OpcUa,
            CommandKind::RemoveItems {
                keys: vec![removed],
            },
            (),
        )
        .unwrap();
    engine.request_refresh(session, other).unwrap();
    let timed = engine
        .accept_at(
            &Event {
                owner: session.into(),
                origin: Origin::Reply(read),
                kind: EventKind::Values {
                    values: vec![(
                        removed,
                        DataValue::bad(BackendMsg::context("read", BackendMsg::TimeoutRead)),
                    )],
                },
            },
            now,
        )
        .unwrap()
        .unwrap();
    assert!(
        timed.read_terminals.is_empty(),
        "removed item was already cancelled"
    );
    assert!(
        engine.due(now, Duration::from_secs(60), None).is_empty(),
        "timeout for originally requested removed key must still stop reads"
    );
    engine
        .accept_at(
            &Event {
                owner: session.into(),
                origin: Origin::Session(epoch),
                kind: EventKind::Disconnected {
                    reason: BackendMsg::SessionClosedAfterTimeout,
                },
            },
            now,
        )
        .unwrap();
    let terminals = observed.lock().unwrap();
    assert_eq!(terminals.len(), 2);
    assert!(terminals.iter().any(|t| t.key == removed
        && matches!(
            t.status,
            ReadTerminalStatus::Cancelled(ReadCancelReason::Removed)
        )));
    assert!(terminals.iter().any(|t| t.key == other
        && t.needs == vec![ReadNeed::ExplicitRefresh]
        && matches!(
            t.status,
            ReadTerminalStatus::Cancelled(ReadCancelReason::Disconnected)
        )));
}

#[test]
fn failed_browse_releases_waiting_refresh_without_accepting_late_reply() {
    use opclook_contract::model::{
        DataValue, NodeClassFilter, PollFreshness, Quality, ReadNeed, ReadTerminalStatus,
        UpdateMode, Value,
    };

    let now = Instant::now();
    let mut engine = Engine::<()>::default();
    engine.test_skip_dispatch = true;
    let mut profile = AcquisitionConfig::ua_default();
    profile.update_mode = UpdateMode::Poll;
    profile.interval_ms = 60_000;
    profile.poll_freshness = PollFreshness::CacheAllowed;
    let (session, key) = register(&mut engine, now, profile, true);
    let initial = engine
        .send(
            session,
            Protocol::OpcUa,
            CommandKind::Read { keys: vec![key] },
            (),
        )
        .unwrap();
    finish_read(&mut engine, session, initial, now);
    let browse = engine
        .send(
            session,
            Protocol::OpcUa,
            CommandKind::Browse {
                node_id: String::new(),
                filter: NodeClassFilter::All,
                view_id: None,
            },
            (),
        )
        .unwrap();
    engine.request_refresh(session, key).unwrap();
    assert!(engine.due(now, Duration::from_secs(60), None).is_empty());

    let error = Event {
        owner: session.into(),
        origin: Origin::Reply(browse),
        kind: EventKind::Error {
            operation: Operation::Browse,
            message: BackendMsg::raw("browse rejected"),
        },
    };
    assert_eq!(
        engine.accept_at(&error, now).unwrap().unwrap().operation,
        Operation::Browse
    );
    let late = Event {
        owner: session.into(),
        origin: Origin::Reply(browse),
        kind: EventKind::Browse {
            node_id: String::new(),
            children: vec![],
        },
    };
    assert!(engine.accept_at(&late, now).is_err());
    let due = engine.due(now, Duration::from_secs(60), None);
    let [
        Due::Read {
            session: target,
            protocol,
            keys,
            permit,
        },
    ] = due.as_slice()
    else {
        panic!("failed Browse must release the waiting Refresh")
    };
    assert_eq!(*target, session);
    assert_eq!(keys, &[key]);
    let read = engine
        .send_due_read(*target, *protocol, keys.clone(), *permit, ())
        .unwrap();
    assert!(matches!(
        &engine.test_commands.borrow().last().unwrap().kind,
        CommandKind::Read { keys } if keys == &vec![key]
    ));
    let done = engine
        .accept_at(
            &Event {
                owner: session.into(),
                origin: Origin::Reply(read),
                kind: EventKind::Values {
                    values: vec![(
                        key,
                        DataValue {
                            value: Value::I64(42),
                            quality: Quality::from_ua(0, "good"),
                            timestamp: None,
                            times: Default::default(),
                            reason: None,
                        },
                    )],
                },
            },
            now,
        )
        .unwrap()
        .unwrap();
    assert_eq!(done.read_terminals.len(), 1);
    let terminal = &done.read_terminals[0];
    assert_eq!(terminal.key, key);
    assert_eq!(terminal.needs, vec![ReadNeed::ExplicitRefresh]);
    assert!(matches!(terminal.status, ReadTerminalStatus::Received(_)));
    assert!(engine.due(now, Duration::from_secs(60), None).is_empty());
}

#[test]
fn held_browse_coalesces_strong_demands_without_blocking_another_session() {
    use opclook_contract::model::{
        DataValue, NodeClassFilter, PollFreshness, Quality, ReadNeed, ReadTerminalStatus,
        UpdateMode, Value, WriteOutcome, WriteRequest,
    };
    let now = Instant::now();
    let mut engine = Engine::<()>::default();
    engine.test_skip_dispatch = true;
    let mut profile = AcquisitionConfig::ua_default();
    profile.update_mode = UpdateMode::Poll;
    profile.interval_ms = 60_000;
    profile.poll_freshness = PollFreshness::CacheAllowed;
    profile.read_after_write = true;
    let (a, key) = register_as(&mut engine, now, profile.clone(), true, SessionId::FIRST);
    let (b, _) = register_as(&mut engine, now, profile, true, SessionId::new(2).unwrap());
    for session in [a, b] {
        let initial = engine
            .send(
                session,
                Protocol::OpcUa,
                CommandKind::Read { keys: vec![key] },
                (),
            )
            .unwrap();
        finish_read(&mut engine, session, initial, now);
    }
    let browse = || CommandKind::Browse {
        node_id: String::new(),
        filter: NodeClassFilter::All,
        view_id: None,
    };
    let held = engine.send(a, Protocol::OpcUa, browse(), ()).unwrap();
    engine.request_refresh(a, key).unwrap();
    engine.request_refresh(a, key).unwrap();
    let write = engine
        .send(
            a,
            Protocol::OpcUa,
            CommandKind::Write {
                request: WriteRequest {
                    ua_revision: 0,
                    key,
                    value: Value::I64(42),
                    type_hint: None,
                },
            },
            (),
        )
        .unwrap();
    engine
        .accept_at(
            &Event {
                owner: a.into(),
                origin: Origin::Reply(write),
                kind: EventKind::Wrote {
                    key,
                    result: Ok(WriteOutcome::from_ua(0, "good")),
                },
            },
            now,
        )
        .unwrap();
    engine.request_refresh(b, key).unwrap();
    let due = engine.due(now, Duration::from_secs(60), None);
    let [
        Due::Read {
            session,
            protocol,
            keys,
            permit,
        },
    ] = due.as_slice()
    else {
        panic!("only session B may read while A Browse is held")
    };
    assert_eq!(*session, b);
    assert_eq!(keys, &[key]);
    let b_read = engine
        .send_due_read(*session, *protocol, keys.clone(), *permit, ())
        .unwrap();
    let b_terminal = finish_read(&mut engine, b, b_read, now);
    assert_eq!(b_terminal.read_terminals.len(), 1);
    assert!(
        b_terminal.read_terminals[0]
            .needs
            .contains(&ReadNeed::ExplicitRefresh)
    );
    assert!(matches!(
        b_terminal.read_terminals[0].status,
        ReadTerminalStatus::MissingResult
    ));
    assert!(engine.due(now, Duration::from_secs(60), None).is_empty());
    assert!(matches!(
        engine.send(a, Protocol::OpcUa, browse(), ()),
        Err(DispatchError::ActionUnavailable(
            ActionUnavailable::ReadPending
        ))
    ));
    engine
        .accept_at(
            &Event {
                owner: a.into(),
                origin: Origin::Reply(held),
                kind: EventKind::Browse {
                    node_id: String::new(),
                    children: vec![],
                },
            },
            now,
        )
        .unwrap();
    assert!(matches!(
        engine.send(a, Protocol::OpcUa, browse(), ()),
        Err(DispatchError::ActionUnavailable(
            ActionUnavailable::ReadPending
        ))
    ));
    let due = engine.due(now, Duration::from_secs(60), None);
    let [
        Due::Read {
            session,
            protocol,
            keys,
            permit,
        },
    ] = due.as_slice()
    else {
        panic!("coalesced A read must become due")
    };
    assert_eq!(*session, a);
    assert_eq!(keys, &[key]);
    let read = engine
        .send_due_read(*session, *protocol, keys.clone(), *permit, ())
        .unwrap();
    assert!(
        matches!(
            &engine.test_commands.borrow().last().unwrap().kind,
            CommandKind::Read { keys } if keys == &vec![key]
        ),
        "strong demands must select UA FreshSource even with CacheAllowed"
    );
    let done = engine
        .accept_at(
            &Event {
                owner: a.into(),
                origin: Origin::Reply(read),
                kind: EventKind::Values {
                    values: vec![(
                        key,
                        DataValue {
                            value: Value::I64(42),
                            quality: Quality::from_ua(0, "good"),
                            timestamp: None,
                            times: Default::default(),
                            reason: None,
                        },
                    )],
                },
            },
            now,
        )
        .unwrap()
        .unwrap();
    assert_eq!(done.read_terminals.len(), 1);
    let terminal = &done.read_terminals[0];
    assert_eq!(terminal.key, key);
    assert_eq!(terminal.needs.len(), 2);
    assert!(terminal.needs.contains(&ReadNeed::ExplicitRefresh));
    assert!(terminal.needs.contains(&ReadNeed::WriteReadback));
    assert!(matches!(terminal.status, ReadTerminalStatus::Received(_)));
    assert!(engine.due(now, Duration::from_secs(60), None).is_empty());
    assert!(engine.send(a, Protocol::OpcUa, browse(), ()).is_ok());
}

#[test]
fn writes_before_dispatch_coalesce_but_later_write_and_push_need_another_read() {
    use opclook_contract::model::{
        DataValue, Quality, ReadNeed, UpdateMode, Value, WriteOutcome, WriteRequest,
    };
    let now = Instant::now();
    let mut engine = Engine::<()>::default();
    engine.test_skip_dispatch = true;
    let mut profile = AcquisitionConfig::ua_default();
    profile.update_mode = UpdateMode::Subscription;
    profile.read_after_write = true;
    let (session, key) = register(&mut engine, now, profile, true);
    let initial = engine
        .send(
            session,
            Protocol::OpcUa,
            CommandKind::Read { keys: vec![key] },
            (),
        )
        .unwrap();
    finish_read(&mut engine, session, initial, now);
    let write = |engine: &mut Engine<()>| {
        let id = engine
            .send(
                session,
                Protocol::OpcUa,
                CommandKind::Write {
                    request: WriteRequest {
                        ua_revision: 0,
                        key,
                        value: Value::I64(42),
                        type_hint: None,
                    },
                },
                (),
            )
            .unwrap();
        engine
            .accept_at(
                &Event {
                    owner: session.into(),
                    origin: Origin::Reply(id),
                    kind: EventKind::Wrote {
                        key,
                        result: Ok(WriteOutcome::from_ua(0, "good")),
                    },
                },
                now,
            )
            .unwrap();
    };
    write(&mut engine);
    write(&mut engine);
    let first_due = engine.due(now, Duration::from_secs(60), None);
    let [Due::Read { keys, permit, .. }] = first_due.as_slice() else {
        panic!("first read due")
    };
    let first = engine
        .send_due_read(session, Protocol::OpcUa, keys.clone(), *permit, ())
        .unwrap();
    write(&mut engine);
    let epoch = engine.connection_id(session).unwrap();
    engine
        .accept_at(
            &Event {
                owner: session.into(),
                origin: Origin::Session(epoch),
                kind: EventKind::Values {
                    values: vec![(
                        key,
                        DataValue {
                            value: Value::I64(42),
                            quality: Quality::from_ua(0, "good"),
                            timestamp: None,
                            times: Default::default(),
                            reason: None,
                        },
                    )],
                },
            },
            now,
        )
        .unwrap();
    assert!(
        engine.due(now, Duration::from_secs(60), None).is_empty(),
        "one read slot must remain occupied"
    );
    let old = finish_read(&mut engine, session, first, now);
    assert_eq!(old.read_terminals.len(), 1);
    assert_eq!(
        old.read_terminals[0]
            .needs
            .iter()
            .filter(|n| **n == ReadNeed::WriteReadback)
            .count(),
        1
    );
    let second_due = engine.due(now, Duration::from_secs(60), None);
    let [Due::Read { keys, permit, .. }] = second_due.as_slice() else {
        panic!("later write still needs readback")
    };
    let second = engine
        .send_due_read(session, Protocol::OpcUa, keys.clone(), *permit, ())
        .unwrap();
    assert_ne!(first, second);
    let new = finish_read(&mut engine, session, second, now);
    assert_eq!(new.read_terminals.len(), 1);
    assert!(
        new.read_terminals[0]
            .needs
            .contains(&ReadNeed::WriteReadback)
    );
}

#[test]
fn late_read_reply_cannot_complete_a_new_connection_epoch() {
    use opclook_contract::model::{ReadNeed, UpdateMode};
    let now = Instant::now();
    let mut engine = Engine::<()>::default();
    engine.test_skip_dispatch = true;
    let mut profile = AcquisitionConfig::ua_default();
    profile.update_mode = UpdateMode::Subscription;
    let (session, key) = register(&mut engine, now, profile.clone(), true);
    engine.request_refresh(session, key).unwrap();
    let old_due = engine.due(now, Duration::from_secs(60), None);
    let [Due::Read { keys, permit, .. }] = old_due.as_slice() else {
        panic!("old due")
    };
    let old = engine
        .send_due_read(session, Protocol::OpcUa, keys.clone(), *permit, ())
        .unwrap();
    engine
        .send(session, Protocol::OpcUa, CommandKind::Disconnect, ())
        .unwrap();
    // Reconnect through Engine; request IDs do not get reset.
    let (new_session, new_key) = register_as(&mut engine, now, profile, true, session);
    assert_eq!((new_session, new_key), (session, key));
    engine.request_refresh(session, key).unwrap();
    let next_due = engine.due(now, Duration::from_secs(60), None);
    let [Due::Read { keys, permit, .. }] = next_due.as_slice() else {
        panic!("new due")
    };
    let current = engine
        .send_due_read(session, Protocol::OpcUa, keys.clone(), *permit, ())
        .unwrap();
    assert_ne!(old, current);
    assert!(
        engine
            .accept_at(
                &Event {
                    owner: session.into(),
                    origin: Origin::Reply(old),
                    kind: EventKind::Values { values: vec![] }
                },
                now
            )
            .is_err()
    );
    assert!(engine.has_pending(session, current));
    let terminal = finish_read(&mut engine, session, current, now);
    assert!(
        terminal.read_terminals[0]
            .needs
            .contains(&ReadNeed::ExplicitRefresh)
    );
}

#[test]
fn removed_inflight_key_gets_one_cancel_and_late_reply_cannot_revive_it() {
    use opclook_contract::model::{ReadCancelReason, ReadTerminalStatus, UpdateMode};
    use std::sync::{Arc, Mutex};
    let now = Instant::now();
    let mut engine = Engine::<()>::default();
    engine.test_skip_dispatch = true;
    let mut profile = AcquisitionConfig::ua_default();
    profile.update_mode = UpdateMode::Subscription;
    let (session, key) = register(&mut engine, now, profile, true);
    let observed = Arc::new(Mutex::new(Vec::new()));
    let sink = observed.clone();
    engine.set_read_terminal_sink(Some(Box::new(move |_, _, terminal| {
        sink.lock().unwrap().push(terminal.clone())
    })));
    engine.request_refresh(session, key).unwrap();
    let due = engine.due(now, Duration::from_secs(60), None);
    let [Due::Read { keys, permit, .. }] = due.as_slice() else {
        panic!("read due")
    };
    let read = engine
        .send_due_read(session, Protocol::OpcUa, keys.clone(), *permit, ())
        .unwrap();
    let remove = engine
        .send(
            session,
            Protocol::OpcUa,
            CommandKind::RemoveItems { keys: vec![key] },
            (),
        )
        .unwrap();
    engine
        .accept_at(
            &Event {
                owner: session.into(),
                origin: Origin::Reply(remove),
                kind: EventKind::Removed { keys: vec![key] },
            },
            now,
        )
        .unwrap();
    let pending = finish_read(&mut engine, session, read, now);
    assert!(pending.read_terminals.is_empty());
    assert!(!engine.session(session).unwrap().items.contains_key(&key));
    let observed = observed.lock().unwrap();
    assert_eq!(observed.len(), 1);
    assert!(matches!(
        observed[0].status,
        ReadTerminalStatus::Cancelled(ReadCancelReason::Removed)
    ));
}

#[test]
fn multi_key_batch_reports_independent_needs_and_missing_value() {
    use opclook_contract::model::{
        DataValue, Quality, ReadNeed, ReadTerminalStatus, UpdateMode, Value, WriteOutcome,
        WriteRequest,
    };
    let now = Instant::now();
    let mut engine = Engine::<()>::default();
    engine.test_skip_dispatch = true;
    let mut profile = AcquisitionConfig::ua_default();
    profile.update_mode = UpdateMode::Subscription;
    profile.read_after_write = true;
    let (session, first) = register(&mut engine, now, profile, true);
    let second = ItemKey::new(2).unwrap();
    let id = engine
        .send(
            session,
            Protocol::OpcUa,
            CommandKind::AddItems {
                items: vec![ItemSpec {
                    ua_revision: 0,
                    ua_expected: None,
                    key: second,
                    item_id: "ns=2;s=second".into(),
                }],
            },
            (),
        )
        .unwrap();
    engine
        .accept_at(
            &Event {
                owner: session.into(),
                origin: Origin::Reply(id),
                kind: EventKind::AddItems {
                    results: vec![(
                        second,
                        Ok(ItemInfo {
                            da_access_rights: None,
                            ua_binding: None,
                            data_type: None,
                            type_id: None,
                            writable: true,
                        }),
                    )],
                },
            },
            now,
        )
        .unwrap();
    let id = engine
        .send(
            session,
            Protocol::OpcUa,
            CommandKind::Read {
                keys: vec![first, second],
            },
            (),
        )
        .unwrap();
    finish_read(&mut engine, session, id, now);
    let id = engine
        .send(
            session,
            Protocol::OpcUa,
            CommandKind::Write {
                request: WriteRequest {
                    ua_revision: 0,
                    key: first,
                    value: Value::I64(10),
                    type_hint: None,
                },
            },
            (),
        )
        .unwrap();
    engine
        .accept_at(
            &Event {
                owner: session.into(),
                origin: Origin::Reply(id),
                kind: EventKind::Wrote {
                    key: first,
                    result: Ok(WriteOutcome::from_ua(0, "good")),
                },
            },
            now,
        )
        .unwrap();
    engine.request_refresh(session, second).unwrap();
    let work = engine.due(now, Duration::from_secs(60), None);
    let [Due::Read { keys, permit, .. }] = work.as_slice() else {
        panic!("combined read")
    };
    assert_eq!(keys, &vec![first, second]);
    let id = engine
        .send_due_read(session, Protocol::OpcUa, keys.clone(), *permit, ())
        .unwrap();
    let pending = engine
        .accept_at(
            &Event {
                owner: session.into(),
                origin: Origin::Reply(id),
                kind: EventKind::Values {
                    values: vec![(
                        first,
                        DataValue {
                            value: Value::I64(10),
                            quality: Quality::from_ua(0, "good"),
                            timestamp: None,
                            times: Default::default(),
                            reason: None,
                        },
                    )],
                },
            },
            now,
        )
        .unwrap()
        .unwrap();
    assert_eq!(pending.read_terminals.len(), 2);
    let a = pending
        .read_terminals
        .iter()
        .find(|t| t.key == first)
        .unwrap();
    assert!(a.needs.contains(&ReadNeed::WriteReadback));
    assert!(matches!(a.status, ReadTerminalStatus::Received(_)));
    let b = pending
        .read_terminals
        .iter()
        .find(|t| t.key == second)
        .unwrap();
    assert!(b.needs.contains(&ReadNeed::ExplicitRefresh));
    assert!(matches!(b.status, ReadTerminalStatus::MissingResult));
}

#[test]
fn browse_uses_actual_legacy_initial_grace_and_does_not_block_periodic_poll() {
    let now = Instant::now();
    let (mut engine, session, key) = setup(now);
    {
        let view = engine.sessions.get_mut(&session).unwrap();
        view.endpoint.acquisition = None;
        view.items.insert(key, false);
        view.pending_initial.insert(key, now);
    }
    assert!(engine.browse_deferred_at(session, now));
    assert!(engine.due(now, Duration::from_secs(100), None).is_empty());
    assert!(!engine.browse_deferred_at(session, now + Duration::from_secs(2)));
    assert!(engine.browse_deferred_at(session, now + Duration::from_secs(100)));
    engine
        .sessions
        .get_mut(&session)
        .unwrap()
        .pending_initial
        .clear();
    assert!(
        !engine.browse_deferred_at(session, now + Duration::from_secs(1000)),
        "periodic poll alone must not starve browse"
    );
}
