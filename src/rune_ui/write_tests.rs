use super::*;
use crate::bff::model::{CommandKind, ItemKey};
use rune::{Mods, PhysicalInput, PhysicalKeyCode};

fn press(rt: &mut Runtime<State>, key: Key) {
    rt.key(KeyEvent::from(key));
    rt.frame(0.);
}

fn ctrl_enter(rt: &mut Runtime<State>) {
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods {
            ctrl: true,
            ..Mods::NONE
        },
    });
    rt.frame(0.);
}

fn repeat_enter(rt: &mut Runtime<State>) {
    rt.physical_key_input(
        PhysicalInput::Key {
            key: PhysicalKeyCode::Enter,
            mods: Mods::NONE,
            pressed: true,
            repeat: true,
            text: None,
            consumed_mods: Default::default(),
        },
        KeyEvent::from(Key::Enter),
        None,
    );
    rt.frame(0.);
}

fn editor(confirm: bool, writable: bool) -> (Runtime<State>, ItemKey) {
    let mut app = App::new_test();
    app.record_dispatches_for_test();
    app.settings.view.options.confirm_write = confirm;
    let session = SessionId::FIRST;
    app.seed_session(session, EndpointSpec::ua("opc.tcp://fixture.invalid"));
    let first = app.seed_writable_row(session, "ns=2;s=A/Run", "Run", Value::I64(1));
    let target = app.seed_row(session, "ns=2;s=B/Run", "Run", Value::I64(1234));
    let row = &mut app.rows_mut_for_test()[1];
    row.writable = writable;
    row.data_type = Some("Int32".into());
    let mut rt = desktop(app, WINDOW);
    rt.click(&first.to_string());
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.app.dialogs.write.keys, vec![target]);
    assert_eq!(rt.state.app.dialogs.write.text, "1234");
    assert!(rt.state.app.dialogs.confirm.is_none());
    (rt, target)
}

#[test]
fn watch_enter_replaces_value_and_needs_a_separate_enter_to_accept() {
    let (mut rt, target) = editor(true, true);
    repeat_enter(&mut rt);
    assert!(rt.state.app.dialogs.confirm.is_none());
    for digit in ["7", "3"] {
        press(&mut rt, Key::Text(digit.into()));
    }
    assert_eq!(rt.state.app.dialogs.write.text, "73");
    press(&mut rt, Key::Enter);
    let confirm = rt.state.app.dialogs.confirm.as_ref().unwrap();
    assert!(confirm.text.contains("ns=2;s=B/Run"));
    assert!(!confirm.text.contains("ns=2;s=A/Run"));
    let write = tr(rt.state.app.lang(), Tr::Write);
    assert!(rt.find_by_role("button", write).unwrap().focused);
    assert!(
        rt.find_by_role("button", tr(rt.state.app.lang(), Tr::Cancel))
            .is_ok()
    );
    rt.focus_by_role("button", tr(rt.state.app.lang(), Tr::Cancel));
    press(&mut rt, Key::Tab);
    assert!(rt.find_by_role("button", write).unwrap().focused);
    ctrl_enter(&mut rt);
    assert!(rt.state.app.dialogs.confirm.is_some());
    repeat_enter(&mut rt);
    assert!(rt.state.app.dialogs.confirm.is_some());
    assert!(rt.state.app.dispatched_for_test().is_empty());
    press(&mut rt, Key::Enter);
    assert!(!rt.state.modal());
    repeat_enter(&mut rt);
    assert!(!rt.state.modal());
    let commands = rt.state.app.dispatched_for_test();
    assert_eq!(commands.len(), 1);
    assert!(matches!(
        &commands[0].kind,
        CommandKind::Write { request } if request.key == target && matches!(request.value, Value::I64(73))
    ));
    press(&mut rt, Key::Up);
    assert_eq!(rt.state.app.table_focus, Some(0));
}

#[test]
fn escape_on_confirmation_returns_to_the_selected_draft_without_a_write() {
    let (mut rt, _) = editor(true, true);
    press(&mut rt, Key::Text("27".into()));
    press(&mut rt, Key::Enter);
    assert!(rt.state.app.dialogs.confirm.is_some());
    press(&mut rt, Key::Escape);
    assert!(rt.state.app.dialogs.confirm.is_none());
    assert_eq!(rt.state.app.dialogs.write.text, "27");
    press(&mut rt, Key::Text("8".into()));
    assert_eq!(rt.state.app.dialogs.write.text, "8");
    assert!(rt.state.app.dispatched_for_test().is_empty());
}

