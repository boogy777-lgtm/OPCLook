use super::state::{FolderReceipt, FolderTracking, WatchedItems};
use super::*;
use crate::bff::model::{BrowseNode, CommandKind, NodeKind, RequestId, SessionId};
use crate::constants::ADD_CHILDREN_CAP;
use crate::i18n::{Tr, tr};
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum BrowseMode {
    Manual,
    Expand,
    Refresh,
    AddChildren,
}

impl AddChildrenJob {
    fn new(view: &SessionView, epoch: Option<RequestId>) -> Self {
        let mut fresh_leaves = HashSet::new();
        if let Some(ua) = view.ua() {
            let now = Instant::now();
            for (index, item) in view.tree.iter().enumerate() {
                if fresh_leaves.len() >= ADD_CHILDREN_CAP {
                    break;
                }
                if item.node.kind == NodeKind::Item
                    && item.node.has_children
                    && item.loaded
                    && !ua
                        .schema
                        .stale(opclook_engine::ua_schema::Target::Branch(item.id), now)
                    && view
                        .tree
                        .get(index.saturating_add(1))
                        .is_none_or(|next| next.depth <= item.depth)
                {
                    fresh_leaves.insert(item.node.node_id.clone());
                }
            }
        }
        Self {
            epoch,
            queue: Default::default(),
            probes: Default::default(),
            visited: HashSet::new(),
            fresh_leaves,
            in_flight: None,
            added: 0,
            cap: ADD_CHILDREN_CAP,
            capped: false,
            tracking: None,
        }
    }

    fn enqueue(&mut self, node: &str, item_id: Option<u64>, probe: bool) {
        if node.is_empty()
            || node == BrowseNode::VIEWS_ROOT_ID
            || self.visited.contains(node)
            || (probe && self.fresh_leaves.contains(node))
        {
            return;
        }
        if self.visited.len() >= self.cap {
            self.capped = true;
            // A wide UA folder can fill the budget with speculative probes
            // before a deeper folder is discovered. Displace an unsent probe
            // only. Issued requests remain in visited to prevent cycles.
            if probe {
                return;
            }
            let Some(displaced) = self.probes.pop_back() else {
                return;
            };
            self.visited.remove(&displaced);
        }
        self.visited.insert(node.to_owned());
        if probe {
            self.probes.push_back(node.to_owned());
        } else {
            self.queue.push_back((node.to_owned(), item_id));
        }
    }
}

impl App {
    /// Browse `node_id` and return the request id when the command was actually
    /// dispatched (`None` for the synthetic views root or a dead worker). The
    /// recursive add-children job uses this id to correlate its replies.
    pub fn browse(&mut self, session: SessionId, node_id: String) -> Option<RequestId> {
        if node_id == BrowseNode::VIEWS_ROOT_ID {
            self.browse_views(session);
            return None;
        }
        // By NodeId only the first tree item carrying it is meant; callers that
        // know the exact item use `browse_item`.
        let item_id = self
            .session(session)?
            .tree
            .iter()
            .find(|t| !node_id.is_empty() && t.node.node_id == node_id)
            .map(|t| t.id);
        self.browse_target(session, node_id, item_id)
    }

    /// Browse the children of one specific tree item (U7). The reply is routed
    /// back to this exact item even when the same NodeId occurs elsewhere.
    pub fn browse_item(&mut self, session: SessionId, item_id: u64) -> Option<RequestId> {
        let node_id = self
            .session(session)?
            .tree
            .iter()
            .find(|t| t.id == item_id)?
            .node
            .node_id
            .clone();
        if node_id == BrowseNode::VIEWS_ROOT_ID {
            self.browse_views(session);
            return None;
        }
        self.browse_target(session, node_id, Some(item_id))
    }

