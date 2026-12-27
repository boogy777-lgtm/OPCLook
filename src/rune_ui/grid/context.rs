//! Context menus retain only stable identities, never live values or worker handles.
//! Revalidate the whole selection at dispatch, not once per animation frame.
use super::{State, address};
use crate::app::{Row, SessionState};
use crate::bff::model::{ItemKey, NodeKind, RequestId, SessionId};
use crate::i18n::{Tr, tr};
use crate::rune_ui::Action;
use rune::{El, PointerPress, Tx, el};
use rune_kit_core::{Kit, MenuItem, context_menu};

pub(in crate::rune_ui) struct Context {
    point: PointerPress,
    session: SessionId,
    generation: u64,
    epoch: Option<RequestId>,
    target: Target,
}

enum Target {
    Server,
    Tree {
        key: String,
        id: u64,
        signal: bool,
        selected: Box<[u64]>,
    },
    Watch(Box<[(usize, ItemKey)]>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Entry {
    Shared(Action),
    Add,
    Toggle(bool),
    Active(bool),
    Properties,
    Details,
    SessionInfo,
    CopyId,
    CopyValue,
    CopyRows,
}

fn open(s: &mut State, target: Target, point: PointerPress) {
    let Some(view) = s.active() else { return };
    let Some(generation) = view.context_generation else {
        return;
    };
    s.context = Some(Context {
        session: view.id,
        epoch: s.app.active_connection_id(),
        generation,
        point,
        target,
    });
}

pub(in crate::rune_ui) fn server(s: &mut State, session: SessionId, point: PointerPress) {
    if s.modal() || !s.app.sessions.iter().any(|v| v.id == session) {
        return;
    }
    if s.app.active_session != Some(session) {
        s.app.activate_container(session);
        s.sync();
    }
    open(s, Target::Server, point);
}

pub(super) fn tree(s: &mut State, id: u64, key: String, point: PointerPress) {
    let Some(view) = s.active() else { return };
    let Some(item) = s.app.tree_item(view.id, id) else {
        return;
    };
    let signal = item.node.kind == NodeKind::Item;
    let selected = address::context_ids(s).collect();
    open(
        s,
        Target::Tree {
            id,
            key,
            signal,
            selected,
        },
        point,
    );
}

pub(super) fn watch(s: &mut State, key: ItemKey, point: PointerPress) {
    let app = &s.app;
    let selected: Box<[_]> = app
        .visible_row_positions()
        .iter()
        .filter_map(|&pos| {
            let item = app.rows().get(pos)?;
            app.selected_rows
                .contains(&item.key)
                .then_some((pos, item.key))
        })
        .collect();
    if selected.len() == app.selected_rows.len() && app.selected_rows.contains(&key) {
        open(s, Target::Watch(selected), point);
    }
}

impl Context {
    fn current(&self, s: &State) -> bool {
        !s.modal()
            && match &self.target {
                Target::Server => true,
                Target::Tree { id, .. } => s.app.selected_tree == Some((self.session, *id)),
                Target::Watch(rows) => rows.len() == s.app.selected_rows.len(),
            }
            && s.active().is_some_and(|v| {
                v.id == self.session
                    && v.context_generation == Some(self.generation)
                    && self.epoch == s.app.active_connection_id()
            })
    }

    fn same_selection(&self, s: &State) -> bool {
        match &self.target {
            Target::Server => true,
            Target::Tree {
                id, key, selected, ..
            } => {
                s.app.selected_tree == Some((self.session, *id))
                    && s.grid.tree.visible_row(key).is_some()
                    && s.app.tree_item(self.session, *id).is_some()
                    && address::context_ids(s).eq(selected.iter().copied())
            }
            Target::Watch(rows) => {
                rows.len() == s.app.selected_rows.len()
                    && rows.iter().all(|&(pos, key)| {
                        s.app.selected_rows.contains(&key)
                            && s.app.rows().get(pos).is_some_and(|r| {
                                r.key == key && r.session == self.session && s.app.row_shown(r)
                            })
                    })
            }
        }
    }

    fn single<'a>(&self, s: &'a State) -> Option<&'a Row> {
        let Target::Watch(rows) = &self.target else {
            return None;
        };
        let [(pos, key)] = rows.as_ref() else {
            return None;
        };
        s.app
            .rows()
            .get(*pos)
            .filter(|r| r.key == *key && r.session == self.session)
    }

