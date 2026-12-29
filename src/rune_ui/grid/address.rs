use std::rc::Rc;

use rune::{DragPayload, El, Key, KeyEvent, Tx, col, row, text, tok::space};
use rune_kit_core::glyphs as icons;
use rune_kit_core::{
    Button, ButtonVariant, Checkbox, ControlSize, IconButton, Kit, Tree, TreeItem, TreeModel,
};

use super::{State, hint};
use crate::app::{SessionState, TreeItem as BrowseItem};
use crate::bff::model::{NodeClassFilter, NodeKind, SessionId};
use crate::i18n::{Tr, tr};

const TREE: &str = "address-space";

pub(super) struct Node {
    id: u64,
    label: String,
    kind: Kind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Branch,
    Signal,
    Views,
    View,
}

impl Kind {
    fn subscribable(self) -> bool {
        matches!(self, Self::Branch | Self::Signal)
    }
}

pub(super) struct DragNodes {
    session: SessionId,
    generation: Option<u64>,
    ids: Vec<u64>,
}

// A UA NodeId can occur under several parents. Use the browse instance,
// scoped to the session, for all UI interactions including deferred events.
fn key(session: SessionId, id: u64) -> String {
    format!("{session}/{id}")
}

fn project(
    session: SessionId,
    items: &[BrowseItem],
    old: &TreeModel<Node>,
    views: Option<u64>,
) -> TreeModel<Node> {
    let mut model = TreeModel::new().key(TREE).multi_select(true);
    for item in items {
        let parent = item.parent.map(|id| key(session, id));
        let id = key(session, item.id);
        let node = Node {
            id: item.id,
            label: item.node.name.clone(),
            kind: if views == Some(item.id) {
                Kind::Views
            } else if views.is_some() && item.parent == views {
                Kind::View
            } else if item.node.kind == NodeKind::Item {
                Kind::Signal
            } else {
                Kind::Branch
            },
        };
        // A loaded branch gains its chevron from its children. Empty browse
        // results therefore turn even a potential UA container into a leaf.
        if item.node.has_children && !item.loaded {
            model.insert_branch(parent.as_deref(), &id, node);
        } else {
            model.insert(parent.as_deref(), &id, node);
        }
        if old.is_selected(&id) {
            model.set_selected(&id, true);
        }
    }
    for item in items.iter().filter(|item| item.expanded) {
        model.set_expanded(&key(session, item.id), true);
    }
    model
}

pub(super) fn sync(s: &mut State) {
    let Some(view) = s.active() else {
        if s.grid.visible.take().is_some() || !s.grid.tree.is_empty() {
            s.grid.tree = TreeModel::new();
        }
        s.grid.generation = None;
        return;
    };
    let visible = view.visible_tree_indices();
    if s.grid.generation == view.context_generation
        && s.grid
            .visible
            .as_ref()
            .is_some_and(|prev| Rc::ptr_eq(prev, &visible))
    {
        return;
    }
    let generation = view.context_generation;
    let session_id = view.id;
    let marker = view.ua().and_then(|_| {
        view.tree()
            .iter()
            .find(|item| item.parent.is_none() && item.node.is_views_root())
    });
    let mut tree = project(
        session_id,
        view.tree(),
        &s.grid.tree,
        marker.map(|item| item.id),
    );
    // Expand a newly returned Views folder once. Subsequent refreshes
    // preserve the user's disclosure state.
    let reveal = marker
        .filter(|item| {
            item.loaded && !item.expanded && s.grid.tree.get(&key(session_id, item.id)).is_none()
        })
        .map(|item| item.id);
    if let Some((session, id)) = s
        .app
        .selected_tree
        .filter(|(session, _)| *session == view.id)
    {
        let selected = key(session, id);
        tree.set_selected(&selected, true);
    }
    let visible = if let Some(id) = reveal
        && let Some(view) = s.app.sessions.iter_mut().find(|view| view.id == session_id)
    {
        view.toggle_tree(id);
        tree.set_expanded(&key(session_id, id), true);
        view.visible_tree_indices()
    } else {
        visible
    };
    s.grid.visible = Some(visible);
    s.grid.generation = generation;
    s.grid.tree = tree;
}

