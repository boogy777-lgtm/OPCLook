//! About and update controls. Network and file operations live in updates.
use super::{
    App, Button, ButtonVariant, Dialog, El, ITEM_SPACING, Kit, Progress, State, Tr, col, el, fmt,
    row, text, tr,
};
#[cfg(any(test, windows))]
use crate::app::ReconnectState;
use crate::app::SessionState;
use crate::i18n::Lang;
use crate::updates::{PROJECT, Package, RELEASES, Status, VERSION};
use rune::Tx;
use rune_kit_core::{IconButton, IconButtonVariant, Spinner, Switch};
use rune_theme_opencode::icons as ic;

pub(in crate::rune_ui) fn notice(s: &State, k: &Kit) -> Option<El> {
    let about = &s.app.dialogs.about;
    let release = about.updates.status.offer()?;
    if about.open || s.app.settings.dismissed_update.as_deref() == Some(&release.version) {
        return None;
    }
    let lang = s.app.lang();
    Some(
        row()
            .key("update-bar")
            .center_y()
            .child(
                Button::new(fmt(lang, Tr::UpdateNotice, &[&release.version]))
                    .icon(&ic::DOWNLOAD)
                    .variant(ButtonVariant::Ghost)
                    .disabled(s.modal())
                    .on_press(|s: &mut State| s.app.dialogs.about.open = true)
                    .build(k)
                    .key("update-notice"),
            )
            .child(
                IconButton::new(&ic::CLOSE)
                    .label(tr(lang, Tr::UpdateHide))
                    .help(tr(lang, Tr::UpdateHide))
                    .variant(IconButtonVariant::Ghost)
                    .disabled(s.modal())
                    .on_press(|s: &mut State| {
                        if let Some(release) = s.app.dialogs.about.updates.status.offer() {
                            s.app.settings.dismissed_update = Some(release.version.clone());
                            s.app.persist_settings();
                        }
                    })
                    .build(k)
                    .key("update-dismiss"),
            ),
    )
}

fn open_link(s: &mut State, tx: &mut Tx, url: &'static str) {
    s.app.dialogs.about.error = None;
    let failed = move |s: &mut State| {
        let message = fmt(s.app.lang(), Tr::UpdateOpenError, &[&url]);
        s.app.journal.error(message.clone());
        s.app.dialogs.about.error = Some(message);
    };
    if tx
        .open_url_then(url, move |s: &mut State, result, _| {
            if result.is_err() {
                failed(s);
            }
        })
        .is_err()
    {
        failed(s);
    }
}

fn package_label(lang: Lang, package: Package) -> &'static str {
    tr(
        lang,
        match package {
            Package::Setup => Tr::AboutInstaller,
            Package::Portable => Tr::AboutPortable,
            Package::Standalone => Tr::AboutStandalone,
        },
    )
}

fn header(app: &App, k: &Kit) -> El {
    let lang = app.lang();
    let mut title = k.ty.ui_medium;
    title.size = k.text_size(19.);
    title.line_height = k.text_size(24.);
    static LOGO: std::sync::LazyLock<rune::Pixels> = std::sync::LazyLock::new(|| {
        rune::Pixels::from_rgba(
            32,
            32,
            include_bytes!("../../../assets/icon_32.rgba").to_vec(),
        )
    });
    row()
        .w_full()
        .center_y()
        .gap(12.)
        .child(el().pixels(&LOGO).w(32.).h(32.).a11y_hidden())
        .child(
            col()
                .grow(1.)
                .shrink()
                .child(
                    text(tr(lang, Tr::TestOpcClient))
                        .font(title)
                        .color(k.c.text_strong),
                )
                .child(
                    text(fmt(lang, Tr::AboutVersion, &[&VERSION]))
                        .font(k.ty.ui)
                        .color(k.c.text_muted)
                        .selectable(true),
                ),
        )
        .child(
            Button::new(tr(lang, Tr::AboutRepository))
                .icon(&ic::GITHUB)
                .on_press(|s: &mut State, tx: &mut Tx| open_link(s, tx, PROJECT))
                .build(k)
                .key("about-project"),
        )
}

