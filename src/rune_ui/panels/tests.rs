use super::*;
use opclook_contract::actions::BROWSE;
use rune::{Env, KeyEvent, Runtime};

fn workspace(app: App) -> Runtime<State> {
    let mut rt = Runtime::new(
        State::new(app),
        super::super::view,
        super::super::WINDOW,
        Env::new(true, 1.0),
    );
    rt.frame(0.0);
    rt
}

#[test]
fn editor_keeps_multiline_input_across_tab_changes() {
    let mut app = App::new_test();
    app.script_text.clear();
    app.settings.view.options.show_script = true;
    app.settings.view.options.show_log = true;
    let mut rt = workspace(app);
    rt.click("tab-Script");
    rt.click("script");
    for key in [Key::Text("one".into()), Key::Enter, Key::Text("two".into())] {
        rt.key(KeyEvent::from(key));
        rt.frame(0.0);
    }
    assert_eq!(rt.state.app.script_text, "one\ntwo");
    rt.click("tab-Journal");
    assert!(!editing(&rt.state));
    rt.click("tab-Script");
    assert_eq!(rt.state.panels.script.text, "one\ntwo");
}

#[test]
fn palette_browse_is_disabled_without_a_session() {
    let mut app = App::new_test();
    app.open_command_palette();
    let mut rt = workspace(app);
    rt.click(BROWSE.semantic_id);
    assert_eq!(rt.state.app.dialogs.palette.selected, Some(BROWSE.id));
    let run = tr(rt.state.app.lang(), Tr::PaletteExecute);
    assert!(rt.find_by_role("button", run).unwrap().disabled);
    rt.click("browse-node");
    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(0.0);
    assert!(rt.state.app.dialogs.palette.open);
    rt.key(KeyEvent::from(Key::Escape));
    rt.frame(0.0);
    assert!(!rt.state.app.dialogs.palette.open);
}

#[test]
fn column_arrow_changes_order_without_closing_the_dialog() {
    let mut app = App::new_test();
    app.dialogs.columns.open = true;
    let mut expected = app.settings.resolved_order();
    let down = format!("column-{:?}/↓", expected[0]);
    expected.swap(0, 1);
    let mut rt = workspace(app);
    rt.click(&down);
    assert_eq!(rt.state.app.settings.resolved_order(), expected);
    assert!(rt.state.app.dialogs.columns.open);
}

#[test]
fn csv_dialog_validation_is_opt_in_and_escape_discards_pending_preview() {
    use crate::bff::model::{EndpointSpec, SessionId};
    let mut app = App::new_test();
    app.seed_session(SessionId::FIRST, EndpointSpec::da("", "A.OPC"));
    app.record_dispatches_for_test();
    csv::start_csv_import(&mut app, "A.OPC;tag;name\n".into());
    let mut rt = workspace(app);
    rt.settle_all();
    rt.frame(0.0);
    assert!(rt.state.app.dispatched_for_test().is_empty());
    rt.click("csv-check");
    rt.frame(0.0);
    assert_eq!(
        rt.state.app.csv_import.as_ref().unwrap().state,
        CsvImportState::Validating
    );
    assert_eq!(
        rt.state
            .app
            .pending_request_ids_for_test(SessionId::FIRST)
            .len(),
        1
    );
    rt.key(KeyEvent::from(Key::Escape));
    rt.frame(0.0);
    assert!(rt.state.app.csv_import.is_none());
    assert!(
        rt.state
            .app
            .pending_request_ids_for_test(SessionId::FIRST)
            .is_empty()
    );
    assert!(rt.state.app.rows().is_empty());
}

#[test]
fn large_csv_validation_scrolls_without_dispatching_more_batches() {
    use crate::bff::model::{EndpointSpec, SessionId};
    let mut app = App::new_test();
    app.seed_session(SessionId::FIRST, EndpointSpec::da("", "A.OPC"));
    app.record_dispatches_for_test();
    csv::start_csv_import(&mut app, "A.OPC;tag;name\n".repeat(10_000));
    app.start_csv_validation();
    let mut rt = workspace(app);
    rt.settle_all();
    rt.frame(0.);
    let (x, y) = rt.find("csv-viewport").unwrap();
    let before = rt.scroll_offset_f64("csv-viewport").unwrap().1;
    rt.wheel(x, y, -240.);
    for _ in 0..15 {
        rt.frame(1. / 60.);
    }
    assert!(rt.scroll_offset_f64("csv-viewport").unwrap().1 > before);
    assert_eq!(rt.state.app.dispatched_for_test().len(), 1);
    assert!(rt.state.app.rows().is_empty());
}

#[test]
fn import_escape_cancels_then_dismisses_without_resuming() {
    let mut app = App::new_test();
    let rows = "missing;tag;name\n".repeat(crate::constants::READ_MAX_ITEMS_PER_CALL + 1);
    csv::start_csv_import(&mut app, format!("server;item_id;name\n{rows}"));
    let mut rt = workspace(app);
    rt.key(KeyEvent::from(Key::Escape));
    rt.frame(0.0);
    let job = rt.state.app.csv_import.as_ref().unwrap();
    assert_eq!(job.state, CsvImportState::Cancelled);
    assert!(job.remaining.is_empty());
    assert!(!csv::advance_import(&mut rt.state.app));
    rt.key(KeyEvent::from(Key::Escape));
    rt.frame(0.0);
    assert!(rt.state.app.csv_import.is_none());
}

#[test]
fn dragging_a_column_handle_reorders_the_underlying_settings() {
    let mut app = App::new_test();
    app.dialogs.columns.open = true;
    let expected = app.settings.resolved_order();
    let mut rt = workspace(app);
    rt.settle_all();
    rt.frame(0.0);
    let (x, start) = rt.find(&format!("grip-{:?}", expected[0])).unwrap();
    let (_, end) = rt.find(&format!("grip-{:?}", expected[2])).unwrap();
    rt.pointer_move(x, start);
    rt.pointer_down(x, start);
    rt.frame(0.0);
    rt.pointer_move(x, (start + end) / 2.0);
    rt.frame(0.0);
    rt.pointer_move(x, end);
    rt.frame(0.0);
    rt.pointer_up(x, end);
    rt.frame(0.0);
    assert_eq!(rt.state.app.settings.resolved_order()[0], expected[1]);
}