    /// Called only on disclosure. Unlike manual Refresh, a right-arrow press
    /// should survive ReadPending without another gesture from the operator.
    pub(crate) fn expand_tree_item(&mut self, session: SessionId, id: u64) {
        let Some(view) = self.session(session).filter(|v| {
            v.state == SessionState::Connected
                && v.tree_available()
                && !v.deferred_expansions.contains(&id)
        }) else {
            return;
        };
        let Some(item) = view
            .tree
            .iter()
            .find(|t| t.id == id && t.expanded && !t.loading)
        else {
            return;
        };
        if item.node.is_views_root() {
            self.browse_views(session);
            return;
        }
        let node = item.node.node_id.clone();
        if matches!(
            self.browse_target_queued(session, node, Some(id), BrowseMode::Expand),
            SendOutcome::Deferred
        ) && let Some(view) = self.session_mut(session)
        {
            view.deferred_expansions.push_back(id);
        }
    }

    fn browse_target(
        &mut self,
        session: SessionId,
        node_id: String,
        item_id: Option<u64>,
    ) -> Option<RequestId> {
        match self.browse_target_queued(session, node_id, item_id, BrowseMode::Manual) {
            SendOutcome::Sent(id) => Some(id),
            SendOutcome::Deferred | SendOutcome::Failed => None,
        }
    }

    pub(super) fn browse_target_queued(
        &mut self,
        session: SessionId,
        node_id: String,
        item_id: Option<u64>,
        mode: BrowseMode,
    ) -> SendOutcome {
        let Some(view) = self.session_mut(session) else {
            return SendOutcome::Failed;
        };
        if !view.tree_available() {
            return SendOutcome::Failed;
        }
        if node_id.is_empty() {
            view.root_loading = true;
        } else if let Some(item) = item_id.and_then(|id| view.tree.iter_mut().find(|t| t.id == id))
        {
            item.loading = true;
        }
        let protocol = view.protocol();
        let (filter, view_id) = view
            .ua()
            .map_or((crate::bff::model::NodeClassFilter::All, None), |ua| {
                (ua.ua_browse_filter, ua.ua_view_id.clone())
            });
        let ctx = match (mode, item_id) {
            (BrowseMode::AddChildren, _) => PendingCtx::AddChildren,
            (BrowseMode::Expand, Some(id)) => PendingCtx::ExpandTree(id),
            (_, Some(id)) if !node_id.is_empty() => PendingCtx::TreeItem(id),
            _ => PendingCtx::None,
        };
        let is_root = node_id.is_empty();
        let outcome = self.send_with_permit_inner(
            session,
            protocol,
            CommandKind::Browse {
                node_id,
                filter,
                view_id,
            },
            ctx,
            None,
            mode != BrowseMode::Manual,
        );
        if !matches!(outcome, SendOutcome::Sent(_)) {
            if let Some(view) = self.session_mut(session) {
                if is_root {
                    view.root_loading = false;
                } else if let Some(id) = item_id {
                    if let Some(item) = view.tree.iter_mut().find(|t| t.id == id) {
                        item.loading = false;
                    }
                }
            }
        }
        outcome
    }

    /// Requests the list of server Views (UA) and, on success, seeds the tree
    /// with a synthetic «Представления» root whose children are the server Views.
    pub fn browse_views(&mut self, session: SessionId) {
        let Some(view) = self.session_mut(session) else {
            return;
        };
        let protocol = view.protocol();
        if protocol == Protocol::OpcUa {
            view.root_loading = true;
        }
        if self
            .send(session, protocol, CommandKind::BrowseViews)
            .is_none()
        {
            if let Some(view) = self.session_mut(session) {
                view.root_loading = false;
            }
        }
    }

    /// Sets the active server View for UA browsing. `None` returns to the
    /// default (Objects/value) view.
    pub fn set_ua_view(&mut self, session: SessionId, view_id: Option<String>) {
        if let Some(ua) = self.session_mut(session).and_then(|view| view.ua_mut()) {
            ua.ua_view_id = view_id;
        }
    }

    /// Selects a server View from a list and browses the root through it.
    /// `view_id = None` returns to the default view.
    pub fn view_browse(&mut self, session: SessionId, view_id: Option<String>) {
        let Some(view) = self.session_mut(session) else {
            return;
        };
        let Some(ua) = view.ua_mut() else {
            return;
        };
        ua.ua_view_id = view_id;
        self.reread_tree(session);
    }