#[test]
fn enter_cannot_bypass_read_only_or_type_validation() {
    let (mut rt, _) = editor(false, false);
    let write = tr(rt.state.app.lang(), Tr::Write);
    assert!(rt.find_by_role("button", write).unwrap().disabled);
    press(&mut rt, Key::Enter);
    assert!(rt.state.app.dialogs.write.open);
    assert!(rt.state.app.dispatched_for_test().is_empty());

    let (mut rt, _) = editor(true, true);
    press(&mut rt, Key::Text("xyz".into()));
    press(&mut rt, Key::Enter);
    assert!(rt.state.app.dialogs.write.error.is_some());
    assert!(rt.state.app.dialogs.confirm.is_none());
    assert!(rt.state.app.dispatched_for_test().is_empty());
}

#[test]
fn disabling_confirmation_still_requires_a_plain_submit() {
    let (mut rt, _) = editor(false, true);
    press(&mut rt, Key::Text("44".into()));
    ctrl_enter(&mut rt);
    assert!(rt.state.app.dialogs.write.open);
    assert!(rt.state.app.dispatched_for_test().is_empty());
    press(&mut rt, Key::Enter);
    assert!(!rt.state.modal());
    assert_eq!(rt.state.app.dispatched_for_test().len(), 1);
}

#[test]
fn enter_still_declines_disconnect() {
    let mut app = App::new_test();
    app.seed_session(
        SessionId::FIRST,
        EndpointSpec::ua("opc.tcp://fixture.invalid"),
    );
    let mut rt = desktop(app, WINDOW);
    rt.click("action-Disconnect");
    assert!(rt.state.app.dialogs.confirm.is_some());
    press(&mut rt, Key::Enter);
    assert!(!rt.state.modal());
    assert_eq!(rt.state.active().unwrap().state, SessionState::Connected);
}

#[test]
fn u35_f2_mixed_values_require_input_in_both_selection_orders() {
    for (first, confirm) in [(0, true), (1, true), (0, false), (1, false)] {
        let mut app = App::new_test();
        app.settings.set_lang(Lang::En);
        app.record_dispatches_for_test();
        app.settings.view.options.confirm_write = confirm;
        let sid = SessionId::FIRST;
        let url = "opc.tcp://fixture.invalid:4840/Pumps";
        app.seed_session(sid, EndpointSpec::ua(url));
        let a = app.seed_writable_row(sid, "ns=2;s=A", "Run", Value::I64(10));
        let b = app.seed_writable_row(sid, "ns=2;s=B", "Run", Value::I64(90));
        let mut rt = desktop(app, (1280., 720.));
        rt.on_key = Some(actions::on_key);
        rt.click(&[a, b][first].to_string());
        rt.key(KeyEvent {
            key: if first == 0 { Key::Down } else { Key::Up },
            mods: Mods {
                shift: true,
                ..Mods::NONE
            },
        });
        rt.frame(0.);
        assert_eq!(rt.state.app.selected_rows, [a, b].into());
        press(&mut rt, Key::Function(2));
        let check_preview =
            |rt: &Runtime<State>| {
                let elements = rt.elements();
                for label in [url, "Run (ns=2;s=A)", "Run (ns=2;s=B)", "10", "90"] {
                    assert!(
                        elements
                            .iter()
                            .any(|e| e.text.as_deref().is_some_and(|s| s.contains(label))),
                        "{label}"
                    );
                }
                assert!(elements.iter().any(|e| e.text.as_deref()
                    == Some(fmt(Lang::En, Tr::WriteTargetCount, &[&2]).as_str())));
            };
        assert_eq!(rt.state.app.dialogs.write.keys, vec![a, b]);
        assert!(rt.state.app.dialogs.write.text.is_empty());
        check_preview(&rt);
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some("Different values"))
        );
        let write = tr(Lang::En, Tr::Write);
        assert!(rt.find_by_role("button", write).unwrap().disabled);
        press(&mut rt, Key::Enter);
        rt.click_by_role("button", write);
        rt.frame(0.);
        assert!(rt.state.app.dialogs.confirm.is_none());
        assert!(rt.state.app.dispatched_for_test().is_empty());
        rt.click("write-value");
        press(&mut rt, Key::Text("25".into()));
        assert!(!rt.find_by_role("button", write).unwrap().disabled);
        if first == 0 {
            rt.click_by_role("button", write);
            rt.frame(0.);
        } else {
            press(&mut rt, Key::Enter);
        }
        if confirm {
            assert!(rt.state.app.dialogs.confirm.is_some());
            check_preview(&rt);
            assert_eq!(
                rt.elements()
                    .iter()
                    .filter(|e| e.path.contains("confirm-dialog") && e.text.as_deref() == Some("25"))
                    .count(),
                2
            );
            repeat_enter(&mut rt);
            press(&mut rt, Key::Escape);
            assert!(
                rt.elements()
                    .iter()
                    .any(|e| e.focused && e.path.ends_with("/write-value/value/input"))
            );
            press(&mut rt, Key::Escape);
            assert!(rt.state.app.dispatched_for_test().is_empty());
        } else {
            let commands = rt.state.app.dispatched_for_test();
            assert_eq!(commands.len(), 2);
            assert!(commands.iter().all(|c| matches!(&c.kind, CommandKind::Write { request } if request.value == Value::I64(25))));
        }
        assert!(!rt.state.modal());
    }
}

