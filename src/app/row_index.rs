//! Lookup index over `App::rows` (A4).
//!
//! UA subscriptions deliver one `Values` event per data change and a table can
//! hold thousands of rows, so `rows.iter().find(|r| r.key == key)` per value is
//! O(N^2) overall. The index maps `ItemKey -> position` and
//! `(session, item_id) -> first key` for idempotent batch additions.
//!
//! Structural changes invalidate this index explicitly.

use super::*;
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct RowIndex {
    positions: HashMap<ItemKey, usize>,
    // The index owns an immutable ID, so no String capacity is needed.
    items: HashMap<SessionId, HashMap<Box<str>, ItemKey>>,
    /// `rows.len()` the index was built (or incrementally kept) for.
    built_for: Option<u64>,
}

impl RowIndex {
    pub(super) fn invalidate(&mut self) {
        self.built_for = None;
    }
}

impl App {
    fn rebuild_row_index(&mut self) {
        let index = &mut self.row_index;
        index.positions.clear();
        index.items.clear();
        index.positions.reserve(self.rows.len());
        for (position, row) in self.rows.iter().enumerate() {
            index.positions.insert(row.key, position);
            index
                .items
                .entry(row.session)
                .or_default()
                .entry(row.item_id.as_str().into())
                .or_insert(row.key);
        }
        index.built_for = Some(self.rows_revision);
    }

    fn ensure_row_index(&mut self) {
        if self.row_index.built_for != Some(self.rows_revision) {
            self.rebuild_row_index();
        }
    }

    /// Read-only views cannot rebuild the index. Never trust a position
    /// after a removal or reorder without checking the original identity.
    pub(crate) fn row_by_key(&self, key: ItemKey) -> Option<&Row> {
        self.row_index
            .positions
            .get(&key)
            .and_then(|&position| self.rows.get(position))
            .filter(|row| row.key == key)
            .or_else(|| self.rows.iter().find(|row| row.key == key))
    }

    /// Position of the row with `key` in `rows`.
    pub(super) fn row_position(&mut self, key: ItemKey) -> Option<usize> {
        self.ensure_row_index();
        let position = self.row_index.positions.get(&key).copied()?;
        if self.rows.get(position).is_some_and(|row| row.key == key) {
            return Some(position);
        }
        // `rows` was reordered behind our back: rebuild once and retry.
        self.rebuild_row_index();
        self.row_index.positions.get(&key).copied()
    }

    /// Whether `session` already has a row for `item_id`.
    pub(super) fn has_row_for_item(&mut self, session: SessionId, item_id: &str) -> bool {
        self.key_for_item(session, item_id).is_some()
    }

    pub(super) fn key_for_item(&mut self, session: SessionId, item_id: &str) -> Option<ItemKey> {
        self.ensure_row_index();
        self.row_index.items.get(&session)?.get(item_id).copied()
    }

    /// Append a row and keep the index current without a rebuild.
    pub(super) fn push_row(&mut self, row: Row) {
        self.ensure_row_index();
        let kept = self.row_index.built_for == Some(self.rows_revision);
        let position = self.rows.len();
        if kept {
            self.row_index.positions.insert(row.key, position);
            self.row_index
                .items
                .entry(row.session)
                .or_default()
                .entry(row.item_id.as_str().into())
                .or_insert(row.key);
        }
        self.rows.push(row);
        self.rows_revision = self.rows_revision.wrapping_add(1);
        *self.visible_cache.borrow_mut() = None;
        self.row_index.built_for = if kept { Some(self.rows_revision) } else { None };
    }

    /// Remove all rows whose key is in `keys` (one pass, one rebuild later).
    pub(super) fn remove_rows(&mut self, keys: &HashSet<ItemKey>) {
        if keys.is_empty() {
            return;
        }
        self.properties.remove(keys);
        self.rows.retain(|row| !keys.contains(&row.key));
        self.rows_changed();
    }
}
