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
    let (x, y) = rt.find("csv-results/viewport").unwrap();
    let before = rt.scroll_offset_f64("csv-results/viewport").unwrap().1;
    rt.wheel(x, y, -240.);
    for _ in 0..15 {
        rt.frame(1. / 60.);
    }
    assert!(rt.scroll_offset_f64("csv-results/viewport").unwrap().1 > before);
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

#[test]
fn u35_four_full_journal_rows_and_scrollable_message() {
    for size in [(1440., 900.), (1280., 720.)] {
        let mut app = App::new_test();
        app.settings.view.options.show_log = true;
        app.journal.clear();
        for n in 0..4 {
            app.journal.info(format!("short line {n}"));
        }
        let mut rt = Runtime::new(
            State::new(app),
            super::super::view,
            size,
            Env::new(false, 1.0),
        );
        for _ in 0..8 {
            rt.frame(1. / 60.);
        }
        let elements = rt.elements();
        let [_, top, _, height] = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("journal"))
            .unwrap()
            .rect;
        for n in 0..4 {
            let line = format!("short line {n}");
            let [_, y, _, h] = elements
                .iter()
                .find(|e| e.text.as_deref() == Some(&line))
                .unwrap()
                .rect;
            assert!(
                y >= top && y + h <= top + height,
                "{line} at {y}+{h}, viewport {top}+{height}"
            );
        }
        let full = format!("{}\nEND", "Long message ".repeat(110));
        rt.state.app.journal.warn(full.clone());
        rt.invalidate();
        rt.settle_all();
        rt.frame(0.);
        rt.click("journal-entry-4");
        rt.frame(0.);
        assert_eq!(rt.state.app.dialogs.message.as_ref().unwrap().text, full);
        rt.key(KeyEvent::from(Key::Escape));
        rt.frame(0.);
        assert!(!rt.state.modal());
    }
}

#[test]
fn u35_csv_headers_and_keyboard_details_do_not_import() {
    use crate::bff::model::{BackendMsg, EndpointSpec, EventKind, SessionId};
    use crate::i18n::Lang;
    let item = format!("Plant.{}.Speed", "section".repeat(420));
    let reason = format!("OPC_E_UNKNOWNITEMID {} END", "reason ".repeat(48));
    for (lang, headers) in [
        (Lang::Ru, ["Строка", "Сервер", "ItemID", "Результат"]),
        (Lang::En, ["Line", "Server", "ItemID", "Result"]),
        (Lang::Zh, ["行号", "服务器", "ItemID", "结果"]),
    ] {
        let mut app = App::new_test();
        app.settings.set_lang(lang);
        let sid = SessionId::FIRST;
        app.seed_session(sid, EndpointSpec::da("", "A.OPC"));
        app.record_dispatches_for_test();
        csv::start_csv_import(
            &mut app,
            format!("server;item_id;name\nA.OPC;{item};ST\nA.OPC;run;RUN\n"),
        );
        app.start_csv_validation();
        let request = app.pending_request_ids_for_test(sid)[0];
        app.on_event_for_test_with_request(
            sid,
            request,
            EventKind::DaValidated {
                results: vec![(3, Ok((3, 1))), (2, Err(BackendMsg::raw(&reason)))],
            },
        );
        app.advance_csv_validation();
        let mut rt = workspace(app);
        rt.settle_all();
        rt.frame(0.);
        for label in headers {
            assert!(
                rt.elements()
                    .iter()
                    .any(|e| e.text.as_deref() == Some(label)),
                "{label}"
            );
        }
        for _ in 0..12 {
            if rt.presented_focus_key() == Some("csv-results") {
                break;
            }
            rt.key(KeyEvent::from(Key::Tab));
            rt.frame(0.);
        }
        assert_eq!(rt.presented_focus_key(), Some("csv-results"));
        for key in [Key::Home, Key::Enter] {
            rt.key(KeyEvent::from(key));
            rt.frame(0.);
        }
        let detail = rt.state.app.dialogs.message.as_ref().unwrap();
        assert!(detail.text.contains(&item));
        assert!(detail.details.contains(&reason));
        rt.frame(0.35);
        rt.settle_all();
        rt.frame(0.);
        rt.key(KeyEvent::from(Key::End));
        rt.settle_all();
        rt.frame(0.);
        assert!(rt.scroll_offset_f64("body").unwrap().1 > 0.);
        rt.key(KeyEvent::from(Key::Home));
        rt.frame(0.);
        assert_eq!(rt.scroll_offset_f64("body").unwrap().1, 0.);
        rt.key(KeyEvent::from(Key::Escape));
        rt.frame(0.);
        assert!(rt.state.app.csv_import.is_some());
        assert!(rt.state.app.rows().is_empty());
        assert!(rt.find("csv-import").is_some());
        assert_eq!(rt.state.app.dispatched_for_test().len(), 1);
    }
}