    /// Toggles the UA «Только переменные» browse filter for a session.
    ///
    /// U5: a changed filter re-reads the session's tree from the root (the
    /// already loaded nodes were fetched with the previous filter).
    pub fn set_ua_browse_vars_only(&mut self, session: SessionId, only: bool) {
        let Some(view) = self.session_mut(session) else {
            return;
        };
        let filter = if only {
            crate::bff::model::NodeClassFilter::Variables
        } else {
            crate::bff::model::NodeClassFilter::All
        };
        let live = view.state == SessionState::Connected;
        let Some(ua) = view.ua_mut() else {
            return;
        };
        let changed = ua.ua_browse_filter != filter;
        ua.ua_browse_filter = filter;
        if changed && live {
            self.reread_tree(session);
        }
    }

    /// Drop the loaded tree of `session` and browse the root again.
    pub fn reread_tree(&mut self, session: SessionId) {
        if !self
            .session(session)
            .is_some_and(SessionView::tree_available)
        {
            return;
        }
        self.cancel_add_children(session);
        if let Some(view) = self.session_mut(session) {
            view.clear_tree();
            view.root_loaded = false;
        }
        self.selected_tree = self.selected_tree.filter(|(sid, _)| *sid != session);
        self.tree_focus = self.tree_focus.filter(|(sid, _)| *sid != session);
        self.browse(session, String::new());
    }
}

impl App {
    pub fn tree_item(&self, session: SessionId, id: u64) -> Option<&TreeItem> {
        self.session(session)
            .filter(|v| v.tree_available())?
            .tree
            .iter()
            .find(|t| t.id == id)
    }

    /// Returns the key of the table row already subscribed to the given tree
    /// item (same session and exact item id), if any.
    pub fn tree_row_key(&self, session: SessionId, item_id: &str) -> Option<ItemKey> {
        self.rows
            .iter()
            .find(|row| row.session == session && row.item_id == item_id)
            .map(|row| row.key)
    }

    /// Keyboard, mouse and drag-and-drop share the same selection semantics.
    /// A variable is added by itself even when the server lets us browse it.
    pub fn add_selected_tree(&mut self) {
        if let Some((session, id)) = self.selected_tree {
            self.add_dropped_tree(session, vec![id]);
        }
    }

    pub fn add_selected_children(&mut self) {
        if let Some((session, id)) = self.selected_tree
            && self
                .tree_item(session, id)
                .is_some_and(|item| item.node.kind == NodeKind::Branch)
        {
            self.add_selected_tree();
        }
    }

    pub fn add_dropped_tree(&mut self, session: SessionId, node_ids: Vec<u64>) {
        if self.active_session != Some(session) {
            self.journal.warn_l(Tr::DropCrossSession, &[]);
            return;
        }
        let Some(view) = self
            .session(session)
            .filter(|view| view.state == SessionState::Connected && view.tree_available())
        else {
            return;
        };
        let mut items = Vec::new();
        let mut folders = Vec::new();
        // The projection is in display order. Scan it once for a range
        // instead of searching the whole tree once for each selected row.
        let wanted = match node_ids.as_slice() {
            [] => return,
            [_] => None,
            _ => Some(node_ids.iter().copied().collect::<HashSet<_>>()),
        };
        for item in &view.tree {
            let id = item.id;
            if !wanted
                .as_ref()
                .map_or_else(|| node_ids.first() == Some(&id), |set| set.contains(&id))
            {
                continue;
            }
            match item.node.kind {
                NodeKind::Item => items.push((item.node.node_id.clone(), item.node.name.clone())),
                NodeKind::Branch if item.node.has_children && !item.node.is_views_root() => {
                    folders.push((item.node.node_id.clone(), Some(id)));
                }
                NodeKind::Branch => {}
            }
            if wanted.is_none() {
                break;
            }
        }
        if !items.is_empty() {
            self.add_items(session, items);
        } else if folders.is_empty() {
            self.journal.warn_l(Tr::DropEmptyBranch, &[]);
        }
        if !folders.is_empty() {
            self.enqueue_folders(session, folders);
        }
    }

    pub fn start_add_children(&mut self, session: SessionId, branch_node: &str) {
        if branch_node == BrowseNode::VIEWS_ROOT_ID {
            self.browse_views(session);
            return;
        }
        self.enqueue_folders(session, vec![(branch_node.to_owned(), None)]);
    }

