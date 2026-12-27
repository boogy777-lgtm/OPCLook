//! One catalog for keyboard and pointer commands. Recheck availability on
//! dispatch: the session may have changed since the last frame.
use super::{State, ic, panels};
use crate::app::{ConfirmAction, ReconnectState, SessionState, actions::UiAction};
use crate::bff::model::NodeKind;
use crate::i18n::{Tr, fmt, tr};
use rune::{El, Icon, Key, KeyEvent, Tx};
use rune_kit_core::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit};

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub(super) enum Action {
    Connect,
    New,
    Reconnect,
    Disconnect,
    Acquisition,
    CheckLink,
    Stop,
    Resume,
    RemoveServer,
    Import,
    Export,
    Palette,
    Journal,
    Script,
    Settings,
    About,
    Refresh,
    Add,
    AddChildren,
    Cancel,
    ByName,
    Read,
    Write,
    Remove,
    Columns,
}

impl Action {
    pub(super) fn spec(self) -> (Tr, &'static Icon) {
        use Action::*;
        match self {
            Connect => (Tr::ConnectEllipsis, &ic::SERVER),
            New => (Tr::AddTabTooltip, &ic::PLUS),
            Reconnect => (Tr::Reconnect, &ic::LINK),
            Disconnect => (Tr::Disconnect, &ic::CIRCLE_BAN_SIGN),
            Acquisition => (Tr::AcquisitionEdit, &ic::SLIDERS),
            CheckLink => (Tr::OpTest, &ic::LINK),
            Stop => (Tr::StopAttempts, &ic::CIRCLE_X),
            Resume => (Tr::ResumeAttempts, &ic::REFRESH),
            RemoveServer => (Tr::RemoveServerTooltip, &ic::TRASH),
            Import => (Tr::LoadTreeCsv, &ic::OPEN_FILE),
            Export => (Tr::SaveTreeCsv, &ic::ARROW_DOWN_TO_LINE),
            Palette => (Tr::PaletteTitle, &ic::MAGNIFYING_GLASS_MENU),
            Journal => (Tr::ShowJournal, &ic::BULLET_LIST),
            Script => (Tr::ShowScript, &ic::CODE),
            Settings => (Tr::SettingsEllipsis, &ic::SETTINGS_GEAR),
            About => (Tr::AboutProgram, &ic::INFO),
            Refresh => (Tr::RefreshBranch, &ic::REFRESH),
            Add => (Tr::AddSelected, &ic::ARROW_RIGHT),
            AddChildren => (Tr::AddChildrenSignals, &ic::BRANCH_OUT),
            Cancel => (Tr::Cancel, &ic::CLOSE),
            ByName => (Tr::AddByName, &ic::PLUS),
            Read => (Tr::Refresh, &ic::REFRESH),
            Write => (Tr::ChangeValue, &ic::PENCIL_LINE),
            Remove => (Tr::RemoveSelected, &ic::TRASH),
            Columns => (Tr::ColumnsEllipsis, &ic::LAYOUT_RIGHT),
        }
    }

    pub(super) fn visible(self, s: &State) -> bool {
        use Action::*;
        match self {
            Stop => s
                .active()
                .is_some_and(|v| matches!(v.reconnect, ReconnectState::Waiting { .. })),
            Resume => s.active().is_some_and(|v| {
                matches!(
                    v.reconnect,
                    ReconnectState::Stopped | ReconnectState::Exhausted
                )
            }),
            Reconnect => s
                .active()
                .is_some_and(|v| v.state == SessionState::Disconnected),
            Disconnect => s
                .active()
                .is_some_and(|v| v.state != SessionState::Disconnected),
            RemoveServer | Acquisition => s.active().is_some(),
            Cancel => s
                .app
                .active_session
                .is_some_and(|id| s.app.add_children.contains_key(&id)),
            _ => true,
        }
    }

    pub(super) fn enabled(self, s: &State) -> bool {
        use Action::*;
        if s.modal() || !self.visible(s) {
            return false;
        }
        let live = s
            .active()
            .is_some_and(|v| v.state == SessionState::Connected);
        match self {
            Connect | New => s
                .app
                .ui_action_unavailable(UiAction::OpenConnectDialog)
                .is_none(),
            Add | AddChildren => {
                live && s.app.selected_tree.is_some_and(|(id, key)| {
                    let kind = if self == Add {
                        NodeKind::Item
                    } else {
                        NodeKind::Branch
                    };
                    Some(id) == s.app.active_session
                        && s.app
                            .tree_item(id, key)
                            .is_some_and(|item| item.node.kind == kind)
                })
            }
            Refresh | ByName => live,
            CheckLink => {
                live && s.active().is_some_and(|view| !view.read_in_flight)
                    && s.app.active_connection_id().is_some()
            }
            Read | Write => live && !s.app.selected_rows.is_empty(),
            Remove => !s.app.selected_rows.is_empty(),
            Export => !s.app.rows().is_empty(),
            _ => true,
        }
    }

