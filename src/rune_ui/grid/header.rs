//! The menu is mounted at the window root, outside the table's clipped viewport.
//! Only the anchor is transient. Both column editors mutate the saved ColumnSet.
use rune::{Cx, El, Key, KeyEvent, Mods, PointerPress, Tx};
use rune_kit_core::{Kit, Menu, MenuCheckPlacement, MenuItem, TableStyle};

use super::State;
use crate::columns::ColumnId;
use crate::i18n::{Tr, tr};
use crate::rune_ui::Action;

#[derive(Clone, Copy)]
pub(super) enum Anchor {
    Pointer(PointerPress),
    Keyboard,
}

fn column_key(id: ColumnId) -> String {
    format!("watch-column-{id:?}")
}

pub(super) fn key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if event.key == Key::Function(10)
        && event.mods
            == (Mods {
                shift: true,
                ..Mods::default()
            })
    {
        if !s.modal() && !tx.key_repeat() {
            s.grid.header = Some(Anchor::Keyboard);
            // Rune ignores Space on a menu row without a visible highlight.
            // Ask for keyboard focus once the anchored menu has mounted.
            let settings = &s.app.settings;
            if let Some(first) = settings
                .resolved_order()
                .into_iter()
                .find(|&id| settings.view.columns.can_toggle(id))
            {
                tx.focus_when_shown(column_key(first), true);
            }
        }
        return true;
    }
    super::super::ignore_modified_enter(s, event, tx)
}

pub(in crate::rune_ui) fn toggle(s: &mut State, id: ColumnId) {
    let columns = &mut s.app.settings.view.columns;
    if columns.can_toggle(id) {
        columns.set_visible(id, !columns.is_visible(id));
        s.app.persist_settings();
    }
}

pub(in crate::rune_ui) fn reset(s: &mut State) {
    s.app.settings.view.columns.reset();
    s.app.settings.view.column_order = None;
    s.app.persist_settings();
}

pub(in crate::rune_ui) fn overlay(s: &State, cx: &Cx<State>, kit: &Kit, root: El) -> El {
    let Some(anchor) = s
        .grid
        .header
        .filter(|_| !s.modal() && s.grid.session == s.app.active_session)
    else {
        return root;
    };
    let (x, y) = match anchor {
        Anchor::Pointer(point) => (point.x, point.y),
        Anchor::Keyboard => {
            let [x, y, ..] = cx.layout("signals").unwrap_or_default();
            (x, y + TableStyle::from_kit(kit).header_height)
        }
    };
    let lang = s.app.lang();
    let columns = &s.app.settings.view.columns;
    let mut menu = Menu::new("watch-columns")
        .label(tr(lang, Tr::ColumnsSetup))
        .at(x, y)
        .open(true)
        .focus_return("signals")
        .check_placement(MenuCheckPlacement::Leading)
        .on_close(|s: &mut State| s.grid.header = None);
    for id in s.app.settings.resolved_order() {
        menu = menu.item(
            MenuItem::new(tr(lang, id.title_tr()))
                .key(column_key(id))
                .help(tr(lang, id.hint_tr()))
                .checked(columns.is_visible(id))
                .aria_disabled(!columns.can_toggle(id))
                .on_select(move |s: &mut State| toggle(s, id)),
        );
    }
    let mut layer = Vec::new();
    menu.separator()
        .item(
            MenuItem::new(tr(lang, Tr::ColumnsPinName))
                .key("watch-pin-name")
                .checked(columns.name_pinned)
                .aria_disabled(!columns.is_visible(ColumnId::FullName))
                .on_select(|s: &mut State| {
                    let columns = &mut s.app.settings.view.columns;
                    if columns.is_visible(ColumnId::FullName) {
                        columns.name_pinned = !columns.name_pinned;
                        s.app.persist_settings();
                    }
                }),
        )
        .item(
            MenuItem::new(tr(lang, Tr::ColumnsShowAll))
                .key("watch-show-all")
                .on_select(|s: &mut State| {
                    s.app.settings.view.columns.hidden.clear();
                    s.app.persist_settings();
                    s.grid.header = None;
                }),
        )
        .item(
            MenuItem::new(tr(lang, Tr::ColumnsConfigureOrder))
                .key("watch-configure")
                .on_select(|s: &mut State| {
                    s.grid.header = None;
                    Action::Columns.run(s);
                }),
        )
        .item(
            MenuItem::new(tr(lang, Tr::Reset))
                .key("watch-reset")
                .on_select(|s: &mut State| {
                    reset(s);
                    s.grid.header = None;
                }),
        )
        .build_overlay(kit, &mut layer);
    root.children(layer)
}