    pub(super) fn track_folder(
        &mut self,
        session: SessionId,
        folder: &str,
    ) -> Option<FolderReceipt> {
        if self.add_children.contains_key(&session) {
            return None;
        }
        let view = self.session(session).filter(|v| v.tree_available())?;
        let mut job = AddChildrenJob::new(view, self.engine.connection_id(session));
        job.enqueue(folder, None, false);
        if job.queue.is_empty() {
            return None;
        }
        let receipt = FolderReceipt::default();
        job.tracking = Some(Box::new(FolderTracking {
            receipt: receipt.clone(),
            result: WatchedItems::default(),
        }));
        self.add_children.insert(session, job);
        self.journal.info_l(Tr::AddChildrenProgress, &[&0]);
        self.pump_folder(session);
        Some(receipt)
    }

    /// Only keep stable handles. A reused node must report its actual Watch
    /// value without a second registration, including on repeated folder walks.
    pub(super) fn add_tracked_items(
        &mut self,
        session: SessionId,
        mut items: Vec<(String, String)>,
        result: &mut WatchedItems,
    ) -> bool {
        items.retain(|(node, _)| {
            if let Some(key) = self.key_for_item(session, node) {
                result.keys.insert(key);
                false
            } else {
                true
            }
        });
        if items.is_empty() {
            return true;
        }
        let before = self.rows.len();
        if !self.add_items(session, items) {
            return false;
        }
        if let Some(added) = self.rows.get(before..) {
            result.added = result.added.saturating_add(added.len());
            result.keys.extend(added.iter().map(|row| row.key));
        }
        true
    }

    fn enqueue_folders(&mut self, session: SessionId, folders: Vec<(String, Option<u64>)>) {
        let epoch = self.engine.connection_id(session);
        if self
            .add_children
            .get(&session)
            // A manual selection takes precedence over a remote job. Never
            // merge the operator's targets into a pending agent response.
            .is_some_and(|job| job.epoch != epoch || job.tracking.is_some())
        {
            self.cancel_add_children(session);
        }
        if !self.add_children.contains_key(&session) {
            let Some(view) = self.session(session) else {
                return;
            };
            let job = AddChildrenJob::new(view, epoch);
            self.add_children.insert(session, job);
        }
        let Some(job) = self.add_children.get_mut(&session) else {
            return;
        };
        let was_capped = job.capped;
        for (node_id, item_id) in folders {
            job.enqueue(&node_id, item_id, false);
        }
        if job.capped && !was_capped {
            self.journal
                .warn_l(Tr::AddChildrenCapHit, &[&job.cap.to_string()]);
        }
        self.journal
            .info_l(Tr::AddChildrenProgress, &[&job.added.to_string()]);
        self.pump_folder(session);
    }

