use super::*;
use crate::bff::model::{
    CommandKind, ItemKey, ItemSpec, Protocol, SessionId, Value, VarType, WriteRequest,
};
use crate::i18n::{Tr, fmt, tr};
use chrono::{DateTime, Local, NaiveDateTime, TimeZone, Utc};

// Bound the copies constructed by the manual write dialog before parsing.
const MAX_WRITE_TEXT_BYTES: usize = opclook_contract::actions::ACTION_MAX_BYTES;
const MAX_WRITE_BATCH_BYTES: usize = 16 * 1024 * 1024;

fn write_input_fits(text_bytes: usize, request_count: usize) -> bool {
    text_bytes <= MAX_WRITE_TEXT_BYTES
        && text_bytes
            .checked_add(std::mem::size_of::<WriteRequest>())
            .and_then(|per_request| per_request.checked_mul(request_count))
            .is_some_and(|total| total <= MAX_WRITE_BATCH_BYTES)
}

impl Row {
    pub(crate) fn registration_guard(&self) -> Option<Tr> {
        if self.da_unknown {
            Some(Tr::DaUncertain)
        } else if self.removing {
            Some(Tr::DaRemoving)
        } else if self.pending {
            Some(Tr::WaitingValue)
        } else {
            None
        }
    }

    /// Manual refresh is allowed during pause. DA bit 0 is OPC_READABLE.
    pub(crate) fn refresh_guard(&self, protocol: Protocol) -> Option<Tr> {
        self.registration_guard().or_else(|| {
            (protocol == Protocol::OpcDa && self.da_access_rights.is_none_or(|mask| mask & 1 == 0))
                .then_some(Tr::InspectNoAccess)
        })
    }

    /// DA bit 1 is OPC_WRITEABLE. Keep the server mask and the model's
    /// normalized permission in agreement before acting on a saved selection.
    pub(crate) fn write_guard(&self) -> Option<Tr> {
        if let Some(reason) = self.registration_guard() {
            return Some(reason);
        }
        if !self.ua_access_known {
            return Some(Tr::UaAccessUnknown);
        }
        (!self.writable || self.da_access_rights.is_some_and(|mask| mask & 2 == 0))
            .then_some(Tr::ReadOnly)
    }

    /// Two branches can expose the same short name, such as Pump1/Run
    /// and Pump2/Run. A keyboard user cannot rely on the hover tooltip.
    pub(crate) fn write_target(&self) -> std::borrow::Cow<'_, str> {
        if self.display_name == self.item_id {
            self.display_name.as_str().into()
        } else {
            format!("{} ({})", self.display_name, self.item_id).into()
        }
    }
}

impl App {
    pub fn add_items(&mut self, session: SessionId, items: Vec<(String, String)>) -> bool {
        let Some(view) = self.session(session) else {
            return false;
        };
        let protocol = view.protocol();
        let server_label = view.endpoint().display_name();
        let original_len = self.rows.len();
        let mut specs = Vec::new();
        let mut added = 0usize;
        let mut existing = 0usize;
        let mut exhausted = false;
        for (item_id, display_name) in items {
            if item_id.trim().is_empty() {
                continue;
            }
            // Index lookup (A4): a CSV import or an add-children job calls this
            // once per item, so a scan of all rows would be O(N^2).
            if self.has_row_for_item(session, &item_id) {
                existing = existing.saturating_add(1);
                continue;
            }
            let Some(key) = self.next_key else {
                exhausted = true;
                let message = tr(self.lang(), Tr::ItemIdsExhausted).to_string();
                self.status.clone_from(&message);
                self.journal.error(message);
                break;
            };
            self.next_key = key.successor();
            let display_name = if display_name.trim().is_empty() {
                item_id.clone()
            } else {
                display_name
            };
            self.push_row(Row {
                key,
                session,
                item_id: item_id.clone(),
                display_name,
                server_label: server_label.clone(),
                data_type: None,
                canonical_vt: None,
                da_access_rights: None,
                da_unknown: false,
                removing: false,
                paused: false,
                pause_pending: false,
                da_awaiting_sample: false,
                write_type: None,
                writable: false,
                ua_access_known: true,
                ua_type_id: None,
                value: Value::Empty,
                quality: RowQuality::NoData(tr(self.lang(), Tr::NoData).to_string()),
                timestamp: None,
                times: Default::default(),
                time_selection: Default::default(),
                last_read: None,
                description: String::new(),
                pending: true,
                pending_push: None,
                poll_only: false,
                changed_at: None,
                value_text_cache: Default::default(),
                timestamp_text_cache: Default::default(),
            });
            specs.push(ItemSpec {
                ua_revision: 0,
                ua_expected: None,
                key,
                item_id,
            });
            added += 1;
        }
        if specs.is_empty() {
            if existing != 0 {
                self.journal
                    .info_l(Tr::RegistrationSent, &[&existing, &existing, &0]);
            } else if !exhausted {
                self.journal.info_l(Tr::AddFailedEmpty, &[]);
            }
            return false;
        }
        let keys: Vec<ItemKey> = specs.iter().map(|spec| spec.key).collect();
        if self
            .send_with(
                session,
                protocol,
                CommandKind::AddItems { items: specs },
                PendingCtx::AddKeys(keys),
            )
            .is_some()
        {
            self.journal.info_l(
                Tr::RegistrationSent,
                &[&added.saturating_add(existing), &existing, &added],
            );
            true
        } else {
            // This command has not left the GUI. Only the newly appended
            // suffix needs rollback, with no second list of item keys.
            self.rows.truncate(original_len);
            self.rows_changed();
            false
        }
    }