    fn enabled(&self, s: &State, cmd: Entry) -> bool {
        match cmd {
            Entry::Shared(action) => {
                action.enabled(s) && match action {
                    Action::Write => self.single(s).is_some_and(|r| r.write_guard().is_none()),
                    Action::Read => s.active().is_some_and(|v| {
                        matches!(&self.target, Target::Watch(rows) if rows.iter().all(|&(pos, key)| {
                            s.app.rows().get(pos).is_some_and(|r| r.key == key && r.refresh_guard(v.protocol()).is_none())
                        }))
                    }),
                    _ => true,
                }
            }
            Entry::Active(active) => {
                s.active().is_some_and(|v| {
                    v.state == SessionState::Connected
                        && v.protocol() == crate::bff::model::Protocol::OpcDa
                }) && matches!(&self.target, Target::Watch(rows) if rows.iter().any(|&(pos,key)|s.app.rows().get(pos).is_some_and(|r|r.key==key && r.can_set_active(active))))
            }
            Entry::Properties => {
                s.active().is_some_and(|v| {
                    v.state == SessionState::Connected
                        && v.protocol() == crate::bff::model::Protocol::OpcDa
                }) && self
                    .single(s)
                    .is_some_and(|r| r.da_access_rights.is_some() && r.registration_guard().is_none())
            }
            Entry::Add | Entry::Toggle(_) => s
                .active()
                .is_some_and(|v| v.state == SessionState::Connected && v.tree_available()),
            _ => true,
        }
    }

    fn item(&self, s: &State, cmd: Entry) -> MenuItem {
        let (key, label) = match cmd {
            Entry::Shared(a) => (format!("ctx-{a:?}"), a.spec().0),
            Entry::Add => ("ctx-add".into(), Tr::AddWatchCtx),
            Entry::Toggle(open) => (
                "ctx-toggle".into(),
                if open {
                    Tr::TreeExpandLabel
                } else {
                    Tr::TreeCollapseLabel
                },
            ),
            Entry::Active(active) => (
                format!("ctx-active-{active}"),
                if active { Tr::DaResume } else { Tr::DaPause },
            ),
            Entry::Properties => ("ctx-properties".into(), Tr::InspectProperties),
            Entry::Details => ("ctx-inspect".into(), Tr::InspectTag),
            Entry::SessionInfo => ("ctx-server".into(), Tr::InspectSession),
            Entry::CopyId => ("ctx-id".into(), Tr::CopyIdCtx),
            Entry::CopyValue => ("ctx-value".into(), Tr::CopyValueCtx),
            Entry::CopyRows => ("ctx-copy".into(), Tr::CopyRowsCtx),
        };
        let item = MenuItem::new(tr(s.app.lang(), label))
            .key(key)
            .disabled(!self.enabled(s, cmd))
            .danger(cmd == Entry::Shared(Action::Remove))
            .on_select_tx(move |s: &mut State, tx| {
                if let Some(context) = s.context.take() {
                    context.dispatch(s, cmd, tx);
                }
            });
        match cmd {
            Entry::Shared(a) => item.icon(a.spec().1),
            Entry::Add => item.shortcut("Enter"),
            Entry::CopyRows => item.shortcut("Ctrl+C"),
            _ => item,
        }
    }

    fn dispatch(self, s: &mut State, cmd: Entry, tx: &mut Tx) {
        if !self.current(s) || !self.same_selection(s) || !self.enabled(s, cmd) {
            return;
        }
        match cmd {
            Entry::Shared(action) => {
                action.run(s);
            }
            Entry::Active(active) => s.app.set_selected_da_active(active),
            Entry::Properties => {
                if let Some(key) = self.single(s).map(|row| row.key) {
                    crate::rune_ui::inspector::show_properties(s, key);
                }
            }
            Entry::Details => {
                if let Some(key) = self.single(s).map(|row| row.key) {
                    crate::rune_ui::inspector::show_value(s, key);
                }
            }
            Entry::SessionInfo => crate::rune_ui::inspector::show_session(s),
            Entry::CopyId => {
                if let Target::Tree { id, .. } = self.target {
                    if let Some(node) = s.app.tree_item(self.session, id) {
                        tx.copy(&node.node.node_id);
                    }
                } else if let Some(row) = self.single(s) {
                    tx.copy(&row.item_id);
                }
            }
            Entry::CopyValue => {
                if let Some(row) = self.single(s) {
                    tx.copy(row.value_text());
                }
            }
            Entry::CopyRows => {
                if let Some(copy) = s.app.copy_selected_rows() {
                    tx.copy(copy);
                }
            }
            Entry::Add | Entry::Toggle(_) => {
                if let Target::Tree { key, .. } = self.target {
                    if let Entry::Toggle(open) = cmd {
                        address::context_toggle(s, &key, open);
                    } else {
                        address::add_targets(s, &key);
                    }
                    tx.focus("address-space", false);
                }
            }
        }
    }
}

