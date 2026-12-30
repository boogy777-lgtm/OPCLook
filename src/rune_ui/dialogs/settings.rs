use super::*;
use crate::bff::model::{
    ACQUISITION_INTERVAL_MAX_MS, ACQUISITION_INTERVAL_MIN_MS, AcquisitionConfig, PollFreshness,
    Protocol, UpdateMode,
};
use crate::constants::{
    BOTTOM_PANEL_MIN_HEIGHT, OPERATION_TIMEOUT_MAX_SECS, OPERATION_TIMEOUT_MIN_SECS,
    TABLE_ROW_HEIGHT, TEST_INTERVAL_MAX_SECS, TEST_INTERVAL_MIN_SECS, UPDATE_INTERVAL_MAX_SECS,
    UPDATE_INTERVAL_MIN_SECS,
};
use crate::settings::{Theme, UA_DEADBAND_MAX};
use rune::{GrowthSpec, el};

#[derive(Clone, Copy)]
pub(super) enum Profile {
    Connection(Protocol),
    Session,
}

impl Profile {
    fn get(self, app: &App) -> Option<&AcquisitionConfig> {
        match self {
            Self::Connection(Protocol::OpcDa) => &app.dialogs.connect.da_acquisition,
            Self::Connection(Protocol::OpcUa) => &app.dialogs.connect.ua_acquisition,
            Self::Session => &app.dialogs.acquisition.draft,
        }
        .as_ref()
    }

    fn slot(self, app: &mut App) -> &mut Option<AcquisitionConfig> {
        match self {
            Self::Connection(Protocol::OpcDa) => &mut app.dialogs.connect.da_acquisition,
            Self::Connection(Protocol::OpcUa) => &mut app.dialogs.connect.ua_acquisition,
            Self::Session => &mut app.dialogs.acquisition.draft,
        }
    }

    fn change(self, app: &mut App, edit: impl FnOnce(&mut AcquisitionConfig)) {
        if let Some(config) = self.slot(app) {
            edit(config);
        }
    }
}

fn mode_label(mode: UpdateMode) -> Tr {
    match mode {
        UpdateMode::Subscription => Tr::AcquisitionSubscription,
        UpdateMode::Poll => Tr::AcquisitionPoll,
    }
}

fn freshness_label(freshness: PollFreshness) -> Tr {
    match freshness {
        PollFreshness::CacheAllowed => Tr::AcquisitionCache,
        PollFreshness::FreshSource => Tr::AcquisitionSource,
    }
}