    pub(super) fn register_rows(&mut self, session: SessionId) {
        self.properties.clear_session(session);
        let Some(view) = self.session(session) else {
            return;
        };
        let protocol = view.protocol();
        let mut specs = self
            .engine
            .session(session)
            .filter(|_| protocol == Protocol::OpcUa)
            .map(|runtime| runtime.ua_restore_items())
            .unwrap_or_default();
        let initial = specs.is_empty();
        for row in self.rows.iter_mut().filter(|r| r.session == session) {
            row.pending = true;
            row.da_unknown = false;
            row.removing = false;
            row.pause_pending = false;
            row.da_awaiting_sample = protocol == Protocol::OpcDa;
            row.da_access_rights = None;
            if protocol == Protocol::OpcDa {
                row.writable = false;
                row.canonical_vt = None;
            }
            if protocol == Protocol::OpcUa {
                row.writable = false;
                row.ua_access_known = false;
                row.ua_type_id = None;
                row.write_type = None;
            }
            row.pending_push = None;
            row.last_read = None;
            row.times = Default::default();
            row.time_selection = Default::default();
            // The new session decides again which items it can push (P1).
            row.poll_only = false;
            if initial {
                specs.push(ItemSpec {
                    ua_revision: 0,
                    ua_expected: None,
                    key: row.key,
                    item_id: row.item_id.clone(),
                });
            }
        }
        if !specs.is_empty() {
            let keys: Vec<ItemKey> = specs.iter().map(|spec| spec.key).collect();
            if self
                .send_with(
                    session,
                    protocol,
                    CommandKind::AddItems { items: specs },
                    PendingCtx::AddKeys(keys),
                )
                .is_none()
            {
                for row in self.rows.iter_mut().filter(|row| row.session == session) {
                    row.pending = false;
                    row.pending_push = None;
                }
            }
        }
    }

    /// Share the Engine's read permit and freshness rules with scheduled
    /// acquisition. A repeated click coalesces into the same pending demand.
    pub fn refresh_selected_values(&mut self) {
        use opclook_engine::DemandError;
        let Some(id) = self.active_session else {
            return;
        };
        let Some(protocol) = self.session_protocol(id) else {
            return;
        };
        self.sync_table_view();
        if self.selected_rows.is_empty() {
            return;
        }
        // Check the whole selection before enqueueing any demand. F5,
        // the toolbar and the context menu all enter here.
        let mut count = 0usize;
        for &position in self.visible_row_positions().iter() {
            let Some(row) = self
                .rows
                .get(position)
                .filter(|r| self.selected_rows.contains(&r.key))
            else {
                continue;
            };
            if let Some(reason) = row.refresh_guard(protocol) {
                self.journal.error_l(reason, &[]);
                self.status = tr(self.lang(), reason).to_owned();
                return;
            }
            count += 1;
            if count == self.selected_rows.len() {
                break;
            }
        }
        if count != self.selected_rows.len() {
            return;
        }
        let mut failure = None;
        for key in &self.selected_rows {
            if let Err(reason) = self.engine.request_refresh(id, *key) {
                failure = Some(match reason {
                    DemandError::SessionUnavailable => Tr::ActionSessionNotConnected,
                    DemandError::ItemNotRegistered => Tr::InvalidItemHandle,
                    DemandError::UnsupportedFreshness => Tr::AcquisitionUnsupported,
                });
            }
        }
        if let Some(reason) = failure {
            self.journal.error_l(reason, &[]);
            self.status = tr(self.lang(), reason).to_owned();
        }
    }

