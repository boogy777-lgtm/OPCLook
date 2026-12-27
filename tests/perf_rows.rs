//! A4: timing of the row/tree bookkeeping with thousands of tags.
//!
//! Not part of the regular run (`#[ignore]`): wall-clock numbers depend on the
//! machine. Run with
//! `cargo test --release --test perf_rows -- --ignored --nocapture`
//! and compare before/after a change. Include fixture setup between timed sections only.
use opclook::app::App;
use opclook::bff::model::{
    BrowseNode, CommandKind, DataValue, EndpointSpec, EventKind, ItemInfo, NodeKind, Quality,
    QualityKind, Value,
};
use std::time::Instant;

const N: usize = 10_000;

fn app() -> App {
    let mut app = App::new_test();
    app.record_dispatches_for_test();
    app.seed_session(sid(1), EndpointSpec::ua("opc.tcp://127.0.0.1:4840"));
    app
}

fn good() -> Quality {
    Quality {
        code: 0,
        kind: QualityKind::Good,
        text: "Good".into(),
    }
}

#[test]
#[ignore = "timing measurement: cargo test --release --test perf_rows -- --ignored --nocapture"]
fn a4_ten_thousand_rows() {
    let mut app = app();

    // 1. add_items: duplicate check per item.
    let items: Vec<(String, String)> = (0..N)
        .map(|i| (format!("ns=2;i={i}"), format!("Tag{i}")))
        .collect();
    let started = Instant::now();
    assert!(app.add_items(sid(1), items));
    let add_items = started.elapsed();
    assert_eq!(app.rows().len(), N);

    // 2. one value per event (what an OPC UA subscription delivers).
    let keys: Vec<_> = app.rows().iter().map(|r| r.key).collect();
    // A real subscription is applied to registered rows. Complete AddItems once
    // and avoid a synthetic rebuild of the entire session on every notification.
    let request = app
        .dispatched_for_test()
        .iter()
        .find_map(|command| {
            if matches!(command.kind, CommandKind::AddItems { .. }) {
                command.request_id
            } else {
                None
            }
        })
        .expect("AddItems");
    let results = keys
        .iter()
        .map(|&key| {
            (
                key,
                Ok(ItemInfo {
                    da_access_rights: None,
                    ua_binding: None,
                    data_type: Some("Int64".into()),
                    type_id: None,
                    writable: false,
                }),
            )
        })
        .collect();
    app.on_event_for_test_with_request(sid(1), request, EventKind::AddItems { results });
    assert!(app.rows().iter().all(|row| !row.pending));
    app.tick_for_test();
    let started = Instant::now();
    for (i, key) in keys.iter().enumerate() {
        app.on_synced_event_for_test_at(
            sid(1),
            EventKind::Values {
                values: vec![(
                    *key,
                    DataValue {
                        value: Value::I64(i as i64),
                        quality: good(),
                        timestamp: None,
                        reason: None,
                        times: Default::default(),
                    },
                )],
            },
        );
    }
    let values = started.elapsed();
    assert!(
        app.rows()
            .iter()
            .enumerate()
            .all(|(i, row)| row.value == Value::I64(i as i64))
    );

    // 3. a branch with N children expanded.
    let mut tree = app_with_branch();
    let children: Vec<BrowseNode> = (0..N)
        .map(|i| BrowseNode {
            node_id: format!("ns=2;i={i}"),
            name: format!("Child{i}"),
            kind: NodeKind::Item,
            has_children: false,
        })
        .collect();
    let started = Instant::now();
    tree.on_event_for_test_at(
        sid(1),
        EventKind::Browse {
            node_id: "ns=1;s=Branch".to_string(),
            children,
        },
    );
    let browse = started.elapsed();
    assert_eq!(tree.sessions[0].tree().len(), N + 1);

    eprintln!("A4 n={N}");
    eprintln!("A4 add_items      {:>10.2?}", add_items);
    eprintln!("A4 {N} value events {:>10.2?}", values);
    eprintln!("A4 browse {N} children {:>7.2?}", browse);
}

fn app_with_branch() -> App {
    let mut app = app();
    app.on_event_for_test_at(
        sid(1),
        EventKind::Browse {
            node_id: String::new(),
            children: vec![BrowseNode {
                node_id: "ns=1;s=Branch".to_string(),
                name: "Branch".to_string(),
                kind: NodeKind::Branch,
                has_children: true,
            }],
        },
    );
    app
}

fn sid(raw: u64) -> opclook::bff::model::SessionId {
    opclook::bff::model::SessionId::new(raw).unwrap()
}