    pub(super) fn button(self, s: &State, k: &Kit, primary: bool) -> El {
        let (key, icon) = self.spec();
        let label = tr(s.app.lang(), key);
        let disabled = !self.enabled(s);
        let press = move |s: &mut State| {
            self.run(s);
        };
        let button = if primary {
            Button::new(label)
                .icon(icon)
                .variant(ButtonVariant::Contrast)
                .control_size(ControlSize::Regular)
                .disabled(disabled)
                .on_press(press)
                .build(k)
        } else {
            let style = if matches!(self, Self::RemoveServer | Self::Remove) {
                IconButtonVariant::GhostDanger
            } else {
                IconButtonVariant::Ghost
            };
            IconButton::new(icon)
                .label(label)
                .help(label)
                .variant(style)
                .disabled(disabled)
                .control_size(ControlSize::Regular)
                .on_press(press)
                .build(k)
        };
        button.key(format!("action-{self:?}"))
    }

    pub(super) fn run(self, s: &mut State) -> bool {
        use Action::*;
        if !self.enabled(s) {
            return false;
        }
        let app = &mut s.app;
        match self {
            Connect | New => {
                let _ = app.execute_ui_action(UiAction::OpenConnectDialog);
            }
            Settings => app.open_options_dialog(),
            About => app.dialogs.about.open = true,
            Columns => app.dialogs.columns.open = true,
            Palette => app.open_command_palette(),
            Journal => panels::toggle_journal(app),
            Script => panels::toggle_script(app),
            Import => panels::load_tree_csv(app),
            Export => panels::save_tree_csv(app),
            Add => app.add_selected_tree(),
            AddChildren => app.add_selected_children(),
            Cancel => {
                if let Some(session) = app.active_session {
                    app.cancel_add_children(session)
                }
            }
            ByName => {
                let d = &mut app.dialogs.add_signal;
                d.session = app.active_session;
                d.open = true;
                d.error = None;
                d.item_id.clear();
                d.display_name.clear();
                d.focus_pending = true;
            }
            CheckLink => app.check_active_link(),
            Read => app.refresh_selected_values(),
            Write => app.open_write_dialog(Vec::new()),
            Remove => app.remove_selected_rows(),
            Disconnect | RemoveServer => {
                let Some(session) = s.active() else {
                    return false;
                };
                let id = session.id;
                let name = session.display_name.clone();
                let (title, question, action) = if self == Disconnect {
                    (
                        Tr::DisconnectConfirmTitle,
                        Tr::DisconnectConfirmText,
                        ConfirmAction::Disconnect(id),
                    )
                } else {
                    (
                        Tr::RemoveFromListConfirmTitle,
                        Tr::RemoveFromListConfirmText,
                        ConfirmAction::RemoveSession(id),
                    )
                };
                let lang = s.app.lang();
                s.app.request_confirm(
                    tr(lang, title).to_owned(),
                    fmt(lang, question, &[&name]),
                    action,
                );
            }
            _ => {
                let Some(id) = app.active_session else {
                    return false;
                };
                match self {
                    Refresh => {
                        let branch = app
                            .selected_tree
                            .filter(|(sid, _)| *sid == id)
                            .and_then(|(_, key)| app.tree_item(id, key))
                            .filter(|t| t.node.kind == NodeKind::Branch)
                            .map(|t| t.id);
                        if let Some(key) = branch {
                            app.browse_item(id, key);
                        } else {
                            app.reread_tree(id);
                        }
                    }
                    Acquisition => app.open_acquisition_editor(id),
                    Reconnect => app.reconnect_session(id),
                    Stop => app.stop_reconnect(id),
                    Resume => app.resume_reconnect(id),
                    _ => return false,
                }
            }
        }
        s.sync();
        true
    }
}

pub(super) fn on_key(s: &mut State, e: &KeyEvent, tx: &mut Tx) -> bool {
    if s.context.is_some() || s.modal() || panels::editing(s) || e.mods.alt || e.mods.shift {
        return false;
    }
    let action = match e.key {
        Key::Command('n') => Action::New,
        Key::Command('p') => Action::Palette,
        Key::Command('c') if !s.app.tree_focused => {
            let Some(copy) = s.app.copy_selected_rows() else {
                return false;
            };
            tx.copy(copy);
            return true;
        }
        Key::Function(5) if !s.app.tree_focused && !s.app.selected_rows.is_empty() => Action::Read,
        Key::Function(5) => Action::Refresh,
        Key::Function(2) if !s.app.tree_focused => Action::Write,
        Key::Delete if !s.app.tree_focused => Action::Remove,
        _ => return false,
    };
    action.run(s)
}