    pub fn remove_selected_rows(&mut self) {
        self.sync_table_view();
        if self.selected_rows.is_empty() {
            return;
        }
        let mut by_session: Vec<(SessionId, Protocol, Vec<ItemKey>)> = Vec::new();
        for row in self
            .rows
            .iter()
            .filter(|r| self.selected_rows.contains(&r.key))
        {
            if !self.row_shown(row) {
                return;
            }
            if let Some(view) = self.sessions.iter().find(|s| s.id == row.session) {
                if let Some(entry) = by_session.iter_mut().find(|e| e.0 == row.session) {
                    entry.2.push(row.key);
                } else {
                    by_session.push((row.session, view.protocol(), vec![row.key]));
                }
            }
        }
        let mut removed = std::collections::HashSet::new();
        for (session, protocol, keys) in by_session {
            if protocol == Protocol::OpcDa {
                self.remove_da(session, keys, &mut removed);
                continue;
            }
            if self
                .send(
                    session,
                    protocol,
                    CommandKind::RemoveItems { keys: keys.clone() },
                )
                .is_some()
            {
                removed.extend(keys);
            }
        }
        let count = removed.len();
        self.remove_rows(&removed);
        self.selected_rows.retain(|key| !removed.contains(key));
        self.table_focus = None;
        self.table_anchor = None;
        if count > 0 {
            self.journal
                .info_l(Tr::RemovedSignals, &[&count.to_string()]);
        }
    }
}

impl App {
    pub fn open_write_dialog(&mut self, keys: Vec<ItemKey>) {
        let mut keys: Vec<ItemKey> = if keys.is_empty() {
            self.sync_table_view();
            self.selected_rows.iter().copied().collect()
        } else {
            keys
        };
        // A HashSet has no review order. Keep the same stable keys for the
        // editor, the confirmation and the actual requests.
        keys.sort_unstable();
        keys.dedup();
        let Some(&first) = keys.first() else {
            return;
        };
        let first = self.row_position(first);
        let mut mixed = false;
        let same_server = keys.iter().try_for_each(|&key| {
            let pos = self.row_position(key).ok_or(Tr::InvalidItemHandle)?;
            let row = self.rows.get(pos).ok_or(Tr::InvalidItemHandle)?;
            let initial = first
                .and_then(|i| self.rows.get(i))
                .ok_or(Tr::InvalidItemHandle)?;
            if row.session != initial.session {
                return Err(Tr::SameServerMsg);
            }
            mixed |= row.key != initial.key && row.value != initial.value;
            Ok(())
        });
        if let Err(reason) = same_server {
            let lang = self.lang();
            self.dialogs.message = Some(MessageDialog {
                title: tr(lang, Tr::ChangeValueTitle).to_string(),
                text: tr(lang, reason).to_string(),
                details: String::new(),
            });
            return;
        }
        let Some(first) = first.and_then(|pos| self.rows.get(pos)) else {
            return;
        };
        let first_session = first.session;
        // Even initially equal samples can diverge while the editor is open.
        // Never turn a display value into an implicit command for a group.
        let first_text = if keys.len() > 1 {
            String::new()
        } else {
            first.value.to_string()
        };
        self.dialogs.write.epoch = self.engine.connection_id(first_session);
        self.dialogs.write.context_generation = self
            .session(first_session)
            .and_then(|v| v.context_generation);
        self.dialogs.write.keys = keys;
        self.dialogs.write.mixed = mixed;
        self.dialogs.write.review_start = 0;
        self.dialogs.write.text = first_text;
        self.dialogs.write.type_index = 0;
        self.dialogs.write.error = None;
        self.dialogs.write.focus_pending = true;
        self.dialogs.write.open = true;
    }