fn select(s: &mut State, key: &str) -> Option<(SessionId, u64)> {
    let view = s.active()?;
    if s.grid.session != Some(view.id) || s.grid.generation != view.context_generation {
        return None;
    }
    let session = view.id;
    let node = s.grid.tree.get(key)?;
    let id = node.id;
    s.app.tree_item(session, id)?;
    s.app.set_tree_focus(session, id);
    if !node.kind.subscribable() {
        // Views only choose the browse scope; never pass them to AddItems or
        // start a recursive add-children job with the synthetic root.
        s.app.selected_tree = None;
    }
    Some((session, id))
}

fn toggle(s: &mut State, key: &str, open: bool) {
    let Some((session, id)) = select(s, key) else {
        return;
    };
    let Some(view) = s.app.sessions.iter_mut().find(|view| view.id == session) else {
        return;
    };
    let Some(item) = view.tree().iter().find(|item| item.id == id) else {
        return;
    };
    if item.expanded == open {
        return;
    }
    let browse = view.toggle_tree(id);
    // Rune already applied this expansion locally. Don't rebuild until a new
    // browse response invalidates the application's tree projection.
    s.grid.visible = Some(view.visible_tree_indices());
    if browse {
        s.app.expand_tree_item(session, id);
    }
}

fn ua_ready(s: &State, session: SessionId) -> bool {
    s.active().is_some_and(|view| {
        view.id == session
            && view.ua().is_some()
            && view.tree_available()
            && view.state == SessionState::Connected
            && !view.root_loading
    })
}

fn change_view(s: &mut State, session: SessionId, view: Option<String>) {
    if ua_ready(s, session) {
        // Invalidate the previous subtree, selection and recursive operation
        // before any new browse can inherit the selected View.
        s.app.view_browse(session, view);
        sync(s);
    }
}

fn activate(s: &mut State, key: &str) {
    let Some((session, id)) = select(s, key) else {
        return;
    };
    if !s
        .active()
        .is_some_and(|v| v.state == SessionState::Connected && v.tree_available())
    {
        return;
    }
    match s.grid.tree.get(key).map(|node| node.kind) {
        Some(Kind::Signal | Kind::Branch) => {
            s.grid.tree.select(key);
            s.app.add_selected_tree();
        }
        Some(Kind::View) => {
            if let Some(item) = s.app.tree_item(session, id) {
                let view_id = item.node.node_id.clone();
                change_view(s, session, Some(view_id));
            }
        }
        _ => {}
    }
}

// Rune treats any expandable row as a folder, including variables whose
// children have not been browsed yet. Enter must use the OPC node kind even
// when the disclosure triangle appears or disappears on a Browse reply.
fn tree_key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if event.key != Key::Enter || tx.focused() != Some(TREE) {
        return false;
    }
    let tree = &s.grid.tree;
    let Some(key) = tree.cursor().filter(|key| tree.visible_row(key).is_some()) else {
        return false;
    };
    if !tree.get(key).is_some_and(|node| node.kind.subscribable()) {
        return false;
    }
    if !tx.key_repeat() && event.mods.is_empty() && !s.modal() {
        let key = key.to_owned();
        add_targets(s, &key);
    }
    true
}

fn expandable_row(mut row: El, id: &str) -> El {
    // Keep Rune's layout, drag payload and multi-selection. Only the chevron
    // toggles disclosure, so a first click cannot move or replace the target.
    if let Some(chevron) = row
        .children
        .iter_mut()
        .find(|e| e.key_ref() == Some("chevron"))
    {
        let key = id.to_owned();
        *chevron = std::mem::replace(chevron, rune::el()).on_background_press(
            move |s: &mut State, tx: &mut Tx| {
                if s.grid.tree.click(&key, tx.mods()) {
                    s.grid.tree.toggle(&key);
                    let open = s.grid.tree.is_expanded(&key);
                    toggle(s, &key, open);
                } else {
                    select(s, &key);
                }
                tx.focus(TREE, false);
            },
        );
    }
    let key = id.to_owned();
    let target = key.clone();
    row.on_press(move |s: &mut State, tx: &mut Tx| {
        s.grid.tree.click(&key, tx.mods());
        select(s, &key);
    })
    .on_double_press(move |s: &mut State, tx: &mut Tx| {
        if tx.mods().is_empty() {
            activate(s, &target);
        }
    })
}