#[cfg(all(test, feature = "test-support"))]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::bff::model::{EndpointSpec, SessionId, Value};
    use crate::rune_ui::{WINDOW, view};
    use rune::{Env, Runtime};

    fn fixture() -> Runtime<State> {
        let mut app = App::new_test();
        app.seed_session(SessionId::FIRST, EndpointSpec::da("", "Columns.Test"));
        let key = app.seed_row(
            SessionId::FIRST,
            "Array",
            "Array",
            Value::Array(vec![Value::I64(123)]),
        );
        app.record_dispatches_for_test();
        let mut rt = Runtime::new(State::new(app), view, WINDOW, Env::new(false, 1.0));
        rt.frame(0.);
        rt.frame(0.);
        rt.click(&key.to_string());
        rt
    }

    fn header(rt: &mut Runtime<State>) {
        let (x, y) = rt.find("FullName").unwrap();
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        rt.frame(0.);
        rt.settle_all();
        rt.frame(0.);
        assert!(rt.state.grid.header.is_some());
    }

    #[test]
    fn header_keeps_selection_widths_and_expansion_when_name_is_hidden() {
        let mut rt = fixture();
        let key = rt.state.app.row_key(0).unwrap();
        rt.state.grid.table.set_column_width("Time", 243.);
        header(&mut rt);
        assert_eq!(
            rt.elements()
                .iter()
                .filter(|el| el.role == "menuitemcheckbox")
                .count(),
            10
        );
        rt.click("watch-pin-name");
        assert!(rt.state.app.settings.view.columns.name_pinned);
        rt.click("watch-column-Time");
        rt.click("watch-column-FullName");
        assert!(rt.state.grid.header.is_some());
        assert!(!rt.state.app.settings.view.columns.name_pinned);
        assert!(rt.state.app.selected_rows.contains(&key));
        rt.key(KeyEvent::from(Key::Escape));
        rt.frame(0.);
        assert!(rt.state.grid.header.is_none());
        assert_eq!(rt.presented_focus_key(), Some("signals"));
        rt.key(KeyEvent::from(Key::Right));
        rt.frame(0.);
        assert!(rt.state.app.expanded_values().contains(&(key, Vec::new())));
        assert_eq!(rt.state.grid.table.column_width("Time"), Some(243.));
        assert!(rt.state.app.dispatched_for_test().is_empty());
    }

    #[test]
    fn shift_f10_and_space_toggle_without_closing_then_open_existing_editor() {
        let mut rt = fixture();
        rt.key(KeyEvent {
            key: Key::Function(10),
            mods: Mods {
                shift: true,
                ..Mods::default()
            },
        });
        rt.frame(0.);
        rt.settle_all();
        rt.frame(0.);
        assert!(rt.state.grid.header.is_some());
        assert_eq!(rt.presented_focus_key(), Some("watch-column-Status"));
        rt.key(KeyEvent::from(Key::Text(" ".into())));
        rt.frame(0.);
        rt.key_up(KeyEvent::from(Key::Text(" ".into())));
        rt.frame(0.);
        assert_eq!(
            rt.state.app.settings.view.columns.hidden,
            [ColumnId::Status]
        );
        assert!(rt.state.grid.header.is_some());
        rt.click("watch-configure");
        assert!(rt.state.grid.header.is_none());
        assert!(rt.state.app.dialogs.columns.open);
        assert_eq!(rt.state.app.settings.view.columns.hidden.len(), 1);
    }
}