pub(in crate::rune_ui) fn sync(s: &mut State) -> bool {
    if s.context.as_ref().is_some_and(|menu| !menu.current(s)) {
        s.context = None;
        return true;
    }
    false
}

pub(in crate::rune_ui) fn overlay(s: &State, k: &Kit, mut root: El) -> El {
    use Entry::*;
    let Some(ctx) = s.context.as_ref().filter(|ctx| ctx.current(s)) else {
        return root;
    };
    let mut menu = context_menu("opc-context", el(), Some(ctx.point))
        .min_width(216.)
        .on_close(|s: &mut State| s.context = None);
    let item = |cmd| ctx.item(s, cmd);
    let shared = |action| item(Shared(action));
    match &ctx.target {
        Target::Server => {
            menu = menu
                .focus_return(format!("session-{}", ctx.session.get()))
                .item(item(SessionInfo))
                .item(shared(Action::CheckLink))
                .item(shared(Action::Acquisition));
            for action in [Action::Reconnect, Action::Disconnect] {
                if action.visible(s) {
                    menu = menu.item(shared(action));
                }
            }
        }
        Target::Tree { key, signal, .. } => {
            menu = menu.focus_return("address-space").item(item(Add));
            if s.grid.tree.is_branch(key) {
                menu = menu.item(item(Toggle(!s.grid.tree.is_expanded(key))));
            }
            if *signal {
                menu = menu.item(item(CopyId));
            } else {
                menu = menu.item(shared(Action::Refresh));
            }
            if Action::Cancel.visible(s) {
                menu = menu.item(shared(Action::Cancel));
            }
        }
        Target::Watch(rows) => {
            menu = menu.focus_return("signals");
            if rows.len() == 1 {
                menu = menu.item(item(Details));
                if s.active()
                    .is_some_and(|v| v.protocol() == crate::bff::model::Protocol::OpcDa)
                {
                    menu = menu.item(item(Properties));
                }
                menu = menu
                    .item(item(CopyId))
                    .item(item(CopyValue))
                    .item(shared(Action::Write));
            } else {
                menu = menu
                    .group_label(format!(
                        "{} {}",
                        tr(s.app.lang(), Tr::SelectedLabel),
                        rows.len()
                    ))
                    .item(item(CopyRows));
            }
            if s.active()
                .is_some_and(|v| v.protocol() == crate::bff::model::Protocol::OpcDa)
            {
                menu = menu.item(item(Active(false))).item(item(Active(true)));
            }
            menu = menu
                .item(shared(Action::Read))
                .separator()
                .item(shared(Action::Remove));
        }
    }
    let mut layer = Vec::new();
    menu.build_overlay(k, &mut layer);
    for overlay in layer {
        root = root.child(overlay);
    }
    root
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::bff::model::{BrowseNode, CommandKind, EndpointSpec, Value};
    use crate::rune_ui::{WINDOW, view};
    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    const SID: SessionId = SessionId::FIRST;

    fn start(app: App) -> Runtime<State> {
        let mut rt = Runtime::new(State::new(app), view, WINDOW, Env::new(false, 1.));
        settle(&mut rt);
        rt
    }

    fn settle(rt: &mut Runtime<State>) {
        for _ in 0..15 {
            rt.frame(1. / 60.);
        }
    }

    fn secondary(rt: &mut Runtime<State>, key: &str) {
        let (x, y) = rt.find(key).unwrap();
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        settle(rt);
        assert!(rt.find("opc-context-menu").is_some());
    }

    #[test]
    fn watch_menu_preserves_inside_selection_replaces_outside_and_guards_rights() {
        let mut app = App::new_test();
        app.seed_session(SID, EndpointSpec::da("", "Menu.Test"));
        let first = app.seed_writable_row(SID, "A", "A", Value::I64(5));
        let second = app.seed_writable_row(SID, "B", "B", Value::I64(6));
        let third = app.seed_row(SID, "C", "C", Value::I64(7));
        let mut rt = start(app);
        rt.click(&first.to_string());
        rt.key(KeyEvent {
            key: Key::Down,
            mods: Mods {
                shift: true,
                ..Mods::NONE
            },
        });
        settle(&mut rt);
        secondary(&mut rt, &first.to_string());
        assert_eq!(rt.state.app.selected_rows, [first, second].into());
        assert!(rt.find("ctx-copy").is_some());
        assert!(rt.find("ctx-Write").is_none());
        rt.key(KeyEvent::from(Key::Escape));
        settle(&mut rt);
        assert!(rt.state.context.is_none());

        secondary(&mut rt, &third.to_string());
        assert_eq!(rt.state.app.selected_rows, [third].into());
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("ctx-Write") && e.disabled)
        );
        rt.key(KeyEvent::from(Key::Escape));
        settle(&mut rt);

        rt.click(&first.to_string());
        rt.key(KeyEvent::from(Key::ContextMenu));
        settle(&mut rt);
        assert!(rt.find("ctx-Write").is_some());
        // Rights changed after the menu was rendered, before the click.
        rt.state.app.rows_mut_for_test()[0].writable = false;
        rt.click("ctx-Write");
        assert!(!rt.state.app.dialogs.write.open);
        assert!(rt.state.app.dispatched_for_test().is_empty());
    }

    #[test]
    fn f5_cannot_bypass_a_write_only_mask_and_filtering_dismisses_the_row_menu() {
        let mut app = App::new_test();
        app.seed_session(SID, EndpointSpec::da("", "Menu.Test"));
        let key = app.seed_writable_row(SID, "A", "A", Value::I64(5));
        app.rows_mut_for_test()[0].da_access_rights = Some(2);
        app.record_dispatches_for_test();
        let mut rt = start(app);
        // Runtime::new does not inherit the desktop AppSpec key handler.
        // F5 is a global shortcut, unlike the table's own key previews.
        rt.on_key = Some(crate::rune_ui::actions::on_key);
        rt.click(&key.to_string());
        rt.key(KeyEvent::from(Key::Function(5)));
        settle(&mut rt);
        assert_eq!(
            rt.state.app.status,
            tr(rt.state.app.lang(), Tr::InspectNoAccess)
        );
        secondary(&mut rt, &key.to_string());
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("ctx-Read") && e.disabled)
        );
        rt.state
            .app
            .set_watch_filter(crate::app::WatchFilter::Issues);
        rt.state.sync();
        assert!(rt.state.context.is_none());
        assert!(rt.state.app.selected_rows.is_empty());
        assert!(rt.state.app.dispatched_for_test().is_empty());
    }

    #[test]
    fn tree_menu_adds_visible_selection_and_restores_keyboard_navigation() {
        let mut app = App::new_test();
        app.seed_session(SID, EndpointSpec::da("", "Menu.Test"));
        for name in ["A", "B"] {
            app.seed_tree_item(
                SID,
                None,
                0,
                BrowseNode {
                    node_id: name.into(),
                    name: name.into(),
                    kind: NodeKind::Item,
                    has_children: false,
                },
            );
        }
        app.record_dispatches_for_test();
        let mut rt = start(app);
        rt.key(KeyEvent::from(Key::Down));
        rt.frame(0.);
        rt.key(KeyEvent {
            key: Key::Down,
            mods: Mods {
                shift: true,
                ..Mods::NONE
            },
        });
        settle(&mut rt);
        assert_eq!(address::context_ids(&rt.state).count(), 2);
        rt.key(KeyEvent::from(Key::ContextMenu));
        settle(&mut rt);
        assert!(rt.find("ctx-add").is_some());
        rt.click("ctx-add");
        settle(&mut rt);
        assert_eq!(rt.state.app.rows().len(), 2);
        assert_eq!(rt.presented_focus_key(), Some("address-space"));
        assert!(!rt.state.modal());
    }

    #[test]
    fn server_menu_activates_tab_and_expires_on_epoch_or_tab_change() {
        let mut app = App::new_test();
        let other = SID.successor().unwrap();
        app.seed_session(SID, EndpointSpec::da("", "First.Test"));
        app.seed_session(other, EndpointSpec::da("", "Other.Test"));
        app.record_dispatches_for_test();
        let mut rt = start(app);
        let tab = format!("session-{}", SID.get());
        secondary(&mut rt, &tab);
        assert_eq!(rt.state.app.active_session, Some(SID));
        assert!(rt.state.app.dispatched_for_test().is_empty());
        assert!(rt.find("ctx-CheckLink").is_some());
        rt.state.app.sessions[0].context_generation = Some(2);
        rt.state.sync();
        rt.invalidate();
        settle(&mut rt);
        assert!(rt.state.context.is_none());
        assert!(rt.find("ctx-CheckLink").is_none());
        assert!(rt.state.app.dispatched_for_test().is_empty());
        rt.state.sync();
        settle(&mut rt);
        secondary(&mut rt, &tab);
        rt.click("ctx-CheckLink");
        assert!(
            rt.state
                .app
                .dispatched_for_test()
                .iter()
                .any(|cmd| matches!(cmd.kind, CommandKind::Test))
        );
        settle(&mut rt);
        secondary(&mut rt, &tab);
        rt.state.app.activate_container(other);
        rt.state.sync();
        assert!(rt.state.context.is_none());
    }
}
