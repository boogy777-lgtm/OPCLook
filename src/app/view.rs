//! What the signal table shows (V1): the tags of the active session only.
//!
//! Every session (one server endpoint) has its own tag list. The table lists
//! the rows of the active tab; with no active tab it lists all rows, so a row
//! never disappears without a tab that owns it being picked.
//!
//! `table_focus` / `table_anchor` are positions in this visible list, not in
//! `rows`. Selection never reaches rows of another session: switching the tab
//! drops the selection, so Delete or a write can only act on rows the user sees.

use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WatchFilter {
    All,
    Issues,
    Waiting,
    Bad,
    Uncertain,
    LocalError,
    NoData,
}

impl WatchFilter {
    pub(super) fn matches(self, row: &Row, protocol: Protocol) -> bool {
        // An unknown registration outcome is a local problem even if the
        // last native signal quality was Good. Preserve native quality filters.
        if row.da_unknown && matches!(self, Self::Issues | Self::LocalError) {
            return true;
        }
        let class = match &row.quality {
            RowQuality::Error(_) => Self::LocalError,
            _ if row.pending => Self::Waiting,
            RowQuality::Waiting(_) => Self::Waiting,
            RowQuality::NoData(_) => Self::NoData,
            RowQuality::Server(q) if q.waiting_for_initial_data(protocol) => Self::Waiting,
            RowQuality::Server(q) => match q.kind {
                QualityKind::Good => return self == Self::All,
                QualityKind::Uncertain => Self::Uncertain,
                QualityKind::Bad => Self::Bad,
            },
        };
        matches!(self, Self::All | Self::Issues) || self == class
    }
}

impl App {
    pub fn watch_filter(&self) -> WatchFilter {
        self.watch_filter
    }

    pub fn set_watch_filter(&mut self, filter: WatchFilter) {
        if self.watch_filter != filter {
            self.watch_filter = filter;
            self.filter_dirty = true;
            *self.visible_cache.get_mut() = None;
            self.sync_table_view();
        }
    }

    /// Keep the structural row index and the table projection independent.
    pub(super) fn quality_changed(&mut self, session: SessionId) {
        if self.watch_filter != WatchFilter::All
            && self.active_session.is_none_or(|id| id == session)
        {
            self.filter_dirty = true;
            *self.visible_cache.get_mut() = None;
        }
    }

    pub fn row_shown(&self, row: &Row) -> bool {
        self.active_session
            .is_none_or(|session| row.session == session)
            && (self.watch_filter == WatchFilter::All
                || self
                    .session_protocol(row.session)
                    .is_some_and(|protocol| self.watch_filter.matches(row, protocol)))
    }

    /// Positions in `rows` of the rows the table shows, in table order.
    pub fn visible_row_positions(&self) -> std::rc::Rc<Vec<usize>> {
        if let Some((revision, session, visible)) = &*self.visible_cache.borrow() {
            if *revision == self.rows_revision && *session == self.active_session {
                return visible.clone();
            }
        }
        let visible: std::rc::Rc<Vec<usize>> = std::rc::Rc::new(
            self.rows
                .iter()
                .enumerate()
                .filter(|(_, row)| self.row_shown(row))
                .map(|(position, _)| position)
                .collect(),
        );
        *self.visible_cache.borrow_mut() =
            Some((self.rows_revision, self.active_session, visible.clone()));
        visible
    }

    /// The projection is ordered by physical position, even when a filter
    /// leaves gaps. Reuse the item index instead of scanning Watch on each key.
    pub(crate) fn visible_row_index(&mut self, key: ItemKey) -> Option<usize> {
        let position = self.row_position(key)?;
        self.visible_row_positions().binary_search(&position).ok()
    }

    /// Number of rows the table shows.
    pub fn visible_row_count(&self) -> usize {
        self.visible_row_positions().len()
    }

    /// Reconcile against stable keys after a tab switch or a change to the
    /// filtered projection. A partial selection is retired as a group rather
    /// than silently turning a multi-tag command into a different operation.
    pub fn sync_table_view(&mut self) {
        let switched = self.table_view_session != self.active_session;
        if !switched && !self.filter_dirty {
            return;
        }
        self.filter_dirty = false;
        self.table_view_session = self.active_session;
        self.table_additive_base = None;
        if switched {
            self.table_focus = None;
            self.table_anchor = None;
            self.table_focus_key = None;
            self.table_anchor_key = None;
        }
        if self.selected_rows.is_empty()
            && self.table_focus.is_none()
            && self.table_anchor.is_none()
        {
            return;
        }
        let visible = self.visible_row_positions();
        let mut count = 0;
        let mut focus = None;
        let mut anchor = None;
        for (index, &pos) in visible.iter().enumerate() {
            let Some(row) = self.rows.get(pos) else {
                continue;
            };
            if self.selected_rows.contains(&row.key) {
                count += 1;
            }
            if self.table_focus.is_some() && self.table_focus_key == Some(row.key) {
                focus = Some(index);
            }
            if self.table_anchor.is_some() && self.table_anchor_key == Some(row.key) {
                anchor = Some(index);
            }
        }
        if count != self.selected_rows.len() {
            self.selected_rows.clear();
            focus = None;
            anchor = None;
        }
        self.table_focus = focus;
        self.table_anchor = anchor;
        if focus.is_none() {
            self.table_focus_key = None;
        }
        if anchor.is_none() {
            self.table_anchor_key = None;
        }
    }

