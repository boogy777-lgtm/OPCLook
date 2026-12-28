use super::*;
use crate::bff::model::{CommandKind, EndpointSpec, EventKind, NodeKind, Quality, RequestId};

const SID: SessionId = SessionId::FIRST;

fn desktop() -> App {
    let mut app = App::new_test();
    app.seed_session(SID, EndpointSpec::da("", "Test.Server"));
    app.record_dispatches_for_test();
    app
}

fn item(id: &str) -> BrowseNode {
    BrowseNode {
        node_id: id.into(),
        name: id.into(),
        kind: NodeKind::Item,
        has_children: false,
    }
}

fn in_flight(app: &App) -> RequestId {
    app.add_children[&SID].in_flight.as_ref().unwrap().0
}

fn answer(app: &mut App, request: RequestId, node: &str, children: Vec<BrowseNode>) {
    app.on_event_for_test_with_request(
        SID,
        request,
        EventKind::Browse {
            node_id: node.into(),
            children,
        },
    );
}

#[test]
fn inspect_filters_in_one_session_and_reports_quality_independently_of_limit() {
    let mut app = desktop();
    let other = SID.successor().unwrap();
    app.seed_session(other, EndpointSpec::ua("opc.tcp://localhost:4840"));
    app.seed_row(other, "PT0", "", Value::Empty);
    app.seed_row(SID, "PT1", "", Value::U64(u64::MAX));
    app.seed_row(SID, "unit.2", "PT2", Value::Bool(true));
    app.seed_row(SID, "PT3", "", Value::F64(2.0));
    app.seed_row(SID, "TT4", "", Value::Bool(false));
    app.rows_mut_for_test()[2].quality = RowQuality::Server(Quality::from_da(0x40));
    app.rows_mut_for_test()[3].quality = RowQuality::Server(Quality::from_da(0x20));
    let out = inspect(&app, SID, Some("PT"), true, 1).unwrap();
    assert_eq!(out["total"], 3);
    assert_eq!(out["good"], 1);
    assert_eq!(out["uncertain"], 1);
    assert_eq!(out["waiting"], 1);
    assert_eq!(out["truncated"], true);
    assert_eq!(out["rows"][0][1], "unit.2");
    assert_eq!(out["rows"][0][2], "uncertain");
    let summary = inspect(&app, SID, None, false, 0).unwrap();
    assert_eq!(summary["total"], 4);
    assert_eq!(summary["rows"], json!([]));
    assert!(summary.get("columns").is_none());
    assert_eq!(app.active_session, Some(other));
    assert!(app.dispatched_for_test().is_empty());
}

