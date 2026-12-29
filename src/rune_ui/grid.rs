//! Rune owns focus, keyboard navigation and virtualization. App owns the OPC
//! data and all commands. Server-provided identifiers are never widget keys.
use std::rc::Rc;

use rune::{Cx, El, el, text};
use rune_kit_core::{Kit, TableState, TreeModel};

use super::State;
use crate::bff::model::SessionId;
use crate::i18n::{Tr, tr};

mod address;
pub(super) use address::add_selection;
pub(super) mod context;
pub(super) mod header;
mod signals;

pub(super) struct GridState {
    session: Option<SessionId>,
    generation: Option<u64>,
    tree: TreeModel<address::Node>,
    visible: Option<Rc<Vec<usize>>>,
    table: TableState,
    header: Option<header::Anchor>,
    selection_len: usize,
}

impl Default for GridState {
    fn default() -> Self {
        Self {
            session: None,
            generation: None,
            tree: TreeModel::new(),
            visible: None,
            table: TableState::new().key("signals").multi_select(true),
            selection_len: 0,
            header: None,
        }
    }
}

pub(super) fn sync(s: &mut State) -> bool {
    let changed = s.grid.session != s.app.active_session
        || s.grid.selection_len != s.grid.table.selected_len();
    s.app.sync_table_view();
    if s.grid.session != s.app.active_session || s.modal() || s.app.visible_row_count() == 0 {
        s.grid.header = None;
    }
    if s.grid.session != s.app.active_session {
        s.grid.table.reset_selection();
        s.grid.selection_len = 0;
        s.grid.session = s.app.active_session;
        s.grid.visible = None;
    }
    signals::sync_selection(s);
    address::sync(s);
    changed
}

fn hint(s: &State, kit: &Kit, message: Tr) -> El {
    el().grow(1.0).min_h(0.0).min_w(0.0).center().child(
        text(tr(s.app.lang(), message))
            .font(kit.ty.small_medium)
            .color(kit.c.text_muted)
            .shrink(),
    )
}

pub(super) fn tree(s: &State, _cx: &mut Cx<State>, kit: &Kit) -> El {
    address::view(s, kit)
}

pub(super) fn table(s: &State, _cx: &mut Cx<State>, kit: &Kit) -> El {
    let rows = if s.app.visible_row_count() == 0 {
        hint(
            s,
            kit,
            if s.app.watch_filter() != crate::app::WatchFilter::All {
                Tr::FilterEmpty
            } else if s.app.active_session.is_some() {
                Tr::TableEmptyDragHint
            } else {
                Tr::TableEmptyHelp
            },
        )
    } else {
        signals::view(s, kit)
    };
    rows.on_payload_drop_as::<State, address::DragNodes>(|s, drag, _, _| {
        address::drop_nodes(s, drag);
    })
}