    /// Consume the server's reply directly, even when a manual refresh has
    /// moved the selected instance. An error is already in the journal and
    /// releases only its own slot so siblings can still complete.
    pub(super) fn advance_add_children(
        &mut self,
        session: SessionId,
        request_id: RequestId,
        response: Option<(String, Vec<BrowseNode>)>,
    ) {
        let Some(job) = self.add_children.get_mut(&session) else {
            return;
        };
        if job.epoch != self.engine.connection_id(session) {
            self.cancel_add_children(session);
            return;
        }
        if !matches!(&job.in_flight, Some((id, _, _)) if *id == request_id) {
            return;
        }
        let Some((_, expected, item_id)) = job.in_flight.take() else {
            return;
        };
        let response = response.filter(|(node_id, _)| {
            if *node_id == expected {
                true
            } else {
                self.journal.error_l(Tr::PaletteBrowseMismatch, &[]);
                false
            }
        });
        if let Some((_, mut children)) = response {
            let limit = opclook_engine::metadata::MAX_BROWSE_NODES;
            if children.len() >= limit {
                if let Some(tracking) = &mut job.tracking {
                    tracking.result.capped = true;
                }
                self.journal
                    .warn_l(Tr::BrowseResultLimit, &[&expected, &limit.to_string()]);
            }
            let was_capped = job.capped;
            // Direct items are always added, even if the browse budget is
            // exhausted. Reserve it for real folders before optional probes.
            for child in &children {
                if child.kind == NodeKind::Branch && child.has_children {
                    job.enqueue(&child.node_id, None, false);
                }
            }
            let mut items = Vec::new();
            for child in &mut children {
                if child.kind == NodeKind::Item {
                    if child.has_children {
                        job.enqueue(&child.node_id, None, true);
                    }
                    // Only the visible tree needs to keep the Browse payload.
                    // Move IDs and names for background/recursive branches.
                    items.push(if item_id.is_none() {
                        (
                            std::mem::take(&mut child.node_id),
                            std::mem::take(&mut child.name),
                        )
                    } else {
                        (child.node_id.clone(), child.name.clone())
                    });
                }
            }
            if job.capped && !was_capped {
                self.journal
                    .warn_l(Tr::AddChildrenCapHit, &[&job.cap.to_string()]);
            }
            // Only project the requested folder itself. Reconcile by stable
            // sibling identity for DA too, preserving disclosure and any
            // selection the operator moved to while this request was pending.
            if let Some(id) = item_id
                && let Some(view) = self.session_mut(session)
                && let Some(index) = view.tree.iter().position(|item| item.id == id)
            {
                super::ua_tree::reconcile(view, Some(index), children);
                if let Some(item) = view.tree.get_mut(index) {
                    item.loaded = true;
                    item.loading = false;
                }
                self.prune_tree_focus(session);
            }
            if !items.is_empty() {
                let before = self.rows.len();
                let accepted = if let Some(mut tracking) = self
                    .add_children
                    .get_mut(&session)
                    .and_then(|job| job.tracking.take())
                {
                    let accepted = self.add_tracked_items(session, items, &mut tracking.result);
                    if !accepted {
                        tracking.result.errors = tracking.result.errors.saturating_add(1);
                    }
                    if let Some(job) = self.add_children.get_mut(&session) {
                        job.tracking = Some(tracking);
                    }
                    accepted
                } else {
                    self.add_items(session, items)
                };
                if accepted
                    && self.rows.len() > before
                    && let Some(job) = self.add_children.get_mut(&session)
                {
                    job.added = job
                        .added
                        .saturating_add(self.rows.len().saturating_sub(before));
                    self.journal
                        .info_l(Tr::AddChildrenProgress, &[&job.added.to_string()]);
                }
            }
        } else {
            if let Some(tracking) = &mut job.tracking {
                tracking.result.errors = tracking.result.errors.saturating_add(1);
            }
            self.clear_folder_loading(session, item_id);
        }
        // A pending Browse blocks periodic polling in Engine::due. Finish
        // synchronously, but let tick_at offer reads first between pages.
        if self
            .add_children
            .get(&session)
            .is_some_and(|job| job.queue.is_empty() && job.probes.is_empty())
        {
            self.pump_folder(session);
        }
    }

    /// Each session yields to its own pending reads, never to another session.
    pub(super) fn pump_tree_browses(&mut self) -> bool {
        let mut changed = false;
        for index in 0..self.sessions.len() {
            if let Some(view) = self.sessions.get(index)
                && (!view.deferred_expansions.is_empty()
                    || self.add_children.contains_key(&view.id))
            {
                changed |= self.pump_session_browse(view.id);
            }
        }
        changed
    }

    pub(super) fn pump_session_browse(&mut self, session: SessionId) -> bool {
        if !self.engine.browse_deferred_at(session, Instant::now())
            && let Some(id) = self
                .session_mut(session)
                .and_then(|view| view.deferred_expansions.pop_front())
        {
            self.expand_tree_item(session, id);
            return true;
        }
        self.pump_folder(session)
    }

