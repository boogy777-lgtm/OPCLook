//! Run unchanged against both Rune revisions. Seed session diagnostics and
//! inject property replies only after an explicit desktop action.
use super::*;
use crate::app::RowQuality;
use crate::bff::model::{
    BrowseNode, CommandKind, DaProperty, DaSnapshot, EventKind, NodeKind, Quality, ValueOrigin,
    ValueTimes, VarType,
};
use crate::columns::ColumnId;
use rune::Mods;

const SID: SessionId = SessionId::FIRST;
const RELATED: &str = "Pump.PT101.EU";

pub(super) fn station(lang: Lang, theme: Theme) -> App {
    let mut app = App::new_test();
    app.settings.set_lang(lang);
    app.settings.view.options.theme = theme;
    app.settings.view.options.show_script = false;
    app.settings.view.options.show_log = false;
    app.status = tr(lang, Tr::Connected).to_owned();
    app.seed_session(SID, EndpointSpec::da("", "Demo.Pump"));
    app.record_dispatches_for_test();
    let now = chrono::Utc::now();
    for (name, value, quality) in [
        ("PT101", 1.24, 0xAA46),
        ("PT102", 2.67, 0x00C0),
        ("TT101", 41.8, 0x00C0),
        ("FT101", 8.5, 0x00C0),
    ] {
        let id = format!("Pump.{name}");
        app.seed_tree_item(
            SID,
            None,
            0,
            BrowseNode {
                node_id: id.clone(),
                name: name.into(),
                kind: NodeKind::Item,
                has_children: false,
            },
        );
        app.seed_row(SID, &id, name, Value::F64(value));
        let row = app.rows_mut_for_test().last_mut().unwrap();
        row.canonical_vt = Some(VarType::R8);
        row.da_access_rights = Some(1);
        row.data_type = Some("VT_R8".into());
        row.timestamp = Some(now);
        row.times = ValueTimes::da(Some(now), now, ValueOrigin::Subscription);
        row.quality = RowQuality::Server(Quality::from_da(quality));
    }
    app.on_event_for_test_at(
        SID,
        EventKind::DaSnapshot {
            snapshot: DaSnapshot {
                requested_ms: 250,
                revised_ms: 500,
                subscribed: true,
                state: 1,
                vendor: "Demo Instruments".into(),
                version: (3, 2, 42),
                group_count: 2,
                started: Some(now - chrono::Duration::hours(3)),
                captured: now,
            },
        },
    );
    app
}

fn settle(rt: &mut Runtime<State>) {
    rt.frame(1. / 60.);
    rt.settle_all();
    rt.frame(1. / 60.);
}

fn inspect(rt: &mut Runtime<State>) {
    let key = rt.state.app.row_key(0).unwrap();
    rt.click(&key.to_string());
    rt.key(KeyEvent::from(Key::ContextMenu));
    settle(rt);
    rt.click("ctx-inspect");
    settle(rt);
    assert!(rt.find("watch-inspector").unwrap().0 > rt.find("signals").unwrap().0);
}

fn load_properties(rt: &mut Runtime<State>) {
    rt.click("inspect-Properties");
    assert!(rt.state.app.dispatched_for_test().is_empty());
    rt.click("inspect-load");
    settle(rt);
    let commands = rt.state.app.dispatched_for_test();
    let [cmd] = commands.as_slice() else {
        panic!("expected exactly one property request")
    };
    let CommandKind::DaProperties { key, item_id, .. } = &cmd.kind else {
        panic!("expected DaProperties")
    };
    assert_eq!(item_id, "Pump.PT101");
    let properties = [
        (100, "MPa", RELATED),
        (101, "Pump inlet pressure", ""),
        (103, "0", ""),
        (102, "4", ""),
        (105, "4", ""),
        (104, "20", ""),
        (6, "250", ""),
        (307, "3.9", ""),
        (308, "3.6", ""),
        (309, "0.5", ""),
        (310, "0.2", ""),
    ]
    .into_iter()
    .map(|(id, value, related)| DaProperty {
        id,
        description: String::new(),
        value: Ok(value.into()),
        related: Ok(related.into()),
    })
    .collect();
    rt.state.app.on_event_for_test_with_request(
        SID,
        cmd.request_id.unwrap(),
        EventKind::DaProperties {
            key: *key,
            properties,
        },
    );
    rt.invalidate();
    settle(rt);
}

