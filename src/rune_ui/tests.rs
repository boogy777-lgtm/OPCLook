use super::*;
use crate::bff::model::{EndpointSpec, SessionId, Value};
use crate::i18n::Lang;
use rune::{Env, Key, KeyEvent, Runtime};

fn desktop(app: App, size: (f32, f32)) -> Runtime<State> {
    let mut rt = Runtime::new(State::new(app), view, size, Env::new(false, 1.0));
    rt.frame(0.);
    rt.frame(0.);
    rt
}

#[test]
fn disconnected_desktop_blocks_writes_and_opens_localized_connection() {
    for lang in [Lang::Ru, Lang::En, Lang::Zh] {
        let mut app = App::new_test();
        app.settings.set_lang(lang);
        let mut rt = desktop(app, MIN_WINDOW);
        let button = rt
            .find_by_role("button", tr(lang, Tr::ChangeValue))
            .unwrap();
        assert!(button.disabled);
        rt.click("action-Connect");
        assert!(rt.state.app.dialogs.connect.open);
        assert!(rt.state.modal());
        rt.key(KeyEvent::from(Key::Escape));
        rt.frame(0.);
        assert!(!rt.state.modal());
    }
}

#[test]
fn hiding_a_session_never_disconnects_it_or_retargets_a_write() {
    let mut app = App::new_test();
    let first = SessionId::FIRST;
    let second = first.successor().unwrap();
    app.seed_session(first, EndpointSpec::da("", "Fixture.Test"));
    app.seed_session(second, EndpointSpec::ua("opc.tcp://fixture.invalid"));
    let key = app.seed_writable_row(second, "ns=2;s=A", "A", Value::I64(12));
    let mut rt = desktop(app, WINDOW);
    rt.state.app.select_only(0);
    rt.state.sync();
    assert!(rt.state.app.selected_rows.contains(&key));
    rt.click("close-tab");
    assert_eq!(rt.state.app.active_session, Some(first));
    assert!(rt.state.app.selected_rows.is_empty());
    assert!(!rt.state.app.dialogs.write.open);
    rt.click(&format!("session-{}", second.get()));
    assert_eq!(rt.state.app.active_session, Some(second));
    assert_eq!(rt.state.active().unwrap().state, SessionState::Connected);
    assert_eq!(rt.state.app.visible_row_count(), 1);
}

#[test]
fn disconnect_requires_confirmation_and_cancelling_preserves_the_session() {
    let mut app = App::new_test();
    app.seed_session(
        SessionId::FIRST,
        EndpointSpec::ua("opc.tcp://fixture.invalid"),
    );
    let mut rt = desktop(app, WINDOW);
    rt.click("action-Disconnect");
    assert!(rt.state.app.dialogs.confirm.is_some());
    rt.key(KeyEvent::from(Key::Escape));
    rt.frame(0.);
    assert!(rt.state.app.dialogs.confirm.is_none());
    assert_eq!(rt.state.active().unwrap().state, SessionState::Connected);
}