    pub fn apply_write(&mut self) {
        if !self.dialogs.write.open
            || self.dialogs.confirm.is_some()
            || self.dialogs.write.keys.is_empty()
            || self.dialogs.write.needs_explicit_value()
        {
            return;
        }
        if !write_input_fits(self.dialogs.write.text.len(), self.dialogs.write.keys.len()) {
            const MIB: usize = 1024 * 1024;
            self.dialogs.write.error = Some(fmt(
                self.lang(),
                Tr::WriteInputTooLarge,
                &[
                    &(MAX_WRITE_TEXT_BYTES / MIB),
                    &(MAX_WRITE_BATCH_BYTES / MIB),
                ],
            ));
            self.dialogs.write.focus_pending = true;
            return;
        }
        let Some(first_row) = self
            .dialogs
            .write
            .keys
            .first()
            .and_then(|key| self.row_by_key(*key))
        else {
            self.dialogs.write.error = Some(tr(self.lang(), Tr::InvalidItemHandle).to_owned());
            return;
        };
        // BEGIN P4 form epoch guard
        if self.dialogs.write.context_generation.is_none()
            || self.dialogs.write.context_generation
                != self
                    .session(first_row.session)
                    .and_then(|v| v.context_generation)
            || self.dialogs.write.epoch.is_none()
            || self.dialogs.write.epoch != self.engine.connection_id(first_row.session)
        {
            self.dialogs.write.error = Some(tr(self.lang(), Tr::PaletteWriteStale).to_string());
            return;
        }
        // END P4 form epoch guard
        let session = first_row.session;
        let first_name = first_row.write_target().into_owned();
        let keys = self.dialogs.write.keys.clone();
        let request_list = match self.build_write_requests(session, &keys) {
            Ok(requests) => requests,
            Err(message) => {
                self.dialogs.write.error = Some(message);
                // Select the rejected text again so the next keystroke
                // replaces it (K3).
                self.dialogs.write.focus_pending = true;
                return;
            }
        };
        if request_list.requests.is_empty() {
            return;
        }
        if let Some(reason) = self.write_unavailable(request_list.session, request_list.protocol) {
            self.dialogs.write.error = Some(tr(self.lang(), reason).to_string());
            self.journal.error_l(reason, &[]);
            self.status = tr(self.lang(), reason).to_string();
            return;
        }
        // With confirm_write enabled, keep the dialog open and ask explicitly,
        // mirroring the original message before the write is sent.
        if self.settings.view.options.confirm_write {
            let value_text = &self.dialogs.write.text;
            let lang = self.lang();
            let text = if keys.len() == 1 {
                fmt(lang, Tr::ConfirmWriteOne, &[&first_name, value_text])
            } else {
                fmt(lang, Tr::ConfirmWriteMany, &[&keys.len(), value_text])
            };
            self.dialogs.write.review_start = 0;
            self.dialogs.confirm = Some(ConfirmRequest {
                title: tr(lang, Tr::ConfirmWriteTitle).to_string(),
                text,
                action: ConfirmAction::Write(request_list),
                focus_pending: true,
            });
            return;
        }
        self.dialogs.write.open = false;
        self.perform_write(request_list);
    }

    /// Resolve the complete target set in request order. The user must never
    /// authorize a smaller set because a row disappeared during editing.
    fn write_positions(
        &mut self,
        session: SessionId,
        keys: impl Iterator<Item = ItemKey>,
    ) -> Result<Vec<usize>, String> {
        let lang = self.lang();
        keys.map(|key| {
            let pos = self
                .row_position(key)
                .ok_or_else(|| tr(lang, Tr::InvalidItemHandle).to_owned())?;
            let row = &self.rows[pos];
            if row.session != session {
                return Err(tr(lang, Tr::SameServerMsg).to_owned());
            }
            if !self.row_shown(row) {
                return Err(tr(lang, Tr::PaletteWriteStale).to_owned());
            }
            if let Some(reason) = row.write_guard() {
                return Err(if reason == Tr::ReadOnly {
                    fmt(lang, Tr::NotWritable, &[&row.display_name])
                } else {
                    tr(lang, reason).to_owned()
                });
            }
            if self
                .engine
                .session(session)
                .is_some_and(|view| view.ua_write_blocked(key))
            {
                return Err(tr(lang, Tr::StaleData).to_owned());
            }
            Ok(pos)
        })
        .collect()
    }

    fn build_write_requests(
        &mut self,
        session: SessionId,
        keys: &[ItemKey],
    ) -> Result<PendingWrites, String> {
        let Some(view) = self.session(session) else {
            return Err(tr(self.lang(), Tr::NoConnection).to_owned());
        };
        let protocol = view.protocol();
        let choices = write_type_choices(protocol);
        let choice = choices
            .get(self.dialogs.write.type_index)
            .copied()
            .unwrap_or(choices[0]);

        let positions = self.write_positions(session, keys.iter().copied())?;
        let mut requests = Vec::with_capacity(positions.len());
        for pos in positions {
            let row = &self.rows[pos];
            let value = parse_value(
                &self.dialogs.write.text,
                choice.kind,
                row.canonical_vt,
                row.data_type.as_deref(),
                protocol,
                self.lang(),
            )?;
            let type_hint = match protocol {
                Protocol::OpcDa => choice.vt.or(row.canonical_vt),
                Protocol::OpcUa => None,
            };
            requests.push(WriteRequest {
                ua_revision: 0,
                key: row.key,
                value,
                type_hint,
            });
        }
        Ok(PendingWrites {
            session,
            context_generation: self.dialogs.write.context_generation,
            epoch: self.dialogs.write.epoch,
            protocol,
            requests,
            type_label: choice.label.to_string(),
        })
    }