pub(super) fn diagnostic_scene(rt: &mut Runtime<State>, properties: bool) {
    inspect(rt);
    if properties {
        load_properties(rt);
    } else {
        rt.click("inspect-Session");
    }
}

#[test]
fn keyboard_columns_and_inspector_in_each_locale_theme_and_scale() {
    for lang in [Lang::Ru, Lang::En, Lang::Zh] {
        for theme in [Theme::Light, Theme::Dark] {
            for scale in [1., 1.5, 2.] {
                let mut app = station(lang, theme);
                app.settings.persist_column_order(&[ColumnId::Value]);
                let mut rt = Runtime::new(
                    State::new(app),
                    view,
                    WINDOW,
                    Env::new(theme == Theme::Dark, scale),
                );
                settle(&mut rt);
                // Open the header from a focused row in a non-default order.
                let first = rt.state.app.row_key(0).unwrap();
                rt.click(&first.to_string());
                rt.key(KeyEvent {
                    key: Key::Function(10),
                    mods: Mods {
                        shift: true,
                        ..Mods::NONE
                    },
                });
                settle(&mut rt);
                assert_eq!(rt.presented_focus_key(), Some("watch-column-Value"));
                rt.key(KeyEvent::from(Key::Text(" ".into())));
                rt.frame(0.);
                rt.key_up(KeyEvent::from(Key::Text(" ".into())));
                settle(&mut rt);
                assert_eq!(rt.state.app.settings.view.columns.hidden, [ColumnId::Value]);
                rt.key(KeyEvent::from(Key::Escape));
                settle(&mut rt);
                assert_eq!(rt.presented_focus_key(), Some("signals"));
                assert_eq!(rt.state.app.selected_rows, [first].into());
                rt.frame(0.7);
                inspect(&mut rt);
                let value = rt.elements();
                for text in [tr(lang, Tr::InspectVt), "0xAA46", "0xAA"] {
                    assert!(
                        value.iter().any(|e| e.text.as_deref() == Some(text)),
                        "{lang:?} {theme:?} {scale}: {text}"
                    );
                }
                rt.click("inspect-Session");
                settle(&mut rt);
                let session = rt.elements();
                for text in [
                    tr(lang, Tr::InspectRequest),
                    "250",
                    tr(lang, Tr::InspectRevised),
                    "500",
                    "Demo Instruments",
                ] {
                    assert!(
                        session.iter().any(|e| e.text.as_deref() == Some(text)),
                        "{lang:?} {theme:?} {scale}: {text}"
                    );
                }
                rt.click("inspect-close");
                assert!(rt.state.inspector.is_none());
                assert!(rt.state.app.dispatched_for_test().is_empty());
            }
        }
    }
}

#[test]
fn linked_property_copy_and_add_use_the_server_item_id() {
    let mut rt = desktop(station(Lang::En, Theme::Light), WINDOW);
    diagnostic_scene(&mut rt, true);
    rt.click("copy-related-100");
    assert_eq!(rt.take_copy_request().unwrap().content().text(), RELATED);
    rt.click("watch-related-100");
    assert_eq!(rt.state.app.rows().last().unwrap().item_id, RELATED);
    let commands = rt.state.app.dispatched_for_test();
    assert_eq!(commands.len(), 2);
    let CommandKind::AddItems { items } = &commands.last().unwrap().kind else {
        panic!("expected AddItems");
    };
    assert_eq!(items.len(), 1);
    assert_eq!(items.first().unwrap().item_id, RELATED);
}