    /// Switch to the next (`forward`) or previous visible session tab.
    pub fn cycle_session(&mut self, forward: bool) {
        let visible: Vec<SessionId> = self
            .sessions
            .iter()
            .filter(|s| s.visible)
            .map(|s| s.id)
            .collect();
        if visible.is_empty() {
            return;
        }
        let current = self
            .active_session
            .and_then(|id| visible.iter().position(|v| *v == id));
        let next = match current {
            None => 0,
            Some(index) if forward => (index + 1) % visible.len(),
            Some(index) => (index + visible.len() - 1) % visible.len(),
        };
        if let Some(id) = visible.get(next) {
            self.active_session = Some(*id);
            self.selected_tree = None;
            self.tree_focus = None;
        }
    }

    /// Give the keyboard to the signal table: focus the first selected visible
    /// row, else the first row. Returns false when the table is empty.
    pub fn focus_table(&mut self) -> bool {
        let visible = self.visible_row_positions();
        if visible.is_empty() {
            return false;
        }
        let selected = visible.iter().position(|p| {
            self.rows
                .get(*p)
                .is_some_and(|row| self.selected_rows.contains(&row.key))
        });
        match selected {
            Some(index) => {
                self.table_focus = Some(index);
                self.table_focus_key = self.row_key(index);
                self.table_anchor = Some(index);
                self.table_anchor_key = self.row_key(index);
            }
            None => self.select_only(0),
        }
        self.tree_focused = false;
        true
    }

    /// Give the keyboard to the tag tree of the active session: its selected
    /// node, else its first visible node. Returns false without a tree.
    pub fn focus_tree(&mut self) -> bool {
        let Some(session) = self.active_session else {
            return false;
        };
        let Some(view) = self.session(session) else {
            return false;
        };
        let target = match self.selected_tree {
            Some((sid, id)) if sid == session && view.tree.iter().any(|t| t.id == id) => Some(id),
            // The first node is a root, and roots are always visible.
            _ => view.tree.first().map(|t| t.id),
        };
        match target {
            Some(id) => {
                self.set_tree_focus(session, id);
                true
            }
            None => false,
        }
    }
}

/// UI4: how long a changed value stays lit in the table.
pub const CHANGE_FLASH: std::time::Duration = std::time::Duration::from_secs(1);

impl Row {
    /// UI4: whether `new` is a real change of the value this row shows. The
    /// first value of a row (still pending, a placeholder quality or no value
    /// yet) is not a change, nor is the same value arriving again (two NaN are
    /// the same value too).
    pub fn is_value_change(&self, new: &Value) -> bool {
        if self.pending
            || matches!(self.quality, RowQuality::NoData(_) | RowQuality::Waiting(_))
            || self.value == Value::Empty
        {
            return false;
        }
        match (&self.value, new) {
            (Value::F64(old), Value::F64(new)) => old != new && !(old.is_nan() && new.is_nan()),
            (old, new) => old != new,
        }
    }

    /// UI4: how lit the value cell is `now`: 1.0 right after a change, fading
    /// out to 0.0 over [`CHANGE_FLASH`]; 0.0 for a row that never changed.
    pub fn change_flash(&self, now: std::time::Instant) -> f32 {
        let Some(at) = self.changed_at else {
            return 0.0;
        };
        let t = now.saturating_duration_since(at).as_secs_f32() / CHANGE_FLASH.as_secs_f32();
        if t >= 1.0 {
            0.0
        } else {
            let left = 1.0 - t.max(0.0);
            left * left
        }
    }
}

/// One line of the signal table (V3): a signal row, or a field / element of
/// an expanded structured or array value under it.
#[derive(Clone, Debug, PartialEq)]
pub enum TableLine {
    Row {
        /// Position in the visible list (selection and keyboard use it).
        index: usize,
        /// Position in `rows`.
        position: usize,
    },
    Field {
        /// Visible index of the row this field belongs to.
        index: usize,
        key: ItemKey,
        /// Field indices from the row value down to this field.
        path: Vec<u32>,
        /// 1 for a direct field of the row value.
        depth: usize,
        name: String,
        value_text: String,
        /// Structure type name of a nested structure, else empty.
        type_text: String,
        expandable: bool,
        expanded: bool,
        /// UI5: a number: shown monospace and right-aligned.
        numeric: bool,
    },
}

