//! Reuse the normal tree Browse path for UA recovery and visible-folder checks.
use super::tree::{BrowseMode, subtree_end};
use super::{App, BrowseNode, SendOutcome, SessionId, SessionState, SessionView, TreeItem};
use opclook_engine::ua_schema::Target;
use std::ops::Range;
use std::time::Instant;

impl SessionView {
    pub(super) fn suspend_ua_tree(&mut self) {
        if let Some(ua) = self.ua_mut() {
            ua.schema.suspend();
            self.deferred_expansions.clear();
            self.root_loading = false;
            for item in &mut self.tree {
                item.loading = false;
            }
        }
    }
}

impl App {
    pub(super) fn discard_ua_tree(&mut self, session: SessionId) {
        if let Some(view) = self.session_mut(session) {
            view.clear_tree();
            view.root_loaded = false;
            view.suspend_ua_tree();
            if let Some(ua) = view.ua_mut() {
                ua.ua_view_id = None;
            }
        }
        self.selected_tree = self.selected_tree.filter(|(sid, _)| *sid != session);
        self.tree_focus = self.tree_focus.filter(|(sid, _)| *sid != session);
    }

    pub(super) fn resume_ua_tree(&mut self, session: SessionId, uncertain: bool) {
        // Missing registrations can include a namespace identity mismatch.
        if uncertain {
            self.discard_ua_tree(session);
        }
        if let Some(ua) = self.session_mut(session).and_then(SessionView::ua_mut) {
            ua.schema.resume();
        }
    }

    pub(super) fn prune_tree_focus(&mut self, session: SessionId) {
        if self.session(session).and_then(SessionView::ua).is_none() {
            return;
        }
        let exists = |(sid, id): &(SessionId, u64)| {
            *sid != session || self.tree_item(session, *id).is_some()
        };
        let selection = self.selected_tree.filter(exists);
        self.tree_focus = self.tree_focus.filter(exists);
        self.selected_tree = selection;
    }

    pub(super) fn pump_ua_schema(&mut self, now: Instant) -> bool {
        let Some(session) = self.active_session else {
            return false;
        };
        if self.add_children.contains_key(&session)
            || !self.session(session).is_some_and(|view| {
                view.visible
                    && view.state == SessionState::Connected
                    && !view.root_loading
                    && view.ua().is_some_and(|ua| ua.schema.scan_due(now))
            })
            || self.engine.browse_deferred_at(session, now)
        {
            return false;
        }
        let Some(view) = self.session_mut(session) else {
            return false;
        };
        let Some(target) = view.next_ua_schema(now) else {
            return false;
        };
        let (node_id, item_id) = match target {
            Target::Root => (String::new(), None),
            Target::Branch(id) => {
                let Some(item) = view.tree.iter().find(|t| t.id == id) else {
                    return false;
                };
                (item.node.node_id.clone(), Some(id))
            }
        };
        if matches!(
            self.browse_target_queued(session, node_id, item_id, BrowseMode::Refresh),
            SendOutcome::Deferred
        ) {
            return false;
        }
        if let Some(ua) = self.session_mut(session).and_then(SessionView::ua_mut) {
            ua.schema.attempted(target, now);
        }
        true
    }
}

/// Find one-to-one sibling matches only. Repeated NodeIds elsewhere in the
/// address space are unrelated. Ambiguous siblings get new instance IDs.
fn matches_by_id(
    old: &[TreeItem],
    children: &[BrowseNode],
    depth: usize,
) -> Vec<Option<Range<usize>>> {
    let mut keys = Vec::new();
    for (index, item) in old.iter().enumerate().filter(|(_, t)| t.depth == depth) {
        keys.push((item.node.node_id.as_str(), false, index));
    }
    for (index, node) in children.iter().enumerate() {
        keys.push((node.node_id.as_str(), true, index));
    }
    keys.sort_unstable();
    let mut matches = vec![None; children.len()];
    for group in keys.chunk_by(|a, b| a.0 == b.0) {
        if let [(_, false, old_index), (_, true, new_index)] = group
            && let Some(previous) = old.get(*old_index)
            && let Some(current) = children.get(*new_index)
            && previous.node.kind == current.kind
            && previous.node.has_children == current.has_children
            && let Some(slot) = matches.get_mut(*new_index)
        {
            *slot = Some(*old_index..subtree_end(old, *old_index));
        }
    }
    matches
}