// Keep the focus on the invoking row. Rune's selected() also includes
// descendants of collapsed branches, which are not part of this action.
fn targets(s: &State, key: &str) -> Option<DragNodes> {
    let view = s.active()?;
    let tree = &s.grid.tree;
    if Some(view.id) != s.grid.session
        || view.context_generation != s.grid.generation
        || !view.tree_available()
        || view.state != SessionState::Connected
        || tree.visible_row(key).is_none()
    {
        return None;
    }
    let source = tree.get(key).filter(|node| node.kind.subscribable())?;
    let ids = if tree.is_selected(key) {
        (0..tree.visible_len())
            .filter_map(|row| tree.visible_id(row))
            .filter(|id| tree.is_selected(id))
            .filter_map(|id| tree.get(id).filter(|n| n.kind.subscribable()).map(|n| n.id))
            .collect()
    } else {
        vec![source.id]
    };
    Some(DragNodes {
        session: view.id,
        generation: view.context_generation,
        ids,
    })
}

pub(in crate::rune_ui) fn add_selection(s: &mut State) {
    if let Some((session, id)) = s.app.selected_tree {
        add_targets(s, &key(session, id));
    }
}

pub(in crate::rune_ui) fn add_targets(s: &mut State, key: &str) {
    if let Some(targets) = targets(s, key)
        && select(s, key).is_some()
    {
        s.app.add_dropped_tree(targets.session, targets.ids);
    }
}

fn drag(s: &State, key: &str) -> Option<DragPayload> {
    targets(s, key).map(DragPayload::new)
}

pub(super) fn drop_nodes(s: &mut State, drag: &DragNodes) {
    if s.app.sessions.iter().any(|view| {
        view.id == drag.session
            && view.context_generation == drag.generation
            && view.tree_available()
            && view.state == SessionState::Connected
    }) {
        s.app.add_dropped_tree(drag.session, drag.ids.clone());
    }
}

pub(super) fn view(s: &State, kit: &Kit) -> El {
    let body = outline(s, kit);
    let Some(session) = s.active() else {
        return body;
    };
    let Some(ua) = session.ua() else { return body };
    let id = session.id;
    let lang = s.app.lang();
    let enabled = ua_ready(s, id);
    let only = ua.ua_browse_filter == NodeClassFilter::Variables;
    let controls = row()
        .w_full()
        .center_y()
        .flex_wrap()
        .gap(space::S2)
        .px(space::S2)
        .py(space::S1)
        .child(
            Checkbox::new(only)
                .label(tr(lang, Tr::OnlyVars))
                .disabled(!enabled)
                .on_toggle(move |s: &mut State| {
                    if ua_ready(s, id) {
                        s.app.set_ua_browse_vars_only(id, !only);
                        sync(s);
                    }
                })
                .build(kit),
        )
        .child(
            Button::new(tr(lang, Tr::ViewsRoot))
                .variant(ButtonVariant::Ghost)
                .icon(&icons::EYE)
                .control_size(ControlSize::Small)
                .help(tr(lang, Tr::OpBrowseViews))
                .disabled(!enabled)
                .on_press(move |s: &mut State| {
                    if ua_ready(s, id) {
                        s.app.browse_views(id);
                    }
                })
                .build(kit),
        );
    let mut pane = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .min_w(0.0)
        .child(controls);
    if let Some(view) = &ua.ua_view_id {
        pane = pane.child(
            row()
                .w_full()
                .center_y()
                .gap(space::S2)
                .px(space::S2)
                .child(
                    text(view)
                        .font(kit.ty.mono)
                        .color(kit.c.text_accent)
                        .truncate()
                        .grow(1.0)
                        .shrink()
                        .help(view),
                )
                .child(
                    Button::new(tr(lang, Tr::Reset))
                        .control_size(ControlSize::Small)
                        .disabled(!enabled)
                        .on_press(move |s: &mut State| change_view(s, id, None))
                        .build(kit),
                ),
        );
    }
    pane.child(body)
}