#[cfg(any(test, windows))]
fn sessions_active(app: &App) -> bool {
    app.sessions.iter().any(|session| {
        session.state != SessionState::Disconnected
            || matches!(session.reconnect, ReconnectState::Waiting { .. })
    })
}

fn check(s: &mut State) {
    let about = &mut s.app.dialogs.about;
    about.error = None;
    about.updates.check();
}

fn show_file(s: &mut State, tx: &mut Tx) {
    let lang = s.app.lang();
    let about = &mut s.app.dialogs.about;
    if let Status::Ready(file) = &about.updates.status {
        about.error = tx
            .reveal_path(&file.path)
            .err()
            .map(|_| fmt(lang, Tr::UpdateOpenError, &[&file.path.display()]));
    }
}

#[cfg(any(test, windows))]
fn install(s: &mut State, tx: &mut Tx) {
    let lang = s.app.lang();
    if sessions_active(&s.app) {
        s.app.dialogs.about.error = Some(tr(lang, Tr::UpdateSessions).to_owned());
        return;
    }
    let about = &mut s.app.dialogs.about;
    if let Status::Ready(file) = &about.updates.status {
        if file.launch_setup().is_ok() {
            tx.close_window();
        } else {
            about.error = Some(tr(lang, Tr::UpdateLaunchError).to_owned());
        }
    }
}

fn mb(lang: Lang, bytes: u64) -> String {
    let n = format!("{:.1}", bytes as f64 / 1_000_000.);
    if lang == Lang::Ru {
        n.replace('.', ",")
    } else {
        n
    }
}

fn update_row(app: &App, k: &Kit) -> El {
    let lang = app.lang();
    let updates = &app.dialogs.about.updates;
    let status = &updates.status;
    let mut title = tr(lang, Tr::UpdateGroup).to_owned();
    let mut detail_color = k.c.text_muted;
    let mut button = Button::new(tr(lang, Tr::UpdateCheck))
        .icon(&ic::REFRESH)
        .on_press(check);
    let mut row_body = col().w_full().gap(8.);
    let detail = match status {
        Status::Idle => tr(lang, Tr::UpdateIdle).to_owned(),
        Status::Checking => {
            button = button.disabled(true);
            tr(lang, Tr::UpdateChecking).to_owned()
        }
        Status::Latest => {
            detail_color = k.c.success.fg;
            tr(lang, Tr::UpdateLatest).to_owned()
        }
        Status::Available(release) => {
            title = fmt(lang, Tr::UpdateAvailable, &[&release.version]);
            button = Button::new(tr(lang, Tr::UpdateDownload))
                .variant(ButtonVariant::Contrast)
                .icon(&ic::DOWNLOAD)
                .on_press(|s: &mut State| {
                    let about = &mut s.app.dialogs.about;
                    about.error = None;
                    about.updates.download();
                });
            fmt(
                lang,
                Tr::UpdateSize,
                &[
                    &package_label(lang, release.package),
                    &mb(lang, release.size),
                ],
            )
        }
        Status::Downloading { release, done } => {
            title = fmt(lang, Tr::UpdateNotice, &[&release.version]);
            button = Button::new(tr(lang, Tr::UpdateDownload))
                .icon(&ic::DOWNLOAD)
                .disabled(true);
            if *done >= release.size {
                tr(lang, Tr::UpdateVerifying).to_owned()
            } else {
                fmt(
                    lang,
                    Tr::UpdateLoading,
                    &[&mb(lang, *done), &mb(lang, release.size)],
                )
            }
        }
        Status::Ready(file) => {
            detail_color = k.c.success.fg;
            button = Button::new(tr(lang, Tr::UpdateShow)).on_press(show_file);
            fmt(lang, Tr::UpdateReady, &[&file.release.version])
        }
        Status::Failed(error) => {
            title = tr(lang, Tr::UpdateFailure).to_owned();
            detail_color = k.c.danger.fg;
            button = Button::new(tr(lang, Tr::UpdateRetry))
                .icon(&ic::REFRESH)
                .on_press(check);
            error.message(lang)
        }
    };
    let mut heading = row().center_y().gap(6.);
    if matches!(status, Status::Checking | Status::Downloading { .. }) {
        heading = heading.child(Spinner::new().size(14.).build(k).key("update-spinner"));
    }
    heading = heading.child(
        text(title)
            .font(k.ty.ui_medium)
            .color(k.c.text_strong)
            .wrap(),
    );
    row_body = row_body.child(
        row()
            .w_full()
            .center_y()
            .gap(12.)
            .child(
                col()
                    .grow(1.)
                    .shrink()
                    .min_w(0.)
                    .gap(2.)
                    .child(heading)
                    .child(
                        text(detail)
                            .font(k.ty.ui)
                            .color(detail_color)
                            .wrap_anywhere(),
                    ),
            )
            .child(button.build(k).key("update-action")),
    );
    if let Status::Downloading { release, done } = status {
        row_body = row_body.child(
            Progress::new(Some(*done as f32 / release.size.max(1) as f32))
                .label(release.filename())
                .show_value()
                .build(k)
                .key("update-progress"),
        );
    }
    if let Status::Ready(file) = status {
        row_body = row_body.child(
            text(file.path.display().to_string())
                .key("update-file")
                .font(k.ty.small)
                .color(k.c.text_muted)
                .selectable(true)
                .wrap_anywhere(),
        );
        #[cfg(any(test, windows))]
        if file.release.package == Package::Setup {
            let busy = sessions_active(app);
            if busy {
                row_body = row_body.child(
                    text(tr(lang, Tr::UpdateSessions))
                        .key("update-sessions")
                        .font(k.ty.ui)
                        .color(k.c.warning.fg)
                        .wrap(),
                );
            }
            row_body = row_body.child(
                Button::new(tr(lang, Tr::UpdateInstall))
                    .variant(ButtonVariant::Contrast)
                    .disabled(busy)
                    .on_press(install)
                    .build(k)
                    .key("update-install"),
            );
        }
    }
    row_body
}