/// UI5: whether a value is a number (right-aligned, monospace in the table).
pub fn is_numeric_value(value: &Value) -> bool {
    matches!(value, Value::I64(_) | Value::U64(_) | Value::F64(_))
}

/// At most this many field lines are built per frame; a huge array never
/// stalls the table.
pub const MAX_FIELD_LINES: usize = 10_000;

impl App {
    /// Identifies the current row-key projection, including same-length
    /// replacements. Materialize before the UI reads the revision: a filter
    /// can change the visible set without touching the physical rows.
    pub(crate) fn table_keys_revision(&self) -> u64 {
        self.table_lines(&self.visible_row_positions());
        self.table_keys_revision.get()
    }

    /// The table's lines for the visible rows, with the expanded values
    /// unfolded under their rows.
    pub fn table_lines(&self, visible: &std::rc::Rc<Vec<usize>>) -> std::rc::Rc<Vec<TableLine>> {
        if let Some((cached_visible, revision, lines)) = &*self.table_cache.borrow() {
            if *revision == self.detail_revision && std::rc::Rc::ptr_eq(cached_visible, visible) {
                return lines.clone();
            }
        }
        let mut lines = Vec::with_capacity(visible.len());
        let mut budget = MAX_FIELD_LINES;
        for (index, position) in visible.iter().enumerate() {
            lines.push(TableLine::Row {
                index,
                position: *position,
            });
            let Some(row) = self.rows.get(*position) else {
                continue;
            };
            if row.value.is_expandable() && self.expanded_values.contains(&(row.key, Vec::new())) {
                self.push_fields(&mut lines, &mut budget, index, row.key, &row.value, &[], 1);
            }
        }
        let lines = std::rc::Rc::new(lines);
        self.table_keys_revision
            .set(self.table_keys_revision.get().wrapping_add(1));
        *self.table_cache.borrow_mut() =
            Some((visible.clone(), self.detail_revision, lines.clone()));
        lines
    }

    #[allow(clippy::too_many_arguments)]
    fn push_fields(
        &self,
        lines: &mut Vec<TableLine>,
        budget: &mut usize,
        index: usize,
        key: ItemKey,
        value: &Value,
        path: &[u32],
        depth: usize,
    ) {
        for child in 0..value.child_count() {
            if *budget == 0 {
                return;
            }
            let Some((name, field)) = value.child(child) else {
                break;
            };
            *budget -= 1;
            let mut child_path = path.to_vec();
            child_path.push(u32::try_from(child).unwrap_or(u32::MAX));
            let expandable = field.is_expandable();
            let expanded = expandable && self.expanded_values.contains(&(key, child_path.clone()));
            let type_text = match field {
                Value::Struct { type_name, .. } => type_name.clone(),
                _ => String::new(),
            };
            lines.push(TableLine::Field {
                index,
                key,
                path: child_path.clone(),
                depth,
                name: name.into_owned(),
                value_text: field.to_string(),
                type_text,
                expandable,
                expanded,
                numeric: is_numeric_value(field),
            });
            if expanded {
                self.push_fields(lines, budget, index, key, field, &child_path, depth + 1);
            }
        }
    }

    /// Expand / collapse one structured value node of a row.
    pub fn toggle_value(&mut self, key: ItemKey, path: Vec<u32>) {
        self.detail_revision = self.detail_revision.wrapping_add(1);
        let entry = (key, path);
        if !self.expanded_values.remove(&entry) {
            self.expanded_values.insert(entry);
        }
    }

    /// Keyboard → on the focused row: the first press opens the value, the
    /// next one opens every nested level.
    pub fn expand_focused_value(&mut self) {
        let Some(key) = self.table_focus.and_then(|i| self.row_key(i)) else {
            return;
        };
        let Some(value) = self.rows.iter().find(|r| r.key == key).map(|r| &r.value) else {
            return;
        };
        if !value.is_expandable() {
            return;
        }
        self.detail_revision = self.detail_revision.wrapping_add(1);
        if self.expanded_values.insert((key, Vec::new())) {
            return;
        }
        let mut budget = MAX_FIELD_LINES;
        let mut stack: Vec<(Vec<u32>, &Value)> = vec![(Vec::new(), value)];
        while let Some((path, node)) = stack.pop() {
            for child in 0..node.child_count() {
                if budget == 0 {
                    return;
                }
                let Some((_, field)) = node.child(child) else {
                    break;
                };
                budget -= 1;
                if field.is_expandable() {
                    let mut child_path = path.clone();
                    child_path.push(u32::try_from(child).unwrap_or(u32::MAX));
                    self.expanded_values.insert((key, child_path.clone()));
                    stack.push((child_path, field));
                }
            }
        }
    }

