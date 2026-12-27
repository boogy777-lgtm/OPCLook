//! Display values, expansion budgets, quality, and flash timing.
use opclook::app::App;
use opclook::bff::model::{
    DataValue, EndpointSpec, EventKind, ItemKey, Quality, QualityKind, Value,
};

fn quality(kind: QualityKind) -> Quality {
    let (code, text) = match kind {
        QualityKind::Good => (0xC0, "GOOD"),
        QualityKind::Uncertain => (0x40, "UNCERTAIN"),
        QualityKind::Bad => (0x00, "BAD"),
    };
    Quality {
        code,
        kind,
        text: text.into(),
    }
}

fn push_value(app: &mut App, key: ItemKey, value: Value, kind: QualityKind) {
    app.on_event_for_test_at(
        sid(1),
        EventKind::Values {
            values: vec![(
                key,
                DataValue {
                    value,
                    quality: quality(kind),
                    timestamp: None,
                    reason: None,
                    times: Default::default(),
                },
            )],
        },
    );
}

fn changed_at(app: &App, key: ItemKey) -> Option<std::time::Instant> {
    app.rows()
        .iter()
        .find(|r| r.key == key)
        .and_then(|r| r.changed_at)
}

#[test]
fn ui4_changed_value_is_stamped_and_the_same_value_is_not() {
    let mut app = App::new_test();
    app.seed_session(sid(1), EndpointSpec::ua("opc.tcp://127.0.0.1:4840"));
    let key = app.seed_row(sid(1), "ns=2;s=A", "Level", Value::F64(1.0));
    assert!(changed_at(&app, key).is_none());

    push_value(&mut app, key, Value::F64(1.0), QualityKind::Good);
    assert!(changed_at(&app, key).is_none(), "same value: no flash");

    push_value(&mut app, key, Value::F64(2.0), QualityKind::Good);
    assert!(changed_at(&app, key).is_some(), "new value: flash");
}

#[test]
fn ui4_first_value_after_adding_a_row_is_not_highlighted() {
    let mut app = App::new_test();
    app.seed_session(sid(1), EndpointSpec::ua("opc.tcp://127.0.0.1:4840"));
    app.record_dispatches_for_test();
    assert!(app.add_items(sid(1), vec![("ns=2;s=A".into(), "Level".into())]));
    let key = app.rows()[0].key;
    let add = app
        .dispatched_for_test()
        .into_iter()
        .find(|command| {
            matches!(
                command.kind,
                opclook::bff::model::CommandKind::AddItems { .. }
            )
        })
        .and_then(|command| command.request_id)
        .expect("Add request");
    // Early push is held until the real registration acknowledgement.
    push_value(&mut app, key, Value::F64(5.0), QualityKind::Good);
    assert!(app.rows()[0].pending);
    assert!(changed_at(&app, key).is_none(), "pending → value: no flash");
    app.on_event_for_test_with_request(
        sid(1),
        add,
        EventKind::AddItems {
            results: vec![(
                key,
                Ok(opclook::bff::model::ItemInfo {
                    da_access_rights: None,
                    ua_binding: None,
                    data_type: None,
                    type_id: None,
                    writable: false,
                }),
            )],
        },
    );
    assert!(!app.rows()[0].pending);
    assert!(matches!(app.rows()[0].value, Value::F64(5.0)));
    assert!(
        changed_at(&app, key).is_none(),
        "first registered value: no flash"
    );
    // Registered but waiting for the first value (placeholder quality).
    app.rows_mut_for_test()[0].value = Value::Empty;
    app.rows_mut_for_test()[0].quality = opclook::app::RowQuality::Waiting("waiting".into());
    push_value(&mut app, key, Value::F64(6.0), QualityKind::Good);
    assert!(changed_at(&app, key).is_none(), "waiting → value: no flash");

    push_value(&mut app, key, Value::F64(7.0), QualityKind::Good);
    assert!(changed_at(&app, key).is_some(), "later change: flash");

    app.rows_mut_for_test()[0].changed_at = None;
    push_value(&mut app, key, Value::F64(f64::NAN), QualityKind::Good);
    app.rows_mut_for_test()[0].changed_at = None;
    push_value(&mut app, key, Value::F64(f64::NAN), QualityKind::Good);
    assert!(
        changed_at(&app, key).is_none(),
        "NaN again is the same value"
    );
}