impl Form<'_> {
    pub(super) fn profile(&mut self, profile: Profile, protocol: Protocol) -> El {
        let lang = self.lang;
        let active = profile.get(&self.s.app);
        let title = self.heading(Tr::AcquisitionTitle);
        let explicit = self.check(
            Tr::AcquisitionExplicit,
            active.is_some(),
            true,
            move |app| {
                let slot = profile.slot(app);
                *slot = slot
                    .is_none()
                    .then(|| opclook_engine::recommended_acquisition(protocol));
            },
        );
        let mut body = match profile {
            Profile::Connection(_) => stack().child(
                line()
                    .flex_wrap()
                    .child(title)
                    .child(el().grow(1.0))
                    .child(explicit),
            ),
            Profile::Session => stack().child(title).child(explicit),
        };
        let Some(config) = active else {
            return body.child(self.note(tr(lang, Tr::AcquisitionLegacy)));
        };
        let caps = opclook_engine::acquisition_capabilities(protocol);
        let modes = [UpdateMode::Subscription, UpdateMode::Poll]
            .into_iter()
            .filter(|m| *m != UpdateMode::Subscription || caps.subscription)
            .map(|m| (m, tr(lang, mode_label(m)).into()))
            .collect();
        let freshness = [PollFreshness::CacheAllowed, PollFreshness::FreshSource]
            .into_iter()
            .filter(|f| match f {
                PollFreshness::CacheAllowed => caps.cache_allowed,
                PollFreshness::FreshSource => caps.fresh_source,
            })
            .map(|f| (f, tr(lang, freshness_label(f)).into()))
            .collect();
        let mode = self.select(
            "profile-mode",
            Tr::AcquisitionMode,
            Some(&config.update_mode),
            modes,
            move |app, v| profile.change(app, |c| c.update_mode = v),
        );
        let source = self.select(
            "profile-source",
            Tr::AcquisitionFreshness,
            Some(&config.poll_freshness),
            freshness,
            move |app, v| profile.change(app, |c| c.poll_freshness = v),
        );
        let interval = self.number(
            "profile-interval",
            Tr::AcquisitionInterval,
            config.interval_ms as f64,
            ACQUISITION_INTERVAL_MIN_MS as f64..=ACQUISITION_INTERVAL_MAX_MS as f64,
            move |app, v| profile.change(app, |c| c.interval_ms = v as u64),
        );
        let mut readback = self.check(
            Tr::AcquisitionReadback,
            config.read_after_write,
            caps.read_after_write,
            move |app| profile.change(app, |c| c.read_after_write = !c.read_after_write),
        );
        let limited = !caps.read_after_write
            || !caps.subscription
            || !caps.fresh_source
            || !caps.cache_allowed;
        if limited && matches!(profile, Profile::Connection(_)) {
            readback = readback.help(tr(lang, Tr::AcquisitionUnsupported));
        }
        body = body
            .child(line().child(mode.shrink()).child(source.shrink()))
            .child(
                line().items_end().child(interval.shrink()).child(
                    col()
                        .w_full()
                        .shrink()
                        .min_h(self.k.text_size(28.0))
                        .justify_center()
                        .child(readback),
                ),
            );
        if limited && matches!(profile, Profile::Session) {
            body = body.child(self.note(tr(lang, Tr::AcquisitionUnsupported)));
        }
        body
    }

    pub(super) fn acquisition(&mut self) -> Dialog {
        let lang = self.lang;
        let app = &self.s.app;
        let d = &app.dialogs.acquisition;
        let close = |app: &mut App| app.dialogs.acquisition.open = false;
        let dialog = self.dialog("acquisition", tr(lang, Tr::AcquisitionEdit), close);
        let mut actions = footer().child(self.action(Tr::Cancel, true, close));
        let Some(view) = app.sessions.iter().find(|view| Some(view.id) == d.session) else {
            return dialog
                .child(self.error(tr(lang, Tr::AcquisitionEpochChanged)))
                .footer(actions);
        };
        let mut body = stack()
            .child(self.heading(Tr::AcquisitionActive))
            .child(self.note(view.endpoint().display_name()));
        if let Some(config) = &view.endpoint().acquisition {
            body = body
                .child(self.note(format!(
                    "{} · {} · {} {}",
                    tr(lang, mode_label(config.update_mode)),
                    tr(lang, freshness_label(config.poll_freshness)),
                    tr(lang, Tr::AcquisitionRequestedInterval),
                    config.interval_ms
                )))
                .child(self.note(format!(
                    "{} · {}",
                    tr(lang, Tr::AcquisitionReadback),
                    tr(
                        lang,
                        if config.read_after_write {
                            Tr::Yes
                        } else {
                            Tr::No
                        }
                    )
                )));
        } else {
            body = body.child(self.note(tr(lang, Tr::AcquisitionLegacy)));
        }
        body = body
            .child(self.heading(Tr::AcquisitionDraft))
            .child(self.profile(Profile::Session, view.protocol()));
        if let Some(error) = &d.error {
            body = body.child(self.error(error));
        }
        if let Some(ua) = view.ua() {
            body = body
                .child(self.heading(Tr::UaNegotiatedHeading))
                .child(self.note(tr(lang, Tr::UaSamplingDefaultHint)));
            let unknown = tr(lang, Tr::UaNegotiatedUnknown);
            if ua.negotiated.is_empty() {
                body = body.child(self.note(unknown));
            }
            for (index, sub) in ua.negotiated.iter().enumerate() {
                let revised = sub.revised.as_ref();
                let publishing = revised
                    .map(|v| v.publishing_ms.to_string())
                    .unwrap_or_else(|| unknown.into());
                let lifetime = revised
                    .map(|v| v.lifetime.to_string())
                    .unwrap_or_else(|| unknown.into());
                let keepalive = revised
                    .map(|v| v.keepalive.to_string())
                    .unwrap_or_else(|| unknown.into());
                body = body
                    .child(self.note(fmt(
                        lang,
                        Tr::UaPublishingFacts,
                        &[&sub.requested_publishing_ms, &publishing],
                    )))
                    .child(self.note(fmt(
                        lang,
                        Tr::UaSubscriptionCounts,
                        &[
                            &sub.requested_lifetime,
                            &lifetime,
                            &sub.requested_keepalive,
                            &keepalive,
                        ],
                    )));
                if revised.is_some_and(|v| !v.valid) {
                    body = body.child(self.error(tr(lang, Tr::UaRevisedInvalid)));
                }
                if !sub.items.is_empty() {
                    let session = view.id;
                    let font = self.k.ty.small;
                    let color = self.k.c.text_base;
                    body = body.child(
                        col()
                            .w_full()
                            .key(format!("monitored-{index}"))
                            .h((sub.items.len() as f32 * TABLE_ROW_HEIGHT)
                                .min(BOTTOM_PANEL_MIN_HEIGHT))
                            .growth(GrowthSpec::default())
                            .virtual_rows::<State>(
                                sub.items.len(),
                                TABLE_ROW_HEIGHT,
                                |_, i| i.to_string().into(),
                                move |s, i| {
                                    let Some(item) = s
                                        .app
                                        .sessions
                                        .iter()
                                        .find(|view| view.id == session)
                                        .and_then(|v| v.ua())
                                        .and_then(|u| u.negotiated.get(index))
                                        .and_then(|sub| sub.items.get(i))
                                    else {
                                        return el();
                                    };
                                    let facts = fmt(
                                        s.app.lang(),
                                        Tr::UaSamplingFacts,
                                        &[
                                            &item.key,
                                            &item.requested_sampling_ms,
                                            &item.revised_sampling_ms,
                                            &item.requested_queue_size,
                                            &item.revised_queue_size,
                                        ],
                                    );
                                    text(facts.clone()).font(font).color(color).help(facts)
                                },
                            ),
                    );
                }
            }
        }
        actions = actions
            .child(self.action(Tr::AcquisitionApplyNext, true, |app| {
                app.apply_acquisition_editor(false);
            }))
            .child(self.action(Tr::AcquisitionApplyReconnect, true, |app| {
                app.apply_acquisition_editor(true);
            }));
        dialog.child(body).footer(actions)
    }

    pub(super) fn options(&mut self) -> Dialog {
        let lang = self.lang;
        let language = self.s.dialogs.language.unwrap_or(lang);
        let languages = Lang::ALL
            .into_iter()
            .map(|l| (l, l.endonym().into()))
            .collect();
        let themes = [
            (Theme::System, Tr::ThemeSystem),
            (Theme::Light, Tr::ThemeLight),
            (Theme::Dark, Tr::ThemeDark),
        ]
        .into_iter()
        .map(|(v, t)| (v, tr(lang, t).into()))
        .collect();
        let d = &self.s.app.dialogs.options.draft;
        let close = |app: &mut App| app.dialogs.options.open = false;
        let body = stack()
            .child(self.heading(Tr::DisplayOptions))
            .child(self.select_in(
                "language",
                Tr::MenuLanguage,
                Some(&language),
                None,
                languages,
                |s, v| s.dialogs.language = Some(v),
            ))
            .child(
                self.select("theme", Tr::ThemeTitle, Some(&d.theme), themes, |app, v| {
                    app.dialogs.options.draft.theme = v
                }),
            )
            .child(self.check(Tr::ShowColorsCheck, d.show_colors, true, |app| {
                let d = &mut app.dialogs.options.draft;
                d.show_colors = !d.show_colors;
            }))
            .child(
                self.check(Tr::ConfirmWriteCheck, d.confirm_write, true, |app| {
                    let d = &mut app.dialogs.options.draft;
                    d.confirm_write = !d.confirm_write;
                }),
            )
            .child(self.number(
                "update-interval",
                Tr::UpdateInterval,
                d.update_interval_secs as f64,
                UPDATE_INTERVAL_MIN_SECS as f64..=UPDATE_INTERVAL_MAX_SECS as f64,
                |app, v| app.dialogs.options.draft.update_interval_secs = v as u64,
            ))
            .child(
                self.check(Tr::AutoReconnectCheck, d.auto_reconnect, true, |app| {
                    let d = &mut app.dialogs.options.draft;
                    d.auto_reconnect = !d.auto_reconnect;
                }),
            )
            .child(self.note(tr(lang, Tr::AutoReconnectWarn)))
            .child(self.heading(Tr::AdvancedTitle))
            .child(self.number(
                "operation-timeout",
                Tr::OpTimeoutLabel,
                d.operation_timeout_secs as f64,
                OPERATION_TIMEOUT_MIN_SECS as f64..=OPERATION_TIMEOUT_MAX_SECS as f64,
                |app, v| app.dialogs.options.draft.operation_timeout_secs = v as u64,
            ))
            .child(self.number(
                "test-interval",
                Tr::TestIntervalLabel,
                d.test_interval_secs as f64,
                TEST_INTERVAL_MIN_SECS as f64..=TEST_INTERVAL_MAX_SECS as f64,
                |app, v| app.dialogs.options.draft.test_interval_secs = v as u64,
            ))
            .child(self.number(
                "deadband",
                Tr::DeadbandLabel,
                d.ua_deadband,
                0.0..=UA_DEADBAND_MAX,
                |app, v| app.dialogs.options.draft.ua_deadband = v,
            ))
            .child(self.note(tr(lang, Tr::DeadbandHint)))
            .child(
                self.check(Tr::DiagnosticTraceCheck, d.diagnostic_trace, true, |app| {
                    let d = &mut app.dialogs.options.draft;
                    d.diagnostic_trace = !d.diagnostic_trace;
                }),
            )
            .child(self.note(tr(lang, Tr::DiagnosticTraceHint)));
        let retry = self.s.app.settings_save_error.is_some();
        let action = if self.s.app.settings.save_blocked {
            Tr::Apply
        } else if retry {
            Tr::UpdateRetry
        } else {
            Tr::Save
        };
        let actions = footer()
            .child(self.action(if retry { Tr::Close } else { Tr::Cancel }, true, close))
            .child(
                self.action_variant(action, ButtonVariant::Submit, true, move |app| {
                    app.settings.set_lang(language);
                    app.apply_options();
                }),
            );
        self.dialog("options", tr(lang, Tr::OptionsTitle), close)
            .child(body)
            .footer(self.settings_footer(actions))
    }

    pub(super) fn settings_footer(&self, actions: El) -> El {
        let Some(error) = &self.s.app.settings_save_error else {
            return actions;
        };
        let message = fmt(self.lang, Tr::SettingsInMemory, &[error]);
        col()
            .w_full()
            .child(
                self.error(&message)
                    .px(f32::from(WINDOW_MARGIN))
                    .key("settings-save-error")
                    .role("alert"),
            )
            .child(actions)
    }
}