    /// A confirmation can outlive a permission update or row removal.
    /// Revalidate the snapshot before dispatching any of its requests.
    fn confirm_write(&mut self, pending: PendingWrites) {
        // BEGIN P4 confirmation epoch guard
        if pending.context_generation.is_none()
            || pending.context_generation
                != self
                    .session(pending.session)
                    .and_then(|v| v.context_generation)
            || pending.epoch.is_none()
            || pending.epoch != self.engine.connection_id(pending.session)
        {
            self.dialogs.write.error = Some(tr(self.lang(), Tr::PaletteWriteStale).to_string());
            self.journal.error_l(Tr::PaletteWriteStale, &[]);
            self.status = tr(self.lang(), Tr::PaletteWriteStale).to_string();
            return;
        }
        // END P4 confirmation epoch guard
        if let Some(reason) = self.write_unavailable(pending.session, pending.protocol) {
            self.dialogs.write.error = Some(tr(self.lang(), reason).to_owned());
            self.journal.error_l(reason, &[]);
            self.status = tr(self.lang(), reason).to_owned();
            return;
        }
        if let Err(message) =
            self.write_positions(pending.session, pending.requests.iter().map(|r| r.key))
        {
            self.dialogs.write.error = Some(message);
            return;
        }
        self.perform_write(pending);
    }

    /// The batch has passed preflight. Transport failures after this point
    /// remain per-request outcomes, including partial successes.
    pub(super) fn perform_write(&mut self, pending: PendingWrites) {
        let starting_new_batch = self.write_batch.pending == 0;
        let mut count = 0;
        for request in pending.requests {
            let key = request.key;
            if self
                .send_with(
                    pending.session,
                    pending.protocol,
                    CommandKind::Write { request },
                    PendingCtx::WriteKey(key),
                )
                .is_some()
            {
                self.write_batch.accepted(starting_new_batch && count == 0);
                count += 1;
            }
        }
        if count > 0 {
            self.dialogs.write.open = false;
        }
        let type_label = pending.type_label;
        if count > 0 {
            self.journal
                .info_l(Tr::WriteRequested, &[&count.to_string(), &type_label]);
        }
    }

    /// Execute a queued confirm-dialog action (Yes).
    pub fn confirm_yes(&mut self) {
        let Some(request) = self.dialogs.confirm.take() else {
            return;
        };
        match request.action {
            ConfirmAction::Write(pending) => self.confirm_write(pending),
            ConfirmAction::Disconnect(session) => self.disconnect_session(session),
            ConfirmAction::RemoveSession(session) => self.remove_session(session),
        }
    }

    /// Cancel a confirm-dialog (No). Keeps the write dialog open for edits.
    pub fn confirm_no(&mut self) {
        let was_write = self
            .dialogs
            .confirm
            .take()
            .is_some_and(|request| matches!(request.action, ConfirmAction::Write(_)));
        if was_write && self.dialogs.write.open {
            self.dialogs.write.focus_pending = true;
        }
    }

    /// Ask the user to confirm an action (opens the confirm dialog).
    pub fn request_confirm(&mut self, title: String, text: String, action: ConfirmAction) {
        self.dialogs.confirm = Some(ConfirmRequest {
            title,
            text,
            action,
            focus_pending: true,
        });
    }
}

impl App {
    pub fn selected_rows_for_context(&self, key: ItemKey) -> Vec<ItemKey> {
        if self.selected_rows.contains(&key) {
            self.selected_rows.iter().copied().collect()
        } else {
            vec![key]
        }
    }

    /// Key of the row at `index` in the table's visible list (V1).
    pub fn row_key(&self, index: usize) -> Option<ItemKey> {
        let position = *self.visible_row_positions().get(index)?;
        self.rows.get(position).map(|row| row.key)
    }

    pub fn select_only(&mut self, index: usize) {
        let Some(key) = self.row_key(index) else {
            return;
        };
        self.table_focus = Some(index);
        self.table_additive_base = None;
        self.table_focus_key = Some(key);
        self.table_anchor = Some(index);
        self.table_anchor_key = Some(key);
        self.tree_focus = None;
        self.tree_focused = false;
        self.selected_rows.clear();
        self.selected_rows.insert(key);
    }

    /// Move the keyboard cursor without modifying selection or its anchor.
    pub fn focus_row_only(&mut self, index: usize) {
        let Some(key) = self.row_key(index) else {
            return;
        };
        self.table_focus = Some(index);
        self.table_focus_key = Some(key);
        self.tree_focus = None;
        self.tree_focused = false;
    }