    /// Keyboard ← on the focused row: close its value with every level.
    pub fn collapse_focused_value(&mut self) {
        let Some(key) = self.table_focus.and_then(|i| self.row_key(i)) else {
            return;
        };
        self.detail_revision = self.detail_revision.wrapping_add(1);
        self.expanded_values.retain(|(k, _)| *k != key);
    }
}

#[cfg(all(test, feature = "test-support"))]
mod filter_tests {
    use super::*;
    use crate::bff::model::{DataValue, EventKind};
    use std::rc::Rc;

    #[test]
    fn stable_table_keys_survive_redraw_but_not_same_length_replacements() {
        let mut app = App::new_test();
        let a = SessionId::FIRST;
        let b = SessionId::new(2).unwrap();
        app.seed_session(a, EndpointSpec::da("", "First"));
        app.seed_row(a, "Tag", "Tag", Value::I64(1));
        app.seed_session(b, EndpointSpec::da("", "Second"));
        let key = app.seed_row(b, "Tag", "Tag", Value::Array(vec![Value::I64(2)]));
        let initial = app.table_keys_revision();
        assert_eq!(initial, app.table_keys_revision());
        app.toggle_value(key, vec![]);
        assert_ne!(initial, app.table_keys_revision());
        app.toggle_value(key, vec![]);
        let collapsed = app.table_keys_revision();
        app.active_session = Some(a);
        assert_ne!(collapsed, app.table_keys_revision());
        assert_eq!(app.visible_row_count(), 1);
    }

    #[test]
    fn quality_changes_move_rows_without_retargeting_a_group() {
        let sid = SessionId::FIRST;
        let mut app = App::new_test();
        app.seed_session(sid, EndpointSpec::da("", "Quality.Test"));
        let a = app.seed_row(sid, "A", "A", Value::I64(10));
        let b = app.seed_row(sid, "B", "B", Value::I64(11));
        let c = app.seed_row(sid, "C", "C", Value::I64(12));
        app.sync_table_view();
        let update = |app: &mut App, key, code| {
            app.on_event_for_test_at(
                sid,
                EventKind::Values {
                    values: vec![(
                        key,
                        DataValue {
                            value: Value::I64(13),
                            quality: Quality::from_da(code),
                            timestamp: None,
                            times: Default::default(),
                            reason: None,
                        },
                    )],
                },
            )
        };
        update(&mut app, a, 0xAB23);
        update(&mut app, b, 0x40);
        update(&mut app, c, 0x18);
        let mut revision = app.table_keys_revision();
        for (filter, key) in [
            (WatchFilter::Waiting, a),
            (WatchFilter::Uncertain, b),
            (WatchFilter::Bad, c),
        ] {
            app.set_watch_filter(filter);
            assert_eq!(app.visible_row_count(), 1);
            assert_ne!(revision, app.table_keys_revision());
            revision = app.table_keys_revision();
            assert_eq!(app.row_key(0), Some(key));
        }
        app.set_watch_filter(WatchFilter::Issues);
        app.select_all_rows();
        assert_eq!(app.selected_rows.len(), 3);
        let before = app.visible_row_positions();
        update(&mut app, b, 0x44);
        assert!(Rc::ptr_eq(&before, &app.visible_row_positions()));
        update(&mut app, b, 0xc0);
        // Even before the next Rune sync, a partially hidden selection cannot
        // be copied as a different group.
        assert_eq!(app.copy_selected_rows(), None);
        assert_eq!(app.visible_row_index(a), Some(0));
        assert_eq!(app.visible_row_index(b), None);
        assert_eq!(app.visible_row_index(c), Some(1));
        assert_eq!(app.row_key(1), Some(c));
        assert_eq!(app.row_key(2), None);
        app.sync_table_view();
        assert_eq!(app.visible_row_count(), 2);
        assert!(app.selected_rows.is_empty());
        app.select_all_rows();
        assert_eq!(app.selected_rows, [a, c].into());
        assert_eq!(app.copy_selected_rows().as_deref(), Some("A\t13\nC\t13"));
        app.set_watch_filter(WatchFilter::All);
        assert_eq!(app.selected_rows, [a, c].into());
        app.rows_mut_for_test()[0].quality = RowQuality::Error("local".into());
        app.rows_mut_for_test()[1].quality = RowQuality::NoData("none".into());
        app.set_watch_filter(WatchFilter::NoData);
        assert_eq!(app.row_key(0), Some(b));
        app.set_watch_filter(WatchFilter::LocalError);
        assert_eq!(app.row_key(0), Some(a));
        assert_eq!(app.rows().len(), 3);
    }
}