#[test]
fn u35_subnet_confirmation_names_the_operation() {
    let mut app = App::new_test();
    app.settings.set_lang(Lang::En);
    app.record_dispatches_for_test();
    app.open_connect_dialog();
    app.dialogs.connect.pane = crate::app::ConnectPane::Ua;
    app.dialogs.connect.ua_search = crate::app::UaSearch::ConfirmSubnet { count: 8190 };
    let mut rt = desktop(app, (1280., 720.));
    assert!(rt.find_by_role("button", "Start search").is_ok());
    assert!(rt.find_by_role("button", tr(Lang::En, Tr::Yes)).is_err());
    rt.focus_by_role("button", "Start search");
    repeat_enter(&mut rt);
    assert_eq!(
        rt.state.app.dialogs.connect.ua_search.confirmation_count(),
        Some(8190)
    );
    assert!(rt.state.app.dispatched_for_test().is_empty());
}

#[test]
fn u35_review_pages_follow_request_keys_after_reordering_and_reject_a_changed_session() {
    let mut app = App::new_test();
    app.record_dispatches_for_test();
    app.settings.view.options.confirm_write = true;
    let sid = SessionId::FIRST;
    let other = sid.successor().unwrap();
    app.seed_session(other, EndpointSpec::da("remote-two", "Example.DA"));
    app.seed_session(sid, EndpointSpec::da("remote-one", "Example.DA"));
    let keys: Vec<_> = (1..=5)
        .map(|i| app.seed_writable_row(sid, &format!("Pump{i}.SP"), "SP", Value::I64(10)))
        .collect();
    for row in app.rows_mut_for_test() {
        row.da_access_rights = Some(3);
    }
    app.open_write_dialog(keys);
    assert!(app.dialogs.write.text.is_empty());
    app.rows_mut_for_test()[1].value = Value::I64(90);
    app.apply_write();
    assert!(app.dialogs.confirm.is_none());
    assert!(app.dispatched_for_test().is_empty());
    app.dialogs.write.text = "15".into();
    let lang = app.lang();
    let mut rt = desktop(app, (1280., 720.));
    for confirm in [false, true] {
        assert_eq!(rt.state.app.dialogs.confirm.is_some(), confirm);
        rt.focus_by_role("button", tr(lang, Tr::LiveNext));
        press(&mut rt, Key::Enter);
        let elements = rt.elements();
        for label in ["Example.DA @ remote-one", "SP (Pump5.SP)", "15"] {
            assert!(
                elements
                    .iter()
                    .any(|e| e.text.as_deref().is_some_and(|s| s.contains(label))),
                "{label}"
            );
        }
        assert!(
            !elements
                .iter()
                .any(|e| e.text.as_deref() == Some("SP (Pump1.SP)"))
        );
        if !confirm {
            rt.click_by_role("button", tr(lang, Tr::Write));
            rt.state.app.select_only(0);
            rt.state.app.rows_mut_for_test().reverse();
            rt.state.app.dialogs.write.text = "25".into();
            rt.invalidate();
            rt.frame(0.);
        }
    }
    rt.state.app.rows_mut_for_test()[0].session = other;
    rt.click_by_role("button", tr(lang, Tr::Write));
    assert!(rt.state.app.dialogs.write.error.is_some());
    assert!(rt.state.app.dispatched_for_test().is_empty());
}