    pub fn select_toggle(&mut self, index: usize) {
        let Some(key) = self.row_key(index) else {
            return;
        };
        self.table_focus = Some(index);
        self.table_additive_base = None;
        self.table_focus_key = Some(key);
        self.table_anchor = Some(index);
        self.table_anchor_key = Some(key);
        self.tree_focus = None;
        self.tree_focused = false;
        if !self.selected_rows.remove(&key) {
            self.selected_rows.insert(key);
        }
    }

    /// Select the visible rows from the anchor to `index` (both in the
    /// visible list), never rows of another tab.
    pub fn select_extend_to(&mut self, index: usize) {
        self.select_extend_to_with_mode(index, false);
    }

    pub fn select_extend_to_with_mode(&mut self, index: usize, additive: bool) {
        let visible = self.visible_row_positions();
        if visible.is_empty() {
            return;
        }
        let index = index.min(visible.len() - 1);
        let anchor = self.table_anchor.unwrap_or(index).min(visible.len() - 1);
        self.table_anchor = Some(anchor);
        self.table_anchor_key = self.row_key(anchor);
        self.table_focus = Some(index);
        self.table_focus_key = self.row_key(index);
        self.tree_focus = None;
        self.tree_focused = false;
        let (lo, hi) = if anchor <= index {
            (anchor, index)
        } else {
            (index, anchor)
        };
        if additive {
            let base = self
                .table_additive_base
                .get_or_insert_with(|| self.selected_rows.clone());
            self.selected_rows = base.clone();
        } else {
            self.table_additive_base = None;
            self.selected_rows.clear();
        }
        for position in visible.get(lo..=hi).unwrap_or_default() {
            if let Some(row) = self.rows.get(*position) {
                self.selected_rows.insert(row.key);
            }
        }
    }

    /// Select every row the table shows. The table keeps the keyboard (its
    /// focus stays on a row), so Delete / Enter / Ctrl+C act right away.
    pub fn select_all_rows(&mut self) {
        self.table_additive_base = None;
        let visible = self.visible_row_positions();
        self.selected_rows.clear();
        if visible.is_empty() {
            return;
        }
        let count = visible.len();
        self.selected_rows.reserve(count);
        self.selected_rows.extend(
            visible
                .iter()
                .filter_map(|&pos| self.rows.get(pos).map(|row| row.key)),
        );
        self.table_focus = Some(self.table_focus.unwrap_or(0).min(count - 1));
        self.table_focus_key = self.table_focus.and_then(|index| self.row_key(index));
        if self.table_anchor.is_none() {
            self.table_anchor = self.table_focus;
            self.table_anchor_key = self.table_focus_key;
        }
        self.tree_focus = None;
        self.tree_focused = false;
    }

    pub fn clear_selection(&mut self) {
        self.selected_rows.clear();
        self.table_additive_base = None;
    }

    pub fn copy_selected_rows(&self) -> Option<String> {
        if self.selected_rows.is_empty() {
            return None;
        }
        use std::fmt::Write as _;
        let mut output = String::new();
        let mut copied = 0usize;
        for &position in self.visible_row_positions().iter() {
            let row = self.rows.get(position)?;
            if self.selected_rows.contains(&row.key) {
                if copied > 0 {
                    output.push('\n');
                }
                write!(&mut output, "{}\t{}", row.display_name, row.value).ok()?;
                copied += 1;
                if copied == self.selected_rows.len() {
                    return Some(output);
                }
            }
        }
        None
    }
}

fn parse_value(
    text: &str,
    kind: WriteKind,
    canonical_vt: Option<VarType>,
    ua_type: Option<&str>,
    protocol: Protocol,
    lang: Lang,
) -> Result<Value, String> {
    let kind = if kind == WriteKind::Auto {
        infer_kind(text, canonical_vt, ua_type, protocol)
    } else {
        kind
    };
    match kind {
        WriteKind::Auto => Ok(Value::Str(text.to_string())),
        WriteKind::Bool => {
            let value = text.trim().to_ascii_lowercase();
            match value.as_str() {
                "true" | "1" | "да" | "yes" | "是" | "on" => Ok(Value::Bool(true)),
                "false" | "0" | "нет" | "no" | "否" | "off" => Ok(Value::Bool(false)),
                _ => Err(fmt(lang, Tr::NotBool, &[&text])),
            }
        }
        WriteKind::I64 => text
            .trim()
            .parse::<i64>()
            .map(Value::I64)
            .map_err(|_| fmt(lang, Tr::NotInteger, &[&text])),
        WriteKind::U64 => text
            .trim()
            .parse::<u64>()
            .map(Value::U64)
            .map_err(|_| fmt(lang, Tr::NotUnsigned, &[&text])),
        WriteKind::F64 => text
            .trim()
            .replace(',', ".")
            .parse::<f64>()
            .map(Value::F64)
            .map_err(|_| fmt(lang, Tr::NotNumber, &[&text])),
        WriteKind::Str => Ok(Value::Str(text.to_string())),
        WriteKind::DateTime => parse_datetime(text, lang).map(Value::DateTime),
    }
}