#[test]
fn stale_and_unconfirmed_samples_are_never_reported_as_good() {
    let mut app = desktop();
    app.seed_row(SID, "A", "", Value::I64(456));
    app.seed_row(SID, "B", "", Value::Bool(true));
    app.seed_row(SID, "C", "", Value::Bool(false));
    app.rows_mut_for_test()[0].quality = RowQuality::Error("stale".into());
    app.rows_mut_for_test()[1].quality = RowQuality::Waiting("waiting".into());
    app.rows_mut_for_test()[2].pending = true;
    let out = inspect(&app, SID, None, true, 3).unwrap();
    assert_eq!(out["bad"], 1);
    assert_eq!(out["waiting"], 2);
    assert_eq!(out["good"], 0);
    assert!(
        out["rows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r[4].is_null())
    );
    assert_eq!(out["rows"][0][8], true);
    app.sessions[0].state = SessionState::Disconnected;
    assert_eq!(inspect(&app, SID, None, true, 3).unwrap()["bad"], 3);
}

#[test]
fn existing_and_new_nodes_use_one_batch_without_changing_user_selection() {
    let mut app = desktop();
    let key = app.seed_row(SID, "old", "Old", Value::U64(u64::MAX));
    app.selected_rows.insert(key);
    app.seed_row(SID, "unrelated", "", Value::Bool(false));
    let mut watch = Watch::start(
        &mut app,
        SID,
        vec!["old".into(), "new".into(), "new".into(), "old".into()],
        None,
        20,
    )
    .unwrap();
    assert!(watch.poll(&mut app).is_none());
    let sent = app.dispatched_for_test();
    assert_eq!(sent.len(), 1);
    assert!(
        matches!(&sent[0].kind, CommandKind::AddItems {items} if items.len()==1 && items[0].item_id == "new")
    );
    watch.waiting_since = Some(Instant::now() - INITIAL_WAIT);
    let out = watch.poll(&mut app).unwrap().unwrap();
    assert_eq!(out["added"], 1);
    assert_eq!(out["total"], 2);
    assert_eq!(out["waiting"], 1);
    assert_eq!(out["rows"][0][4], u64::MAX.to_string());
    assert_eq!(out["rows"][1][2], "waiting");
    assert!(app.selected_rows.contains(&key));
}

#[test]
fn nested_folders_return_existing_and_new_rows_only_and_keep_the_same_identity() {
    let mut app = desktop();
    app.seed_row(SID, "old", "Old", Value::U64(7));
    let mut watch = Watch::start(&mut app, SID, vec![], Some("root".into()), 20).unwrap();
    assert!(watch.poll(&mut app).is_none());
    let root = in_flight(&app);
    let child = BrowseNode {
        kind: NodeKind::Branch,
        has_children: true,
        ..item("child")
    };
    answer(&mut app, root, "root", vec![child, item("old")]);
    app.pump_tree_browses();
    let next = in_flight(&app);
    answer(&mut app, next, "child", vec![item("old"), item("new")]);
    app.seed_row(SID, "manual", "", Value::I64(5));
    assert!(watch.poll(&mut app).is_none());
    let row = &mut app.rows_mut_for_test()[1];
    row.pending = false;
    row.value = Value::F64(2.5);
    row.quality = RowQuality::Server(Quality::from_da(0xc0));
    let out = watch.poll(&mut app).unwrap().unwrap();
    assert_eq!(out["added"], 1);
    assert_eq!(out["total"], 2);
    assert_eq!(out["good"], 2);
    assert_eq!(out["rows"][1][4], 2.5);
    assert_eq!(out["browse_errors"], 0);
    assert_eq!(out["capped"], false);
}

#[test]
fn competing_manual_walk_is_isolated_from_automation_and_its_late_replies() {
    let mut app = desktop();
    let mut job = Watch::start(&mut app, SID, vec![], Some("agent".into()), 5).unwrap();
    let old = in_flight(&app);
    app.start_add_children(SID, "manual");
    assert_eq!(job.poll(&mut app), Some(Err("watch_cancelled")));
    job.cancel(&mut app);
    assert!(matches!(
        Watch::start(&mut app, SID, vec![], Some("next".into()), 5),
        Err("session_busy")
    ));
    answer(&mut app, old, "agent", vec![item("late")]);
    app.pump_tree_browses();
    let current = in_flight(&app);
    answer(&mut app, current, "manual", vec![item("selected")]);
    assert_eq!(app.rows().len(), 1);
    assert_eq!(app.rows()[0].item_id, "selected");
}

#[test]
fn operator_replacement_under_the_same_name_never_retargets_a_pending_read() {
    let mut app = desktop();
    let first = app.seed_row(SID, "A", "", Value::U64(1));
    let second = app.seed_row(SID, "A", "", Value::U64(2));
    assert_eq!(app.key_for_item(SID, "A"), Some(first));
    let mut job = Watch::start(&mut app, SID, vec!["A".into()], None, 1).unwrap();
    assert!(app.dispatched_for_test().is_empty());
    app.rows_mut_for_test().remove(0);
    assert_eq!(app.key_for_item(SID, "A"), Some(second));
    assert_eq!(job.poll(&mut app), Some(Err("watch_changed")));
}

#[test]
fn reports_incomplete_walk_instead_of_an_empty_success() {
    let mut app = desktop();
    let mut job = Watch::start(&mut app, SID, vec![], Some("remote".into()), 5).unwrap();
    let request = in_flight(&app);
    app.advance_add_children(SID, request, None);
    assert_eq!(job.poll(&mut app), Some(Err("watch_browse_failed")));
}

#[test]
fn hostile_strings_and_complex_values_respect_the_response_budget() {
    let mut app = desktop();
    app.seed_row(SID, "huge", "", Value::Str("x".repeat(1 << 20)));
    app.seed_row(SID, "array", "", Value::Array(vec![Value::I64(1); 1000]));
    for i in 0..MAX_LIMIT {
        app.seed_row(
            SID,
            &format!("{}-{i}", "\0".repeat(2000)),
            "",
            Value::Str("\0".repeat(256)),
        );
    }
    let out = inspect(&app, SID, None, false, MAX_LIMIT).unwrap();
    assert_eq!(out["total"], MAX_LIMIT + 2);
    assert_eq!(out["omitted"], 2);
    assert_eq!(out["truncated"], true);
    assert!(serde_json::to_vec(&out).unwrap().len() < MAX_RESPONSE);
}

#[test]
fn ipc_never_reuses_a_pre_pause_sample_and_accepts_explicit_refresh_while_paused() {
    use crate::app::PendingCtx;
    use crate::bff::model::{DataValue, Event, Origin, ValueOrigin, ValueTimes};
    let mut app = desktop();
    let key = app.seed_row(SID, "A", "A", Value::I64(5));
    app.rows_mut_for_test()[0].da_access_rights = Some(1);
    app.rows_mut_for_test()[0].times.origin = ValueOrigin::Read;
    app.tick_for_test();
    app.select_only(0);
    let set_active = |app: &mut App, active: bool| {
        app.set_selected_da_active(active);
        let id = app
            .dispatched_for_test()
            .last()
            .unwrap()
            .request_id
            .unwrap();
        app.on_event(Event {
            owner: SID.into(),
            origin: Origin::Reply(id),
            kind: EventKind::DaActive {
                active,
                results: vec![(key, Ok(()))],
            },
        });
    };
    let assert_retained = |app: &App| {
        let out = inspect(app, SID, None, true, 1).unwrap();
        assert_eq!(out["waiting"], 1);
        assert_eq!(out["good"], 0);
        assert_eq!(out["rows"][0][8], true);
        assert!(out["rows"][0][4].is_null());
    };
    set_active(&mut app, false);
    assert_retained(&app);
    let values = |n, origin| EventKind::Values {
        values: vec![(
            key,
            DataValue {
                value: Value::I64(n),
                quality: Quality::from_da(0xc0),
                timestamp: None,
                times: ValueTimes::da(None, chrono::Utc::now(), origin),
                reason: None,
            },
        )],
    };
    app.on_synced_event_for_test_at(SID, values(6, ValueOrigin::Subscription));
    assert_retained(&app);
    assert!(matches!(app.rows()[0].value, Value::I64(5)));
    let request = if cfg!(windows) {
        app.refresh_selected_values();
        let due = app
            .engine
            .due(Instant::now(), Duration::from_secs(60), None);
        let [opclook_engine::Due::Read { keys, permit, .. }] = due.as_slice() else {
            panic!("expected a manual read")
        };
        app.engine
            .send_due_read(
                SID,
                Protocol::OpcDa,
                keys.clone(),
                *permit,
                PendingCtx::None,
            )
            .unwrap()
    } else {
        // Linux has no COM adapter. Exercise the same projection with an
        // injected read reply, with the native F5 path covered on Windows.
        app.send(SID, Protocol::OpcDa, CommandKind::Read { keys: vec![key] })
            .unwrap()
    };
    app.on_event(Event {
        owner: SID.into(),
        origin: Origin::Reply(request),
        kind: values(7, ValueOrigin::Read),
    });
    assert!(app.rows()[0].paused);
    let refreshed = inspect(&app, SID, None, false, 1).unwrap();
    assert_eq!(refreshed["rows"][0][4], "7");
    assert_eq!(refreshed["rows"][0][8], false);
    set_active(&mut app, true);
    assert_retained(&app);
    app.on_synced_event_for_test_at(SID, values(8, ValueOrigin::Subscription));
    assert_eq!(
        inspect(&app, SID, None, false, 1).unwrap()["rows"][0][4],
        "8"
    );
}

#[test]
fn ipc_and_watch_surface_unknown_da_outcomes_without_losing_native_quality() {
    use crate::app::WatchFilter;
    use crate::bff::model::{Event, Origin};
    let mut app = desktop();
    let key = app.seed_row(SID, "A", "A", Value::I64(5));
    app.rows_mut_for_test()[0].da_access_rights = Some(1);
    app.tick_for_test();
    app.select_only(0);
    app.set_selected_da_active(false);
    let id = app
        .dispatched_for_test()
        .last()
        .unwrap()
        .request_id
        .unwrap();
    app.set_watch_filter(WatchFilter::Issues);
    assert_eq!(app.visible_row_count(), 0);
    app.on_event(Event {
        owner: SID.into(),
        origin: Origin::Reply(id),
        kind: EventKind::DaActive {
            active: false,
            results: vec![],
        },
    });
    let out = inspect(&app, SID, None, true, 1).unwrap();
    assert_eq!(out["bad"], 1);
    assert_eq!(out["rows"][0][8], true);
    assert!(out["rows"][0][4].is_null());
    assert_eq!(app.row_key(0), Some(key));
    assert_eq!(app.rows()[0].quality.kind(), QualityKind::Good);
    app.set_watch_filter(WatchFilter::LocalError);
    assert_eq!(app.row_key(0), Some(key));
}

#[test]
fn monitor_page_sorts_exact_large_counters_and_bounds_projection_at_every_scale() {
    let mut app = desktop();
    let mut loaded = 0;
    for size in [10usize, 100, 1_000, 10_000] {
        for i in loaded..size {
            app.seed_row(
                SID,
                &format!("PT-{i:05}"),
                "Давление",
                Value::U64(u64::MAX - i as u64),
            );
        }
        loaded = size;
        let query = Page {
            sort: Some("value"),
            offset: (size - 7) as u32,
            limit: 4,
            ..Page::default()
        };
        let page = query.read(&app, SID).unwrap();
        assert_eq!(page["total"], size);
        assert_eq!(page["matching"], size);
        assert_eq!(page["good"], size);
        assert_eq!(page["next"], size - 3);
        assert_eq!(page["rows"][0][4], (u64::MAX - 6).to_string());
        assert_eq!(page["rows"][3][4], (u64::MAX - 3).to_string());
        let next = Page {
            offset: (size - 3) as u32,
            ..query
        };
        let last = next.read(&app, SID).unwrap();
        assert!(last["next"].is_null());
        assert_eq!(last["rows"][2][4], u64::MAX.to_string());
        assert_eq!(last["rows"][2][0], "1");
        assert_eq!(last["rows"][2][9], "Давление");
        assert!(serde_json::to_vec(&last).unwrap().len() < MAX_RESPONSE);
        let empty = Page {
            offset: u32::MAX,
            ..next
        }
        .read(&app, SID)
        .unwrap();
        assert!(empty["next"].is_null());
        assert_eq!(empty["rows"], json!([]));
    }
    assert!(app.dispatched_for_test().is_empty());
}

#[test]
fn monitor_filters_current_guards_and_rejects_replaced_keys() {
    let mut app = desktop();
    let a = app.seed_row(SID, "x", "Насос", Value::I64(5));
    app.seed_row(SID, "b", "Насос", Value::U64(7));
    app.seed_row(SID, "c", "Valve", Value::Bool(true));
    let rows = app.rows_mut_for_test();
    rows[0].quality = RowQuality::Server(Quality::from_da(0x44));
    rows[0].data_type = Some("Int64".into());
    rows[1].da_awaiting_sample = true;
    rows[1].paused = true;
    let query = Page {
        quality: Some("issues"),
        filter: Some("насОС"),
        sort: Some("key"),
        desc: true,
        limit: 10,
        ..Page::default()
    };
    let page = query.read(&app, SID).unwrap();
    assert_eq!(page["total"], 3);
    assert_eq!(page["matching"], 2);
    assert_eq!(page["good"], 1);
    assert_eq!(page["uncertain"], 1);
    assert_eq!(page["waiting"], 1);
    assert_eq!(page["rows"][0][2], "waiting");
    assert!(page["rows"][0][4].is_null());
    assert_eq!(page["rows"][0][8], true);
    assert_eq!(page["rows"][0][12], true);
    assert_eq!(page["rows"][1][10], "Int64");
    assert_eq!(page["rows"][1][11], "UNCERTAIN - LAST_USABLE");
    let keys = [u64::from(a.get())];
    let selected = Page {
        keys: &keys,
        limit: 1,
        ..Page::default()
    };
    assert_eq!(selected.read(&app, SID).unwrap()["total"], 1);
    app.rows_mut_for_test().remove(0);
    app.seed_row(SID, "x", "Насос", Value::I64(9));
    assert_eq!(selected.read(&app, SID), Err("watch_changed"));
    app.sessions[0].state = SessionState::Disconnected;
    let stopped = Page {
        quality: Some("stale"),
        limit: 10,
        ..Page::default()
    }
    .read(&app, SID)
    .unwrap();
    assert_eq!(stopped["state"], "disconnected");
    assert_eq!(stopped["bad"], 3);
    assert_eq!(stopped["matching"], 3);
}

#[test]
fn monitor_hostile_fields_shorten_the_page_and_keep_the_cursor_contiguous() {
    let mut app = desktop();
    for i in 0..MAX_LIMIT {
        app.seed_row(
            SID,
            &format!("{}-{i}", "\0".repeat(2000)),
            &"\0".repeat(512),
            Value::Str("\0".repeat(256)),
        );
    }
    let mut page = Page {
        limit: MAX_LIMIT,
        ..Page::default()
    };
    let mut seen = 0;
    loop {
        let out = page.read(&app, SID).unwrap();
        assert!(serde_json::to_vec(&out).unwrap().len() < MAX_RESPONSE);
        let rows = out["rows"].as_array().unwrap();
        assert!(!rows.is_empty());
        for row in rows {
            assert_eq!(row[0], (seen + 1).to_string());
            seen += 1;
        }
        let Some(next) = out["next"].as_u64() else {
            break;
        };
        assert_eq!(next, seen);
        page.offset = next as u32;
    }
    assert_eq!(seen, u64::from(MAX_LIMIT));
}
