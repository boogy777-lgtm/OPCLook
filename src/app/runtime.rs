use super::*;
#[cfg(test)]
use crate::bff::model::Operation;
use crate::bff::model::{CommandKind, Protocol, SessionId};
use std::time::{Duration, Instant};

impl App {
    /// UA-only: tell the worker the publishing interval (mirrors the app update
    /// interval) and the absolute deadband to use for the push subscription. Sent
    /// on every connect so a recreated session re-creates the subscription with
    /// the current values.
    pub(super) fn configure_ua_subscription(&mut self, session: SessionId) {
        let profile = self
            .session(session)
            .and_then(|view| view.endpoint().acquisition.as_ref());
        if profile.is_some_and(|c| c.update_mode == crate::bff::model::UpdateMode::Poll) {
            return;
        }
        let interval_ms = profile
            .map(|c| c.interval_ms)
            .unwrap_or_else(|| self.settings.view.options.update_interval_ms());
        self.send_ua_subscription(session, interval_ms);
    }

    pub(super) fn send_ua_subscription(&mut self, session: SessionId, interval_ms: u64) {
        let deadband = self.settings.view.options.ua_deadband;
        self.send(
            session,
            Protocol::OpcUa,
            CommandKind::ConfigureUaSubscription {
                publishing_interval_ms: interval_ms,
                deadband,
            },
        );
    }
    /// Ask Engine to expire requests; ordinary correlated events update the UI.
    pub(super) fn expire_pending_requests(&mut self, now: Instant) -> bool {
        self.engine
            .expire_requests(now, self.settings.view.options.operation_timeout_secs);
        self.poll_events()
    }

    pub(super) fn tick(&mut self) -> bool {
        self.tick_at(Instant::now())
    }

    pub(super) fn tick_at(&mut self, now: Instant) -> bool {
        let mut changed = self.expire_pending_requests(now);
        let options = &self.settings.view.options;
        let interval = Duration::from_secs(
            options
                .update_interval_secs
                .max(crate::constants::UPDATE_INTERVAL_MIN_SECS),
        );
        let test_interval = Duration::from_secs(
            options
                .test_interval_secs
                .max(crate::constants::TEST_INTERVAL_MIN_SECS),
        );
        self.engine.set_auto_reconnect(options.auto_reconnect);

        let test_interval =
            (self.settings.view.options.test_interval_secs > 0).then_some(test_interval);
        for work in self.engine.due(now, interval, test_interval) {
            changed = true;
            match work {
                opclook_engine::Due::Read {
                    session,
                    protocol,
                    keys,
                    permit,
                } => {
                    self.project_session(session);
                    if self
                        .send_with_permit(
                            session,
                            protocol,
                            CommandKind::Read { keys },
                            PendingCtx::None,
                            Some(permit),
                        )
                        .is_none()
                    {
                        self.project_session(session);
                    }
                }
                opclook_engine::Due::ReadUnavailable { .. } => {
                    self.journal.error_l(Tr::RequestIdsExhausted, &[]);
                    self.status = tr(self.lang(), Tr::RequestIdsExhausted).to_string();
                }
                opclook_engine::Due::Test { session, protocol } => {
                    self.project_session(session);
                    self.send(session, protocol, CommandKind::Test);
                }
                opclook_engine::Due::Reconnect { session } => {
                    self.project_session(session);
                    self.attempt_auto_reconnect(session, now);
                }
            }
        }
        changed |= self.pump_tree_browses();
        changed |= self.pump_ua_schema(now);
        changed
    }
}

/// How long a request may stay unanswered. The configured operation timeout
/// applies to everything; connecting and the discovery/search operations are
/// legitimately slow (retries, several endpoints), so they get at least 45 s,
/// and nothing expires sooner than 5 s whatever the setting says.
#[cfg(test)]
pub(super) fn request_timeout(operation: Operation, configured_secs: u64) -> Duration {
    opclook_engine::request_timeout(operation, configured_secs)
}