#[test]
fn header_drag_across_a_hidden_column_keeps_large_watch_virtualized() {
    let mut app = App::new_test();
    app.seed_session(SID, EndpointSpec::da("", "Scale.Test"));
    app.record_dispatches_for_test();
    app.settings.view.columns.set_visible(ColumnId::Type, false);
    for n in 0..10_000 {
        let id = format!("T{n:05}");
        app.seed_row(SID, &id, &id, Value::I64(n));
    }
    let first = app.row_key(0).unwrap();
    let last = app.row_key(9999).unwrap();
    let mut rt = desktop(app, WINDOW);
    settle(&mut rt);
    let (x, y) = rt.find("Value").unwrap();
    // Cross the middle of WriteType without hitting the adjacent divider.
    let to = rt.find("WriteType").unwrap().0 - 20.;
    rt.pointer_move(x, y);
    rt.frame(0.);
    rt.pointer_down(x, y);
    rt.frame(0.);
    rt.pointer_move(to, y);
    rt.frame(1. / 60.);
    rt.pointer_up(to, y);
    settle(&mut rt);
    let saved = crate::settings::Settings::load().settings;
    assert_eq!(
        &saved.resolved_order()[..5],
        [
            ColumnId::Status,
            ColumnId::FullName,
            ColumnId::Value,
            ColumnId::WriteType,
            ColumnId::Type
        ]
    );
    assert!(!saved.view.columns.is_visible(ColumnId::Type));
    assert!(rt.find("Value").unwrap().0 < rt.find("WriteType").unwrap().0);
    rt.click(&first.to_string());
    for (key, target) in [(Key::End, last), (Key::Home, first)] {
        rt.key(KeyEvent::from(key));
        settle(&mut rt);
        assert_eq!(rt.state.app.selected_rows, [target].into());
        assert!(rt.find(&target.to_string()).is_some());
        let mounted = rt.elements().iter().filter(|e| e.role == "row").count();
        assert!((1..1000).contains(&mounted), "{mounted} mounted");
    }
    assert!(rt.state.app.dispatched_for_test().is_empty());
}

pub(super) fn set_active(app: &mut App, index: usize, active: bool) {
    let key = app.row_key(index).unwrap();
    app.select_only(index);
    app.set_selected_da_active(active);
    let command = app.dispatched_for_test().pop().unwrap();
    assert!(matches!(command.kind, CommandKind::DaActive { active: a, .. } if a == active));
    app.on_event_for_test_with_request(
        SID,
        command.request_id.unwrap(),
        EventKind::DaActive {
            active,
            results: vec![(key, Ok(()))],
        },
    );
}

pub(super) fn minimal_watch(lang: Lang, theme: Theme) -> App {
    let mut app = station(lang, theme);
    app.settings.view.options.show_colors = false;
    for id in ColumnId::ALL {
        app.settings
            .view
            .columns
            .set_visible(id, matches!(id, ColumnId::Value | ColumnId::Quality));
    }
    app
}

#[test]
fn u35_da_freshness_survives_hidden_columns_until_a_new_sample() {
    use crate::bff::model::DataValue;
    let mut app = minimal_watch(Lang::Ru, Theme::Light);
    let key = app.row_key(1).unwrap();
    let quality = app.rows()[1].quality.text().to_owned();
    set_active(&mut app, 1, false);
    let mut rt = desktop(app, (1280., 720.));
    let visible = |rt: &Runtime<State>, label: &str| {
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some(label))
    };
    assert!(visible(&rt, tr(Lang::Ru, Tr::DaPaused)));
    assert!(visible(&rt, &quality));
    set_active(&mut rt.state.app, 1, true);
    rt.invalidate();
    settle(&mut rt);
    assert!(!visible(&rt, tr(Lang::Ru, Tr::DaPaused)));
    assert!(visible(&rt, tr(Lang::Ru, Tr::DaWaitingSample)));
    assert!(visible(&rt, "2.67"));
    rt.state.app.on_synced_event_for_test_at(
        SID,
        EventKind::Values {
            values: vec![(
                key,
                DataValue {
                    value: Value::F64(7.25),
                    quality: Quality::from_da(0xc0),
                    timestamp: None,
                    times: ValueTimes::da(None, chrono::Utc::now(), ValueOrigin::Subscription),
                    reason: None,
                },
            )],
        },
    );
    rt.invalidate();
    settle(&mut rt);
    assert!(visible(&rt, "7.25"));
    assert!(!visible(&rt, tr(Lang::Ru, Tr::DaWaitingSample)));
}

#[test]
fn u35_quality_and_field_hints_have_body_text_contrast() {
    use rune_kit_core::TableStyle;
    let check = |ink: rune::Color, surface: rune::Color| {
        let (a, b) = (ink.luminance(), surface.luminance());
        let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
        assert!(ratio >= 4.5, "{ink:?} on {surface:?}: {ratio}");
    };
    for dark in [false, true] {
        let k = desktop_kit(dark);
        let selected = TableStyle::from_kit(&k).selected;
        for bg in [k.c.bg_base, rune_kit_core::over(selected, k.c.bg_base)] {
            for color in [
                k.c.success.fg,
                k.c.warning.fg,
                k.c.danger.fg,
                k.c.text_muted,
            ] {
                check(color, bg);
            }
        }
        check(k.field_placeholder_color(), k.c.bg_base);
    }
}
