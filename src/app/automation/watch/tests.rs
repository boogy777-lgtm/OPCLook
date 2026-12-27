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