fn outline(s: &State, kit: &Kit) -> El {
    let Some(session) = s.active() else {
        return hint(s, kit, Tr::ConnectPrompt);
    };
    if s.grid.tree.is_empty() || s.grid.session != Some(session.id) {
        return hint(
            s,
            kit,
            if session.root_loading {
                Tr::LoadingTree
            } else if session.state != SessionState::Connected {
                Tr::NoConnection
            } else {
                Tr::TreeNotLoaded
            },
        );
    }
    let lang = s.app.lang();
    let controls = kit.clone();
    let live = session.state == SessionState::Connected && session.tree_available();
    Tree::new(
        |s: &State| &s.grid.tree,
        |s: &mut State| &mut s.grid.tree,
        |node: &Node| &node.label,
    )
    .name(&session.display_name)
    .scroll_bar(true)
    .row(move |node, row| {
        let item = TreeItem::new(&node.label);
        if matches!(node.kind, Kind::Signal | Kind::View) {
            let key = row.id.to_owned();
            let (glyph, help) = if node.kind == Kind::View {
                (&icons::EYE, Tr::OpBrowseViews)
            } else {
                (&icons::PLUS, Tr::AddNodeTooltip)
            };
            let button = IconButton::new(glyph)
                .control_size(ControlSize::Small)
                .disabled(!live)
                .help(tr(lang, help))
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    activate(s, &key);
                    tx.focus(TREE, false);
                })
                .build(&controls);
            item.leading(button)
        } else {
            item.icon(if row.expanded == Some(true) {
                &icons::FOLDER_OPEN
            } else {
                &icons::FOLDER
            })
            .icon_color(controls.c.icon_muted)
        }
    })
    .row_el(|_, node, row, el| {
        if row.expanded.is_some() && node.kind.subscribable() {
            expandable_row(el, row.id)
        } else {
            el
        }
    })
    .on_menu(|s, key, point, tx| {
        if s.modal()
            || s.grid.tree.visible_row(key).is_none()
            || !s
                .grid
                .tree
                .get(key)
                .is_some_and(|node| node.kind.subscribable())
        {
            return;
        }
        let Some((_, id)) = select(s, key) else {
            return;
        };
        if !s.grid.tree.is_selected(key) {
            s.grid.tree.select(key);
        }
        tx.focus(TREE, false);
        super::context::tree(s, id, key.to_owned(), point);
    })
    .on_select(|s, key, _| {
        select(s, key);
    })
    .on_toggle(|s, key, open, _| toggle(s, key, open))
    .on_open(|s, key, tx| {
        if tx.mods().is_empty() {
            activate(s, key);
        }
    })
    .on_drag_payload(drag)
    .build(s, kit)
    .on_mount(|s: &mut State, tx: &mut Tx| {
        // A newly connected server with an empty Watch is ready for Down.
        // Later Browse replies must never pull focus back from a populated grid.
        if s.app.visible_row_count() == 0
            && !s.modal()
            && !super::super::panels::editing(s)
            && s.active()
                .is_some_and(|v| v.state == SessionState::Connected)
        {
            tx.focus(TREE, true);
        }
    })
    .on_key_preview(tree_key)
    .on_focus_change(|s: &mut State, focused, _| {
        if focused {
            s.app.tree_focused = true;
        }
    })
    .grow(1.0)
    .min_h(0.0)
    .min_w(0.0)
}

pub(super) fn context_ids(s: &State) -> impl Iterator<Item = u64> + '_ {
    let tree = &s.grid.tree;
    tree.selected().filter_map(|key| {
        tree.visible_row(key)?;
        tree.get(key)
            .filter(|node| node.kind.subscribable())
            .map(|node| node.id)
    })
}