pub(super) fn infer_kind(
    text: &str,
    canonical_vt: Option<VarType>,
    ua_type: Option<&str>,
    protocol: Protocol,
) -> WriteKind {
    if protocol == Protocol::OpcDa {
        if let Some(vt) = canonical_vt {
            match vt {
                VarType::BOOL => return WriteKind::Bool,
                VarType::I2 | VarType::I4 | VarType::I1 | VarType::I8 | VarType::INT => {
                    return WriteKind::I64;
                }
                VarType::UI1 | VarType::UI2 | VarType::UI4 | VarType::UI8 | VarType::UINT => {
                    return WriteKind::U64;
                }
                VarType::R4 | VarType::R8 | VarType::CY => return WriteKind::F64,
                VarType::DATE => return WriteKind::DateTime,
                VarType::BSTR | VarType::VARIANT | VarType::LPSTR | VarType::LPWSTR => {
                    return WriteKind::Str;
                }
                _ => {}
            }
        }
    } else if let Some(name) = ua_type {
        match name {
            "Boolean" => return WriteKind::Bool,
            "Byte" | "SByte" | "Int16" | "Int32" | "Int64" => return WriteKind::I64,
            "UInt16" | "UInt32" | "UInt64" => return WriteKind::U64,
            "Float" | "Double" => return WriteKind::F64,
            "DateTime" => return WriteKind::DateTime,
            "String" | "ByteString" | "LocalizedText" => return WriteKind::Str,
            _ => {}
        }
    }
    let trimmed = text.trim();
    if matches!(
        trimmed.to_ascii_lowercase().as_str(),
        "true" | "false" | "да" | "нет"
    ) {
        return WriteKind::Bool;
    }
    if trimmed.parse::<i64>().is_ok() {
        return WriteKind::I64;
    }
    if trimmed.parse::<u64>().is_ok() {
        return WriteKind::U64;
    }
    // A decimal comma is a number too (`3,14`); "inf"/"nan" stay strings.
    if trimmed.chars().any(|c| c.is_ascii_digit())
        && trimmed
            .replace(',', ".")
            .parse::<f64>()
            .is_ok_and(f64::is_finite)
    {
        return WriteKind::F64;
    }
    WriteKind::Str
}

fn parse_datetime(text: &str, lang: Lang) -> Result<DateTime<Utc>, String> {
    let text = text.trim();
    if let Ok(dt) = DateTime::parse_from_rfc3339(text) {
        return Ok(dt.with_timezone(&Utc));
    }
    for format in [
        "%Y-%m-%d %H:%M:%S",
        "%d.%m.%Y %H:%M:%S",
        "%Y-%m-%d",
        "%d.%m.%Y",
    ] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(text, format) {
            return Ok(Local
                .from_local_datetime(&naive)
                .single()
                .map(|dt| dt.with_timezone(&Utc))
                .unwrap_or_else(|| Utc.from_utc_datetime(&naive)));
        }
        if let Ok(date) = chrono::NaiveDate::parse_from_str(text, format) {
            if let Some(naive) = date.and_hms_opt(0, 0, 0) {
                return Ok(Local
                    .from_local_datetime(&naive)
                    .single()
                    .map(|dt| dt.with_timezone(&Utc))
                    .unwrap_or_else(|| Utc.from_utc_datetime(&naive)));
            }
        }
    }
    Err(fmt(lang, Tr::NotDatetime, &[&text]))
}

#[cfg(test)]
mod write_input_limit_tests {
    use super::*;

    #[test]
    fn limits_are_in_bytes_and_batch_arithmetic_is_checked() {
        assert!(write_input_fits(MAX_WRITE_TEXT_BYTES, 1));
        assert!(!write_input_fits(MAX_WRITE_TEXT_BYTES + 1, 1));
        let per_request = MAX_WRITE_TEXT_BYTES + std::mem::size_of::<WriteRequest>();
        let max_count = MAX_WRITE_BATCH_BYTES / per_request;
        assert!(write_input_fits(MAX_WRITE_TEXT_BYTES, max_count));
        assert!(!write_input_fits(MAX_WRITE_TEXT_BYTES, max_count + 1));
        assert!(!write_input_fits(1, usize::MAX));
    }
}

#[cfg(test)]
#[cfg(feature = "test-support")]
mod write_preflight_tests {
    use super::*;
    use crate::bff::model::EndpointSpec;