#[test]
fn ui4_flash_strength_fades_over_a_second() {
    let mut app = App::new_test();
    app.seed_session(sid(1), EndpointSpec::ua("opc.tcp://127.0.0.1:4840"));
    let key = app.seed_row(sid(1), "ns=2;s=A", "Level", Value::F64(1.0));
    let now = std::time::Instant::now();
    assert_eq!(app.rows()[0].change_flash(now), 0.0, "never changed");
    app.rows_mut_for_test()[0].changed_at = Some(now);
    assert!(app.rows()[0].change_flash(now) > 0.99);
    let later = |ms: u64| now + std::time::Duration::from_millis(ms);
    let (a, b) = (
        app.rows()[0].change_flash(later(250)),
        app.rows()[0].change_flash(later(600)),
    );
    assert!(a > b && b > 0.0 && a < 1.0, "monotonic fade: {a} > {b}");
    assert_eq!(app.rows()[0].change_flash(later(1000)), 0.0);
    assert_eq!(app.rows()[0].change_flash(later(5000)), 0.0);
    let _ = key;
}

#[test]
fn server_quality_codes_do_not_collide_with_row_placeholders() {
    let mut app = App::new_test();
    app.seed_session(sid(1), EndpointSpec::ua("opc.tcp://127.0.0.1:4840"));
    let key = app.seed_row(sid(1), "ns=2;s=A", "Level", Value::I64(0));
    for (index, code) in [0xFFFF_FFFE, 0xFFFF_FFFD].into_iter().enumerate() {
        app.on_event_for_test_at(
            sid(1),
            EventKind::Values {
                values: vec![(
                    key,
                    DataValue {
                        value: Value::I64(index as i64 + 1),
                        quality: Quality::from_ua(code, "vendor status"),
                        timestamp: None,
                        reason: None,
                        times: Default::default(),
                    },
                )],
            },
        );
        let row = &app.rows()[0];
        assert!(matches!(&row.quality, opclook::app::RowQuality::Server(q) if q.code == code));
        assert!(
            row.is_value_change(&Value::I64(99)),
            "a server status must not be treated as a placeholder"
        );
        assert_eq!(row.quality.text(), "vendor status");
    }
}

fn sid(raw: u64) -> opclook::bff::model::SessionId {
    opclook::bff::model::SessionId::new(raw).unwrap()
}

#[test]
fn expanded_large_array_respects_the_field_budget() {
    let mut app = App::new_test();
    app.seed_session(sid(1), EndpointSpec::ua("opc.tcp://127.0.0.1:4840"));
    let key = app.seed_row(
        sid(1),
        "ns=2;s=Large",
        "Large",
        Value::Array(vec![Value::I64(1); 100_000]),
    );
    app.toggle_value(key, vec![]);
    let lines = app.table_lines(&app.visible_row_positions());
    assert_eq!(lines.len(), 1 + opclook::app::MAX_FIELD_LINES);
    assert!(matches!(&lines[1], opclook::app::TableLine::Field { name, .. } if name == "[0]"));
    assert!(
        matches!(&lines[lines.len() - 1], opclook::app::TableLine::Field { name, .. } if name == "[9999]")
    );
}

#[test]
fn expanded_fields_and_display_refresh_after_value_update() {
    let mut app = App::new_test();
    app.seed_session(sid(1), EndpointSpec::ua("opc.tcp://127.0.0.1:4840"));
    let key = app.seed_row(
        sid(1),
        "ns=2;s=Struct",
        "Struct",
        Value::Struct {
            type_name: "OldType".into(),
            fields: vec![("OldName".into(), Value::I64(1))],
        },
    );
    app.toggle_value(key, vec![]);
    let visible = app.visible_row_positions();
    let old = app.table_lines(&visible);
    assert!(matches!(&old[1], opclook::app::TableLine::Field { name, .. } if name == "OldName"));
    assert!(app.rows()[0].value_text().contains("OldName"));
    app.on_event_for_test_at(
        sid(1),
        EventKind::Values {
            values: vec![(
                key,
                DataValue {
                    value: Value::Struct {
                        type_name: "NewType".into(),
                        fields: vec![
                            ("NewName".into(), Value::I64(2)),
                            ("Extra".into(), Value::Bool(true)),
                        ],
                    },
                    quality: quality(QualityKind::Good),
                    timestamp: None,
                    reason: None,
                    times: Default::default(),
                },
            )],
        },
    );
    let new = app.table_lines(&app.visible_row_positions());
    assert_eq!(new.len(), 3);
    assert!(
        matches!(&new[1], opclook::app::TableLine::Field { name, value_text, .. } if name == "NewName" && value_text == "2")
    );
    assert!(app.rows()[0].value_text().contains("NewName"));
}

#[test]
fn write_type_reflects_metadata_updates_after_render() {
    let mut app = App::new_test();
    app.seed_session(sid(1), EndpointSpec::ua("opc.tcp://127.0.0.1:4840"));
    app.seed_row(sid(1), "ns=2;s=Value", "Value", Value::I64(1));
    assert_eq!(app.rows()[0].write_type_text(), "Auto");
    app.rows_mut_for_test()[0].data_type = Some("Int64".into());
    assert_eq!(app.rows()[0].write_type_text(), "Int64");
    app.rows_mut_for_test()[0].data_type = Some("Boolean".into());
    assert_eq!(app.rows()[0].write_type_text(), "Boolean");
}