pub(super) fn context_toggle(s: &mut State, key: &str, open: bool) {
    if s.grid.tree.is_branch(key) && s.grid.tree.is_expanded(key) != open {
        s.grid.tree.set_expanded(key, open);
        toggle(s, key, open);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bff::model::BrowseNode;

    fn item(id: u64, parent: Option<u64>, loaded: bool) -> BrowseItem {
        BrowseItem {
            id,
            parent,
            node: BrowseNode {
                node_id: "same-under-two-parents".into(),
                name: "variable".into(),
                kind: NodeKind::Item,
                has_children: true,
            },
            depth: usize::from(parent.is_some()),
            expanded: false,
            loaded,
            loading: false,
        }
    }

    #[test]
    fn unloaded_variables_remain_browsable_and_loaded_empty_variables_are_leaves() {
        let session = SessionId::FIRST;
        let tree = project(
            session,
            &[item(1, None, false), item(2, None, true)],
            &TreeModel::new(),
            None,
        );
        assert!(tree.is_branch(&key(session, 1)));
        assert!(!tree.is_branch(&key(session, 2)));
        assert!(
            tree.get(&key(session, 1))
                .is_some_and(|node| node.kind == Kind::Signal)
        );
    }

    #[test]
    fn aliased_nodes_keep_separate_identity_selection_and_disclosure() {
        let session = SessionId::FIRST;
        let mut items = [
            item(1, None, true),
            item(2, Some(1), true),
            item(3, None, true),
            item(4, Some(3), true),
        ];
        items[0].expanded = true;
        let mut tree = project(session, &items, &TreeModel::new(), None);
        assert_eq!(tree.visible_len(), 3);
        assert!(tree.visible_row(&key(session, 2)).is_some());
        assert!(tree.visible_row(&key(session, 4)).is_none());
        tree.select(&key(session, 2));
        items[2].expanded = true;
        let rebuilt = project(session, &items, &tree, None);
        assert_eq!(rebuilt.visible_len(), 4);
        assert!(rebuilt.is_selected(&key(session, 2)));
        assert!(!rebuilt.is_selected(&key(session, 4)));
        if let Some(other) = session.successor() {
            assert_eq!(project(other, &items, &tree, None).selected().count(), 0);
        }
    }

    #[cfg(feature = "test-support")]
    #[test]
    fn ua_views_change_scope_without_becoming_subscription_targets() {
        use crate::app::App;
        use crate::bff::model::{CommandKind, EndpointSpec};

        let mut app = App::new_test();
        let session = SessionId::FIRST;
        app.seed_session(session, EndpointSpec::ua("opc.tcp://fixture.invalid"));
        let root = app.seed_tree_item(
            session,
            None,
            0,
            BrowseNode {
                node_id: BrowseNode::VIEWS_ROOT_ID.into(),
                name: "Views".into(),
                kind: NodeKind::Branch,
                has_children: true,
            },
        );
        let view_id = "ns=3;s=Area/Line";
        let view = app.seed_tree_item(
            session,
            Some(root),
            1,
            BrowseNode {
                node_id: view_id.into(),
                name: "Line".into(),
                kind: NodeKind::Branch,
                has_children: true,
            },
        );
        app.record_dispatches_for_test();
        let mut s = State::new(app);
        assert!(s.grid.tree.is_expanded(&key(session, root)));
        for id in [root, view] {
            select(&mut s, &key(session, id));
            assert!(s.app.selected_tree.is_none());
            assert!(drag(&s, &key(session, id)).is_none());
        }
        activate(&mut s, &key(session, view));
        assert_eq!(
            s.active()
                .and_then(|view| view.ua())
                .and_then(|ua| ua.ua_view_id.as_deref()),
            Some(view_id)
        );
        assert!(s.app.dispatched_for_test().into_iter().any(|command| {
            matches!(command.kind, CommandKind::Browse { node_id, view_id: Some(scope), .. }
                if node_id.is_empty() && scope == view_id)
        }));
        assert!(s.app.rows().is_empty());
        assert!(s.grid.tree.is_empty());
        let _ = s.app.shutdown();
    }
}