    fn pump_folder(&mut self, session: SessionId) -> bool {
        let Some(job) = self.add_children.get(&session) else {
            return false;
        };
        if job.epoch != self.engine.connection_id(session) {
            self.cancel_add_children(session);
            return true;
        }
        if job.in_flight.is_some() {
            return false;
        }
        let Some((node, item_id)) = job
            .queue
            .front()
            .map(|(node, id)| (node, *id))
            .or_else(|| job.probes.front().map(|node| (node, None)))
        else {
            let added = job.added;
            if let Some(job) = self.add_children.remove(&session)
                && let Some(mut tracking) = job.tracking
            {
                tracking.result.capped |= job.capped;
                let _ = tracking.receipt.set(tracking.result);
            }
            if added == 0 {
                self.journal.warn_l(Tr::FolChildrenNone, &[]);
            } else {
                self.journal.info_l(Tr::AddedSignals, &[&added.to_string()]);
            }
            return true;
        };
        if self.engine.browse_deferred_at(session, Instant::now()) {
            return false;
        }
        // A concurrent manual expansion owns its own loading indicator.
        let item_id = item_id.filter(|id| {
            self.tree_item(session, *id)
                .is_some_and(|item| item.node.node_id == *node && !item.loading)
        });
        let result =
            self.browse_target_queued(session, node.clone(), item_id, BrowseMode::AddChildren);
        if matches!(result, SendOutcome::Deferred) {
            return false;
        }
        if let Some(job) = self.add_children.get_mut(&session) {
            let queued = job
                .queue
                .pop_front()
                .map(|(node, _)| node)
                .or_else(|| job.probes.pop_front());
            if let (SendOutcome::Sent(id), Some(node)) = (result, queued) {
                job.in_flight = Some((id, node, item_id));
            } else if let Some(tracking) = &mut job.tracking {
                tracking.result.errors = tracking.result.errors.saturating_add(1);
            }
        }
        true
    }

    fn clear_folder_loading(&mut self, session: SessionId, item_id: Option<u64>) {
        if let Some(id) = item_id
            && let Some(view) = self.session_mut(session)
            && let Some(item) = view.tree.iter_mut().find(|item| item.id == id)
        {
            item.loading = false;
        }
    }

    pub fn cancel_add_children(&mut self, session: SessionId) {
        if let Some((_, _, item_id)) = self
            .add_children
            .remove(&session)
            .and_then(|job| job.in_flight)
        {
            self.clear_folder_loading(session, item_id);
        }
    }

    pub fn add_by_name(&mut self) {
        let Some(session) = self.dialogs.add_signal.session else {
            self.dialogs.add_signal.error = Some(tr(self.lang(), Tr::NoServerSelected).to_string());
            return;
        };
        if self.dialogs.add_signal.resolving.is_some() {
            // One resolution at a time; the dialog shows a spinner meanwhile.
            return;
        }
        let item_id = self.dialogs.add_signal.item_id.trim().to_string();
        if item_id.is_empty() {
            self.dialogs.add_signal.error = Some(tr(self.lang(), Tr::NameRequired).to_string());
            return;
        }
        let name = self.dialogs.add_signal.display_name.trim().to_string();
        let Some(view) = self.session(session) else {
            return;
        };
        let protocol = view.protocol();
        // For UA, a bare name that is not a valid NodeId is treated as a
        // relative BrowsePath from the root (e.g. "0:Objects/2:MyVar"); resolve
        // it first and add the first target when it arrives. The dialog stays
        // open until the answer (or its error) is in.
        if protocol == Protocol::OpcUa && !is_valid_ua_node_id(&item_id) {
            self.dialogs.add_signal.error = None;
            let path = if item_id.contains('/') {
                item_id.clone()
            } else {
                // A single segment has no namespace; browse from the root by name.
                format!("0:{item_id}")
            };
            let request_id = self.send_with(
                session,
                protocol,
                CommandKind::ResolveBrowsePath {
                    start_node: None,
                    path,
                },
                PendingCtx::ResolvePath {
                    requested: item_id,
                    name,
                },
            );
            if let Some(request_id) = request_id {
                self.dialogs.add_signal.resolving = Some((session, request_id));
            } else {
                // The command never left (dead worker): the journal has the
                // reason; say it in the dialog as well.
                self.dialogs.add_signal.error = Some(self.status.clone());
            }
            return;
        }
        if self.add_items(session, vec![(item_id, name)]) {
            self.close_add_signal_dialog();
        } else {
            self.dialogs.add_signal.error = Some(self.status.clone());
        }
    }

