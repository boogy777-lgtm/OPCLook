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
    let yes = tr(rt.state.app.lang(), Tr::Yes);
    assert!(rt.find_by_role("button", yes).unwrap().focused);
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