/// The same SDK session may retain subtrees. A new SDK session or View/filter
/// change clears the tree first, so namespace indexes never cross that boundary.
pub(super) fn reconcile(
    view: &mut SessionView,
    parent_index: Option<usize>,
    children: Vec<BrowseNode>,
) {
    let (parent, depth, range, reveal) = if let Some(index) = parent_index {
        let Some(item) = view.tree.get(index) else {
            return;
        };
        (
            Some(item.id),
            item.depth.saturating_add(1),
            index.saturating_add(1)..subtree_end(&view.tree, index),
            !item.loaded || !item.expanded,
        )
    } else {
        // Views is a synthetic prefix populated independently by BrowseViews.
        let start = if view.tree.first().is_some_and(|t| t.node.is_views_root()) {
            subtree_end(&view.tree, 0)
        } else {
            0
        };
        (None, 0, start..view.tree.len(), false)
    };
    let target = parent.map_or(Target::Root, Target::Branch);
    if let Some(ua) = view.ua_mut() {
        ua.schema.received(target, Instant::now());
    }
    let Some(old) = view.tree.get(range.clone()) else {
        return;
    };
    let mut previous = old
        .iter()
        .filter(|item| item.depth == depth)
        .map(|item| &item.node);
    if children.iter().all(|node| {
        previous.next().is_some_and(|old| {
            old.node_id == node.node_id
                && old.name == node.name
                && old.kind == node.kind
                && old.has_children == node.has_children
        })
    }) && previous.next().is_none()
    {
        if reveal {
            view.invalidate_tree();
        }
        return;
    }
    // Move contiguous descendant ranges, avoiding recursion and string copies.
    let matches = matches_by_id(old, &children, depth);
    let mut previous: Vec<_> = view.tree.drain(range.clone()).map(Some).collect();
    let mut replacement = Vec::with_capacity(children.len());
    for (node, existing) in children.into_iter().zip(matches) {
        if let Some(items) = existing.and_then(|span| previous.get_mut(span))
            && let Some((first, rest)) = items.split_first_mut()
            && let Some(mut item) = first.take()
        {
            item.node = node;
            replacement.push(item);
            replacement.extend(rest.iter_mut().filter_map(Option::take));
        } else {
            let id = view.next_tree_id;
            view.next_tree_id = id.saturating_add(1);
            replacement.push(TreeItem {
                id,
                parent,
                node,
                depth,
                expanded: false,
                loaded: false,
                loading: false,
            });
        }
    }
    let mut removed: Vec<_> = previous.into_iter().flatten().map(|t| t.id).collect();
    if let Some(ua) = view.ua_mut() {
        ua.schema.forget(&mut removed);
    }
    view.tree.splice(range.start..range.start, replacement);
    view.invalidate_tree();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bff::model::{
        CommandKind, EndpointSpec, EventKind, NodeKind, UaRecoveryMode, UaRecoveryState,
    };
    use std::time::Duration;

    const SID: SessionId = SessionId::FIRST;

    fn node(id: &str, branch: bool) -> BrowseNode {
        BrowseNode {
            node_id: id.into(),
            name: id.into(),
            kind: if branch {
                NodeKind::Branch
            } else {
                NodeKind::Item
            },
            has_children: branch,
        }
    }

    fn reply(app: &mut App, parent: &str, children: Vec<BrowseNode>) {
        app.on_synced_event_for_test_at(
            SID,
            EventKind::Browse {
                node_id: parent.into(),
                children,
            },
        );
    }

    fn fixture() -> App {
        let mut app = App::new_test();
        app.seed_session(SID, EndpointSpec::ua("opc.tcp://fixture.invalid"));
        app.record_dispatches_for_test();
        reply(
            &mut app,
            "",
            vec![node("ns=2;s=A", true), node("ns=2;s=B", true)],
        );
        reply(&mut app, "ns=2;s=A", vec![node("ns=2;s=tag", false)]);
        let leaf = app.sessions[0].tree[1].id;
        app.set_tree_focus(SID, leaf);
        app
    }

    fn recovery(app: &mut App, mode: UaRecoveryMode, ambiguous: bool) {
        let now = Instant::now();
        app.on_synced_event_for_test_at(
            SID,
            EventKind::UaRecovery {
                state: UaRecoveryState::ConnectionLost { status: 1 },
            },
        );
        assert!(!app.sessions[0].tree.is_empty());
        assert!(!app.sessions[0].tree_available());
        app.add_selected_tree();
        assert!(app.rows().is_empty());
        assert!(!app.pump_ua_schema(now));
        app.on_synced_event_for_test_at(
            SID,
            EventKind::UaRecovery {
                state: UaRecoveryState::Reconnected { mode },
            },
        );
        assert!(!app.pump_ua_schema(now));
        app.on_synced_event_for_test_at(
            SID,
            EventKind::UaRecovery {
                state: UaRecoveryState::Reconciled {
                    missing: Vec::new(),
                    ambiguous,
                },
            },
        );
        assert!(app.pump_ua_schema(now));
        assert!(!app.pump_ua_schema(now + Duration::from_secs(2)));
        let commands = app.dispatched_for_test();
        assert_eq!(commands.len(), 1);
        assert!(
            matches!(&commands[0].kind, CommandKind::Browse {node_id, ..} if node_id.is_empty())
        );
        app.on_event_for_test_with_request(
            SID,
            commands[0].request_id.unwrap(),
            EventKind::Browse {
                node_id: String::new(),
                children: vec![node("ns=2;s=B", true), node("ns=2;s=A", true)],
            },
        );
    }

    #[test]
    fn reactivated_session_retains_expansion_and_selection_through_reorder() {
        let mut app = fixture();
        let selection = app.selected_tree;
        let root = app.sessions[0].tree[0].id;
        recovery(&mut app, UaRecoveryMode::ReactivatedSession, false);
        assert_eq!(app.selected_tree, selection);
        assert_eq!(app.tree_focus, selection);
        assert_eq!(app.sessions[0].tree[1].id, root);
        assert!(app.sessions[0].tree[1].expanded);
        assert_eq!(app.sessions[0].tree[2].parent, Some(root));
        assert!(app.pump_ua_schema(Instant::now() + Duration::from_secs(2)));
        assert!(app.dispatched_for_test().iter().any(
            |c| matches!(&c.kind, CommandKind::Browse {node_id, ..} if node_id == "ns=2;s=A")
        ));
    }

    #[test]
    fn new_session_never_reuses_old_tree_or_view_even_if_indexes_match() {
        let mut app = fixture();
        let old = app.sessions[0].tree[0].id;
        app.set_ua_view(SID, Some("ns=2;i=99".into()));
        recovery(&mut app, UaRecoveryMode::NewSession, false);
        assert!(app.selected_tree.is_none() && app.tree_focus.is_none());
        assert!(app.sessions[0].ua().unwrap().ua_view_id.is_none());
        assert!(app.tree_item(SID, old).is_none());
        assert_eq!(app.sessions[0].tree.len(), 2);
        assert!(!app.pump_ua_schema(Instant::now() + Duration::from_secs(2)));
    }

    #[test]
    fn ambiguous_recovery_drops_unverified_namespace_indexes_on_reactivation() {
        let mut app = fixture();
        let old = app.sessions[0].tree[0].id;
        recovery(&mut app, UaRecoveryMode::ReactivatedSession, true);
        assert!(app.selected_tree.is_none() && app.tree_focus.is_none());
        assert!(app.tree_item(SID, old).is_none());
        assert_eq!(app.sessions[0].tree.len(), 2);
    }

    #[test]
    fn changed_folder_drops_missing_selection_and_keeps_unrelated_instances() {
        let mut app = fixture();
        let other = app.sessions[0].tree[2].id;
        let now = Instant::now();
        assert!(!app.pump_ua_schema(now));
        app.sessions[0]
            .ua_mut()
            .unwrap()
            .schema
            .received(Target::Root, now + Duration::from_secs(10));
        assert!(app.pump_ua_schema(now + Duration::from_secs(31)));
        let commands = app.dispatched_for_test();
        assert_eq!(commands.len(), 1);
        assert!(
            matches!(&commands[0].kind, CommandKind::Browse {node_id, ..} if node_id == "ns=2;s=A")
        );
        app.on_event_for_test_with_request(
            SID,
            commands[0].request_id.unwrap(),
            EventKind::Browse {
                node_id: "ns=2;s=A".into(),
                children: vec![node("ns=2;s=new", false)],
            },
        );
        assert_eq!(app.sessions[0].tree[1].node.node_id, "ns=2;s=new");
        assert_eq!(app.sessions[0].tree[2].id, other);
        assert!(app.selected_tree.is_none() && app.tree_focus.is_none());
    }

    #[test]
    fn no_background_browse_for_hidden_session_or_collapsed_branch() {
        let mut app = fixture();
        let now = Instant::now();
        app.sessions[0].visible = false;
        assert!(!app.pump_ua_schema(now + Duration::from_secs(31)));
        app.sessions[0].visible = true;
        let parent = app.sessions[0].tree[0].id;
        app.sessions[0].toggle_tree(parent);
        app.sessions[0]
            .ua_mut()
            .unwrap()
            .schema
            .received(Target::Root, now + Duration::from_secs(31));
        assert!(!app.pump_ua_schema(now + Duration::from_secs(31)));
        assert!(app.dispatched_for_test().is_empty());
    }
}
