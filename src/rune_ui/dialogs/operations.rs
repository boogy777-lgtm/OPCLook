use super::*;
use crate::app::{ConfirmAction, ConfirmRequest, MessageDialog, write_type_choices};

fn submit_write(app: &mut App) {
    if app.dialogs.write.open && app.dialogs.confirm.is_none() && app.dialogs.message.is_none() {
        // App rechecks every target, connection epoch and write type before dispatch.
        app.apply_write();
    }
}

impl Form<'_> {
    pub(super) fn message(&self, message: &MessageDialog) -> Dialog {
        let mut body = stack().child(self.note(&message.text));
        if !message.details.is_empty() {
            body = body.child(self.note(&message.details));
        }
        let close = |app: &mut App| app.dialogs.message = None;
        self.dialog("message", &message.title, close)
            .child(body)
            .footer(footer().child(self.action(Tr::Close, true, close)))
    }

    pub(super) fn confirm(&self, request: &ConfirmRequest) -> Dialog {
        let mut no = self.action(Tr::No, true, App::confirm_no);
        let mut yes = self.action(Tr::Yes, true, App::confirm_yes);
        if matches!(request.action, ConfirmAction::Write(_)) {
            yes = yes
                .autofocus()
                .press_on_return()
                .on_key_preview(super::super::ignore_modified_enter);
        } else {
            // Disconnect and removal keep the safe default.
            no = no.autofocus();
        }
        self.dialog("confirm", &request.title, App::confirm_no)
            .role("alertdialog")
            .click_outside(false)
            .child(self.note(&request.text))
            .footer(footer().child(no).child(yes))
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
        let dialog = self.dialog("write", tr(lang, Tr::ChangeSignalValue), close);
        let mut actions = footer().child(self.action(Tr::Cancel, true, close));
        let target = d
            .keys
            .first()
            .and_then(|key| app.rows().iter().find(|r| r.key == *key))
            .and_then(|row| {
                app.sessions
                    .iter()
                    .find(|s| s.id == row.session)
                    .map(|view| (row, view.protocol()))
            });
        let Some((first, protocol)) = target else {
            return dialog
                .child(self.error(tr(lang, Tr::PaletteWriteStale)))
                .footer(actions);
        };
        let mut body = stack()
            .child(self.note(fmt(lang, Tr::SignalLabel, &[&first.write_target()])))
            .child(self.note(fmt(lang, Tr::CurrentValue, &[&first.value.to_string()])))
            .child(self.note(fmt(lang, Tr::ServerTypeLabel, &[&protocol.to_string()])));
        if d.keys.len() > 1 {
            body = body.child(self.heading(Tr::Write)).child(self.note(fmt(
                lang,
                Tr::WriteTargetCount,
                &[&d.keys.len()],
            )));
        }
        if let Some(vt) = first.canonical_vt {
            body = body.child(self.note(fmt(
                lang,
                Tr::CanonicalDaType,
                &[&crate::bff::da_variant::vt_name(vt)],
            )));
        } else if let Some(dt) = &first.data_type {
            body = body.child(self.note(fmt(lang, Tr::ServerDataType, &[dt])));
        }
        let unavailable = app.write_dialog_unavailable(first.session, protocol);
        let enabled = first.writable && unavailable.is_none();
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
        } else if !first.writable {
            body = body.child(self.error(tr(
                lang,
                if first.ua_access_known {
                    Tr::ReadOnly
                } else {
                    Tr::UaAccessUnknown
                },
            )));
        } else if app.settings.view.options.confirm_write {
            body = body.child(self.note(tr(lang, Tr::ConfirmAfterWrite)));
        }
        if let Some(error) = &d.error {
            body = body.child(self.error(error));
        }
        actions = actions.child(self.action(Tr::Write, enabled, submit_write));
        dialog.child(body).footer(actions)
    }
}