    fn batch(confirm: bool) -> (App, ItemKey) {
        let mut app = App::new_test();
        app.record_dispatches_for_test();
        let session = SessionId::FIRST;
        app.seed_session(session, EndpointSpec::ua("opc.tcp://fixture.invalid"));
        let a = app.seed_writable_row(session, "ns=2;s=A", "A", Value::I64(1));
        let b = app.seed_writable_row(session, "ns=2;s=B", "B", Value::I64(2));
        app.settings.view.options.confirm_write = confirm;
        app.open_write_dialog(vec![a, b]);
        app.dialogs.write.text = "5".into();
        (app, b)
    }

    #[test]
    fn write_confirmation_rejects_stale_unregistered_and_hidden_group_members() {
        for change in 0..5 {
            let mut app = App::new_test();
            app.record_dispatches_for_test();
            let sid = SessionId::FIRST;
            app.seed_session(sid, EndpointSpec::da("", "Write.Test"));
            let first = app.seed_writable_row(sid, "A", "A", Value::I64(1));
            let second = app.seed_writable_row(sid, "B", "B", Value::I64(2));
            app.rows[0].da_access_rights = Some(3);
            app.rows[1].da_access_rights = Some(3);
            app.settings.view.options.confirm_write = true;
            app.open_write_dialog(vec![first, second]);
            app.dialogs.write.text = "5".into();
            app.apply_write();
            assert!(app.dialogs.confirm.is_some());
            let row = app.rows.iter_mut().find(|row| row.key == second).unwrap();
            match change {
                0 => row.da_unknown = true,
                1 => row.removing = true,
                2 => row.pending = true,
                3 => row.da_access_rights = Some(1),
                _ => app.set_watch_filter(WatchFilter::Issues),
            }
            app.confirm_yes();
            assert!(app.dispatched_for_test().is_empty());
            assert!(app.dialogs.write.error.is_some());
        }
    }

    #[test]
    fn manual_refresh_preflights_every_da_target_without_reactivating_a_paused_row() {
        let sid = SessionId::FIRST;
        let mut app = App::new_test();
        app.record_dispatches_for_test();
        app.seed_session(sid, EndpointSpec::da("", "Refresh.Test"));
        let first = app.seed_row(sid, "A", "A", Value::I64(1));
        app.seed_row(sid, "B", "B", Value::I64(2));
        app.rows[0].da_access_rights = Some(1);
        app.rows[0].paused = true;
        app.rows[1].da_access_rights = Some(2);
        app.sync_fixture_sessions();
        app.select_all_rows();
        let due = |app: &mut App| {
            app.engine
                .due(Instant::now(), Duration::from_secs(60), None)
        };
        app.refresh_selected_values();
        assert_eq!(app.status, tr(app.lang(), Tr::InspectNoAccess));
        assert!(due(&mut app).is_empty());
        app.rows[1].da_access_rights = Some(3);
        app.rows[1].da_unknown = true;
        app.refresh_selected_values();
        assert!(due(&mut app).is_empty());
        app.select_only(0);
        app.refresh_selected_values();
        if cfg!(windows) {
            assert!(
                matches!(due(&mut app).as_slice(), [opclook_engine::Due::Read { keys, .. }] if keys == &[first])
            );
        } else {
            assert_eq!(app.status, tr(app.lang(), Tr::AcquisitionUnsupported));
            assert!(due(&mut app).is_empty());
        }
        assert!(app.rows[0].paused);
    }

    #[test]
    fn missing_target_rejects_the_entire_batch_before_or_after_confirmation() {
        for confirm in [false, true] {
            let (mut app, removed) = batch(confirm);
            if confirm {
                app.apply_write();
                assert!(app.dialogs.confirm.is_some());
            }
            app.remove_rows(&[removed].into());
            if confirm {
                app.confirm_yes();
            } else {
                app.apply_write();
            }
            assert!(app.dialogs.confirm.is_none());
            assert!(app.dispatched_for_test().is_empty());
            assert_eq!(
                app.dialogs.write.error.as_deref(),
                Some(tr(app.lang(), Tr::InvalidItemHandle))
            );
        }
    }

    #[test]
    fn confirmation_rechecks_changed_access_for_every_target() {
        let (mut app, revoking) = batch(true);
        app.apply_write();
        assert!(app.dialogs.confirm.is_some());
        for row in &mut app.rows {
            if row.key == revoking {
                row.writable = false;
            }
        }
        app.confirm_yes();
        assert!(app.dispatched_for_test().is_empty());
        assert!(app.dialogs.write.error.is_some());
        assert!(app.dialogs.write.open);
    }
}
