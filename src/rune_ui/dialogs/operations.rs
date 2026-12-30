use super::*;
use crate::app::{
    ConfirmAction, ConfirmRequest, MessageDialog, PendingWrites, SessionView, write_type_choices,
};
use rune::Align;

// Limit work per frame even for a selection spanning the whole Watch table.
// Paged, wrapping cells keep full identifiers accessible without a pointer.
const REVIEW_ROWS: usize = 4;
const WRITE_WIDTH: f32 = 600.;

// The editor and the confirmation already show the full input once. Bound
// the repeated column so a long paste cannot create four more huge layouts.
fn new_value_cell(text: &str) -> String {
    match text.char_indices().nth(128) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

fn submit_write(app: &mut App) {
    if app.dialogs.write.open && app.dialogs.confirm.is_none() && app.dialogs.message.is_none() {
        // App rechecks every target, connection epoch and write type before dispatch.
        app.apply_write();
    }
}

impl Form<'_> {
    pub(super) fn message(&self, message: &MessageDialog) -> Dialog {
        let mut body = stack().child(self.note(&message.text).selectable(true));
        if !message.details.is_empty() {
            body = body.child(self.note(&message.details).selectable(true));
        }
        let close = |app: &mut App| app.dialogs.message = None;
        let dismiss = self
            .action(Tr::Close, true, close)
            .autofocus()
            .on_key_preview(|_: &mut State, event, tx| {
                if !event.mods.is_empty() {
                    return false;
                }
                match event.key {
                    rune::Key::PageDown => tx.scroll_page("body", 1),
                    rune::Key::PageUp => tx.scroll_page("body", -1),
                    rune::Key::Home => tx.scroll_to_y("body", 0.),
                    rune::Key::End => tx.scroll_to_bottom_instant("body"),
                    _ => return false,
                }
                true
            });
        self.dialog("message", &message.title, close)
            .child(body)
            .footer(footer().child(dismiss))
    }

    pub(super) fn confirm(&self, request: &ConfirmRequest) -> Dialog {
        let mut cancel = self.action(Tr::Cancel, true, App::confirm_no);
        let mut body = stack().child(self.note(&request.text));
        let mut dialog = self
            .dialog("confirm", &request.title, App::confirm_no)
            .role("alertdialog")
            .click_outside(false);
        let label = match &request.action {
            ConfirmAction::Write(pending) => {
                let app = &self.s.app;
                let Some(view) = app.sessions.iter().find(|s| s.id == pending.session) else {
                    return dialog
                        .child(self.error(tr(self.lang, Tr::PaletteWriteStale)))
                        .footer(footer().child(cancel.autofocus()));
                };
                dialog = dialog.width(WRITE_WIDTH);
                body = body.child(self.write_preview(view, Some(pending)));
                Tr::Write
            }
            ConfirmAction::Disconnect(_) => Tr::Disconnect,
            ConfirmAction::RemoveSession(_) => Tr::RemoveFromList,
        };
        let mut accept = self.action_variant(label, ButtonVariant::Danger, true, App::confirm_yes);
        if matches!(request.action, ConfirmAction::Write(_)) {
            accept = accept
                .autofocus()
                .press_on_return()
                .on_key_preview(super::super::ignore_modified_enter);
        } else {
            // Disconnect and removal keep the safe default.
            cancel = cancel.autofocus();
        }
        dialog
            .child(body)
            .footer(footer().child(cancel).child(accept))
    }

    fn write_preview(&self, view: &SessionView, pending: Option<&PendingWrites>) -> El {
        let app = &self.s.app;
        let draft = &app.dialogs.write;
        let total = pending.map_or(draft.keys.len(), |p| p.requests.len());
        let start = draft.review_start;
        let end = start.saturating_add(REVIEW_ROWS).min(total);
        let mut body = stack()
            .child(self.note(format!(
                "{} {} ({})",
                tr(self.lang, Tr::ServerLabel),
                view.endpoint().session_label(),
                view.protocol()
            )))
            .child(self.note(fmt(self.lang, Tr::WriteTargetCount, &[&total])));
        let cells = |tag: El, current: El, new: El| {
            line()
                .role("row")
                .child(tag.grow(1.).shrink().min_w(0.))
                .child(current.w(130.).align(Align::End))
                .child(new.w(130.).align(Align::End))
        };
        let title = |label| self.heading(label).role("columnheader");
        let value = |text| self.note(text).font(self.k.ty.mono).role("cell");
        let mut table = col()
            .w_full()
            .gap(ITEM_SPACING.1)
            .role("table")
            .child(cells(
                title(Tr::LiveTag),
                title(Tr::WriteCurrent),
                title(Tr::WriteNew),
            ))
            .child(super::super::line(self.k));
        for index in start..end {
            // Confirmation displays the exact parsed request, even if a
            // pending update has changed the Watch selection or its order.
            let target = match pending {
                Some(p) => p.requests.get(index).map(|r| {
                    let new = match &r.value {
                        crate::bff::model::Value::Str(text) => new_value_cell(text),
                        value => value.to_string(),
                    };
                    (r.key, new)
                }),
                None => draft
                    .keys
                    .get(index)
                    .map(|&key| (key, new_value_cell(&draft.text))),
            };
            let Some((row, new)) = target.and_then(|(key, new)| {
                app.row_by_key(key)
                    .filter(|r| r.session == view.id)
                    .map(|r| (r, new))
            }) else {
                table = table.child(self.error(tr(self.lang, Tr::PaletteWriteStale)));
                continue;
            };
            table = table.child(cells(
                self.note(row.write_target()).role("cell"),
                value(row.value.to_string()),
                value(new),
            ));
        }
        body = body.child(table);
        if total > REVIEW_ROWS {
            body = body.child(
                line()
                    .child(self.action(Tr::LivePrevious, start > 0, move |app| {
                        app.dialogs.write.review_start = start.saturating_sub(REVIEW_ROWS);
                    }))
                    .child(self.note(format!("{}–{} / {}", start.saturating_add(1), end, total)))
                    .child(self.action(Tr::LiveNext, end < total, move |app| {
                        app.dialogs.write.review_start = end;
                    })),
            );
        }
        body
    }

    pub(super) fn add_signal(&mut self) -> Dialog {
        let app = &self.s.app;
        let d = &app.dialogs.add_signal;
        let busy = d.resolving.is_some();
        let sessions = app.active_sessions();
        let valid = sessions.iter().any(|(id, _)| Some(*id) == d.session);
        let mut body = stack();
        if busy {
            body = body.child(self.note(tr(self.lang, Tr::ResolvingName)));
        } else {
            body = body
                .child(self.select(
                    "signal-server",
                    Tr::ServerLabel,
                    d.session.as_ref(),
                    sessions,
                    |app, id| app.dialogs.add_signal.session = Some(id),
                ))
                .child(self.input(
                    "signal-name",
                    Tr::SignalName,
                    Some(Tr::HintItemId),
                    |app| &app.dialogs.add_signal.item_id,
                    |app, v| app.dialogs.add_signal.item_id = v,
                ))
                .child(self.input(
                    "signal-display",
                    Tr::DisplayName,
                    Some(Tr::Optional),
                    |app| &app.dialogs.add_signal.display_name,
                    |app, v| app.dialogs.add_signal.display_name = v,
                ));
        }
        if let Some(error) = &d.error {
            body = body.child(self.error(error));
        }
        self.dialog(
            "add-signal",
            tr(self.lang, Tr::AddSignal),
            App::close_add_signal_dialog,
        )
        .child(body)
        .footer(
            footer()
                .child(self.action(Tr::Cancel, true, App::close_add_signal_dialog))
                .child(self.action(
                    Tr::Add,
                    valid && !busy && !d.item_id.trim().is_empty(),
                    |app| {
                        if app.dialogs.add_signal.resolving.is_none() {
                            app.add_by_name();
                        }
                    },
                )),
        )
    }

    pub(super) fn write(&mut self) -> Dialog {
        let app = &self.s.app;
        let lang = self.lang;
        let d = &app.dialogs.write;
        let close = |app: &mut App| app.dialogs.write.open = false;
        let dialog = self
            .dialog("write", tr(lang, Tr::ChangeSignalValue), close)
            .width(WRITE_WIDTH);
        let mut actions = footer().child(self.action(Tr::Cancel, true, close));
        let target = d
            .keys
            .first()
            .and_then(|key| app.row_by_key(*key))
            .and_then(|row| {
                app.sessions
                    .iter()
                    .find(|s| s.id == row.session)
                    .map(|view| (row, view))
            });
        let Some((first, view)) = target else {
            return dialog
                .child(self.error(tr(lang, Tr::PaletteWriteStale)))
                .footer(actions);
        };
        let protocol = view.protocol();
        let mut body = self.write_preview(view, None);
        if d.mixed {
            body = body.child(self.heading(Tr::WriteMixed));
        }
        if d.keys.len() == 1 {
            if let Some(vt) = first.canonical_vt {
                body = body.child(self.note(fmt(
                    lang,
                    Tr::CanonicalDaType,
                    &[&crate::bff::da_variant::vt_name(vt)],
                )));
            } else if let Some(dt) = &first.data_type {
                body = body.child(self.note(fmt(lang, Tr::ServerDataType, &[dt])));
            }
        }
        let unavailable = app
            .write_dialog_unavailable(first.session, protocol)
            .or_else(|| (!app.row_shown(first)).then_some(Tr::PaletteWriteStale))
            .or_else(|| first.write_guard());
        let enabled = unavailable.is_none() && !d.needs_explicit_value();
        let types = write_type_choices(protocol)
            .iter()
            .enumerate()
            .map(|(i, c)| (i, c.label.to_owned()))
            .collect();
        body = body
            .child(self.select(
                "write-type",
                Tr::WriteTypeLabel,
                Some(&d.type_index),
                types,
                |app, index| app.dialogs.write.type_index = index,
            ))
            .child(self.input_with_submit(
                "write-value",
                Tr::ValueLabel,
                Some(Tr::HintWriteValue),
                |app| &app.dialogs.write.text,
                |app, v| app.dialogs.write.text = v,
                enabled.then_some(submit_write),
            ));
        if let Some(reason) = unavailable {
            body = body.child(self.error(tr(lang, reason)));
        } else if app.settings.view.options.confirm_write {
            body = body.child(self.note(tr(lang, Tr::ConfirmAfterWrite)));
        }
        if let Some(error) = &d.error {
            body = body.child(self.error(error));
        }
        actions = actions.child(self.action_variant(
            Tr::Write,
            ButtonVariant::Danger,
            enabled,
            submit_write,
        ));
        dialog.child(body).footer(actions)
    }
}