pub(super) fn dialog(app: &App, k: &Kit) -> Dialog {
    let lang = app.lang();
    let about = &app.dialogs.about;
    let close = |s: &mut State| {
        let about = &mut s.app.dialogs.about;
        about.open = false;
        about.diagnostics = false;
        about.certificate_subject = None;
        about.error = None;
    };
    let auto = row()
        .w_full()
        .center_y()
        .gap(12.)
        .child(
            col()
                .grow(1.)
                .shrink()
                .min_w(0.)
                .gap(2.)
                .child(
                    text(tr(lang, Tr::UpdateAuto))
                        .font(k.ty.ui_medium)
                        .color(k.c.text_strong),
                )
                .child(
                    text(tr(lang, Tr::UpdateAutoHint))
                        .font(k.ty.ui)
                        .color(k.c.text_muted)
                        .wrap(),
                ),
        )
        .child(
            Switch::new(app.settings.check_updates_on_start)
                .key("update-auto")
                .standard()
                .track_on_color(k.c.bg_accent)
                .label(tr(lang, Tr::UpdateAuto))
                .hide_label()
                .on_toggle(|s: &mut State| {
                    let app = &mut s.app;
                    app.settings.check_updates_on_start = !app.settings.check_updates_on_start;
                    if let Some(message) = app.persist_settings() {
                        app.settings.check_updates_on_start = !app.settings.check_updates_on_start;
                        app.dialogs.about.error = Some(message);
                    } else {
                        app.dialogs.about.error = None;
                    }
                })
                .build(k),
        );
    let mut body = col().w_full().gap(14.).child(header(app, k)).child(
        col()
            .w_full()
            .padding(14.)
            .gap(12.)
            .fill(k.c.bg_base)
            .radius(k.radius.md)
            .child(update_row(app, k))
            .child(super::super::line(k))
            .child(auto),
    );
    if let Some(message) = &about.error {
        body = body.child(
            text(message)
                .key("about-error")
                .font(k.ty.ui)
                .color(k.c.danger.fg)
                .wrap_anywhere()
                .selectable(true),
        );
    }
    body = body.child(
        row().w_full().child(
            Button::new(tr(lang, Tr::AboutDetails))
                .expanded(about.diagnostics)
                .icon(if about.diagnostics {
                    &ic::CHEVRON_DOWN
                } else {
                    &ic::CHEVRON_RIGHT
                })
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State| {
                    let about = &mut s.app.dialogs.about;
                    about.diagnostics = !about.diagnostics;
                })
                .build(k)
                .key("about-details"),
        ),
    );
    if about.diagnostics {
        body = body.child(diagnostics(app, k).key("about-diagnostics"));
    }
    Dialog::new("about", tr(lang, Tr::AboutTitle))
        .width(540.)
        .on_close(close)
        .child(body)
        .footer(
            row()
                .w_full()
                .center_y()
                .child(
                    Button::new(tr(lang, Tr::AboutReleases))
                        .icon(&ic::ARROW_UP_RIGHT)
                        .variant(ButtonVariant::Ghost)
                        .on_press(|s: &mut State, tx: &mut Tx| open_link(s, tx, RELEASES))
                        .build(k)
                        .key("about-releases"),
                )
                .child(el().grow(1.))
                .child(
                    Button::new(tr(lang, Tr::Close))
                        .variant(ButtonVariant::Contrast)
                        .on_press(close)
                        .build(k)
                        .key("about-close"),
                ),
        )
}
fn diagnostics(app: &App, k: &Kit) -> El {
    let lang = app.lang();
    let heading = |label| {
        text(tr(lang, label))
            .font(k.ty.ui_medium)
            .color(k.c.text_base)
            .wrap()
    };
    let detail = |value: String| {
        text(value)
            .font(k.ty.ui)
            .color(k.c.text_muted)
            .w_full()
            .wrap_anywhere()
            .selectable(true)
    };
    let mut body = col()
        .w_full()
        .gap(ITEM_SPACING.1)
        .child(heading(Tr::ConnectedServers));
    if app.sessions.is_empty() {
        body = body.child(detail(tr(lang, Tr::NoConnectedServers).to_owned()));
    }
    for session in &app.sessions {
        let state = match session.state {
            SessionState::Connected => Tr::Connected,
            SessionState::Connecting => Tr::Connecting,
            SessionState::Disconnected => Tr::NoLink,
        };
        body = body.child(detail(format!(
            "{} ({}) · {}",
            session.display_name,
            session.protocol(),
            tr(lang, state)
        )));
        if !session.info.is_empty() {
            body = body.child(detail(session.info.clone()));
        }
    }
    let pki = crate::bff::ua::pki_dir_public();
    body = body
        .child(heading(Tr::PkiPathLabel))
        .child(detail(pki.display().to_string()))
        .child(heading(Tr::ClientCertSubjectLabel));
    if let Some(subject) = &app.dialogs.about.certificate_subject {
        body = body.child(detail(
            subject
                .as_deref()
                .unwrap_or_else(|| tr(lang, Tr::NoClientCert))
                .to_owned(),
        ));
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bff::model::{EndpointSpec, SessionId};

    #[test]
    fn hidden_or_reconnecting_sessions_are_not_safe_to_close_for_setup() {
        let mut app = App::new_test();
        assert!(!sessions_active(&app));
        app.seed_session(SessionId::FIRST, EndpointSpec::ua("opc.tcp://demo.invalid"));
        app.close_tab(SessionId::FIRST);
        assert!(sessions_active(&app));
        let session = &mut app.sessions[0];
        session.state = SessionState::Disconnected;
        session.reconnect = ReconnectState::Waiting {
            at: std::time::Instant::now(),
            attempt: 1,
        };
        assert!(sessions_active(&app));
        app.sessions[0].reconnect = ReconnectState::Stopped;
        assert!(!sessions_active(&app));
    }
}