    /// Close «Добавить по имени» and reset its fields (also abandons a pending
    /// path resolution: its late answer is ignored).
    pub fn close_add_signal_dialog(&mut self) {
        let d = &mut self.dialogs.add_signal;
        d.open = false;
        d.resolving = None;
        d.item_id.clear();
        d.display_name.clear();
        d.error = None;
    }
}

impl App {
    pub fn set_tree_focus(&mut self, session: SessionId, id: u64) {
        self.tree_focused = true;
        self.tree_focus = Some((session, id));
        self.selected_tree = Some((session, id));
        self.active_session = Some(session);
        self.table_focus = None;
        self.table_anchor = None;
    }
}

pub(super) fn replace_roots(view: &mut SessionView, children: Vec<BrowseNode>) {
    if view.ua().is_some() {
        super::ua_tree::reconcile(view, None, children);
        return;
    }
    view.clear_tree();
    let mut id = view.next_tree_id;
    for node in children {
        view.tree.push(TreeItem {
            id,
            parent: None,
            node,
            depth: 0,
            expanded: false,
            loaded: false,
            loading: false,
        });
        id += 1;
    }
    view.next_tree_id = id;
}

/// Index one past the last descendant of the item at `index`. The tree is kept
/// in depth-first order, so the descendants are exactly the contiguous run of
/// deeper items that follows the parent: O(subtree), no per-item parent walk.
pub(super) fn subtree_end(tree: &[TreeItem], index: usize) -> usize {
    let Some(parent) = tree.get(index) else {
        return index;
    };
    let depth = parent.depth;
    let mut end = index + 1;
    while tree.get(end).is_some_and(|item| item.depth > depth) {
        end += 1;
    }
    end
}

/// Replace the children of the item at `parent_index` with `children` in a
/// single splice (U6/A4). Any previous descendants of that item are dropped;
/// nothing outside its subtree is touched.
pub(super) fn set_children(
    view: &mut SessionView,
    parent_index: usize,
    children: Vec<BrowseNode>,
    loaded: bool,
) {
    let Some(parent) = view.tree.get(parent_index) else {
        return;
    };
    let parent_id = parent.id;
    let depth = parent.depth + 1;
    let end = subtree_end(&view.tree, parent_index);
    let mut id = view.next_tree_id;
    let new_items: Vec<TreeItem> = children
        .into_iter()
        .map(|node| {
            let item = TreeItem {
                id,
                parent: Some(parent_id),
                node,
                depth,
                expanded: false,
                loaded,
                loading: false,
            };
            id += 1;
            item
        })
        .collect();
    view.next_tree_id = id;
    view.tree.splice(parent_index + 1..end, new_items);
    view.invalidate_tree();
}

/// Insert (replacing previous ones) the browse result of the tree item with id
/// `parent_item`. Returns false when that item no longer exists (the tree was
/// refreshed meanwhile), so the caller can drop the stale reply.
pub(super) fn insert_children(
    view: &mut SessionView,
    parent_item: u64,
    children: Vec<BrowseNode>,
) -> bool {
    let Some(parent_index) = view.tree.iter().position(|t| t.id == parent_item) else {
        return false;
    };
    if view.ua().is_some() {
        super::ua_tree::reconcile(view, Some(parent_index), children);
    } else {
        set_children(view, parent_index, children, false);
    }
    true
}

/// Best-effort check whether `text` is a legal OPC UA NodeId string
/// (`i=…`, `ns=…;i=…`, `s=…`, `ns=…;s=…`, `g=…`, `b=…`). Used to decide
/// whether "Добавить по имени" should treat the input as a direct NodeId or
/// as a relative BrowsePath to resolve.
fn is_valid_ua_node_id(text: &str) -> bool {
    let text = text.trim();
    if text.is_empty() {
        return false;
    }
    let id_part = if let Some((_, rest)) = text.split_once(';') {
        rest.trim()
    } else {
        text
    };
    let Some((tag, value)) = id_part.split_once('=') else {
        return false;
    };
    let value = value.trim();
    match tag.trim() {
        "i" | "g" => value.parse::<u32>().is_ok() || !value.is_empty(),
        "s" | "b" => !value.is_empty(),
        _ => false,
    }
}
