//! Lifetime of a logical UA item spans more than one transport connection.
//! Only the Engine assigns expectations and stamps queued writes. The SDK
//! adapter owns namespace and attribute reads and verifies the stamp again.
use super::*;
use opclook_contract::model::{ItemInfo, ItemSpec, QualityKind, UaBinding};

#[derive(Clone, Debug)]
struct Registration {
    item_id: String,
    baseline: Option<std::sync::Arc<UaBinding>>,
    needs_sample: bool,
    writable: bool,
}

#[derive(Clone, Default, Debug)]
pub(super) struct UaLifecycle {
    // Sparse user keys, scoped by SessionRuntime. Never size a Vec by a key.
    desired: HashMap<ItemKey, Registration>,
}

impl UaLifecycle {
    pub(super) fn prepare(
        &self,
        items: &mut [ItemSpec],
        revision: u64,
    ) -> Result<(), DispatchError> {
        let mut available =
            constants::MAX_ITEM_KEYS_PER_CONNECTION.saturating_sub(self.desired.len());
        for item in items {
            item.ua_revision = revision;
            if let Some(old) = self.desired.get(&item.key) {
                // A missing first reply is not permission to bind a replacement.
                item.ua_expected = Some(old.baseline.clone().unwrap_or_default());
            } else {
                available = available
                    .checked_sub(1)
                    .ok_or(DispatchError::ItemKeyLimit)?;
                item.ua_expected = None;
            }
        }
        Ok(())
    }

    pub(super) fn registering(&mut self, items: &[ItemSpec]) {
        for item in items {
            let entry = self
                .desired
                .entry(item.key)
                .or_insert_with(|| Registration {
                    item_id: item.item_id.clone(),
                    baseline: None,
                    needs_sample: false,
                    writable: false,
                });
            entry.needs_sample = item.ua_expected.is_some();
            entry.writable = false;
        }
    }

    pub(super) fn registered(&mut self, key: ItemKey, info: &ItemInfo) {
        if let Some(item) = self.desired.get_mut(&key) {
            if item.baseline.is_none() {
                item.baseline.clone_from(&info.ua_binding);
            }
            item.writable = info.writable && item.baseline == info.ua_binding;
        }
    }

    pub(super) fn retire(&mut self, key: ItemKey) {
        self.desired.remove(&key);
    }

    pub(super) fn suspend(&mut self) {
        for item in self.desired.values_mut() {
            item.needs_sample = true;
            item.writable = false;
        }
    }

    pub(super) fn observe(&mut self, key: ItemKey, quality: QualityKind) {
        if let Some(item) = self.desired.get_mut(&key) {
            item.needs_sample = quality != QualityKind::Good;
        }
    }

    pub(super) fn access(&mut self, key: ItemKey, access: Option<u8>) {
        if let Some(item) = self.desired.get_mut(&key) {
            item.writable = access.is_some_and(|level| level & 2 != 0);
        }
    }
}

impl SessionRuntime {
    pub fn ua_write_blocked(&self, key: ItemKey) -> bool {
        self.recovery_blocked.contains(&key)
            || self
                .ua_lifecycle
                .desired
                .get(&key)
                .is_some_and(|r| r.needs_sample || !r.writable || !self.items.contains_key(&key))
    }

    /// The caller can project a table, but it never chooses a new address for a
    /// previous key. Only an explicit Remove retires the captured identity.
    pub fn ua_restore_items(&self) -> Vec<ItemSpec> {
        let mut items: Vec<_> = self
            .ua_lifecycle
            .desired
            .iter()
            .map(|(&key, item)| ItemSpec {
                ua_revision: 0,
                key,
                item_id: item.item_id.clone(),
                ua_expected: None,
            })
            .collect();
        items.sort_unstable_by_key(|item| item.key);
        items
    }

    pub fn ua_recovering(&self) -> bool {
        self.endpoint.protocol == Protocol::OpcUa
            && self.state == SessionState::Connected
            && matches!(
                self.ua_recovery_phase,
                UaRecoveryPhase::Lost | UaRecoveryPhase::Reconciling | UaRecoveryPhase::Stopped
            )
    }
}

impl<C> Engine<C> {
    pub(super) fn cancel_ua_probes(&mut self, id: SessionId) {
        let probes: Vec<_> = self
            .requests
            .iter()
            .filter_map(|(&(owner, request), p)| {
                (owner == Owner::Session(id) && p.operation == Operation::Test).then_some(request)
            })
            .collect();
        for request in probes {
            self.discard_pending(id, request);
        }
    }

    /// Consume a due retry once. Manual Disconnect, removal or a racing Connect
    /// makes a previously issued Due harmless. No write request is carried over.
    pub fn retry_ua(
        &mut self,
        id: SessionId,
        now: Instant,
        ctx: C,
    ) -> Result<Option<RequestId>, DispatchError> {
        let Some(view) = self.sessions.get(&id) else {
            return Ok(None);
        };
        if !self.auto_reconnect
            || view.endpoint.protocol != Protocol::OpcUa
            || view.state != SessionState::Disconnected
            || !matches!(view.reconnect, ReconnectState::Waiting { at, .. } if now >= at)
        {
            return Ok(None);
        }
        let endpoint = view.endpoint.clone();
        let Some(next) = self.next else {
            self.stop_reconnect(id);
            return Err(DispatchError::Exhausted);
        };
        // Test timeouts can end a connection before its actor has stopped.
        // The UA host chains the next Connect behind the previous actor.
        if view.ua_recovery_phase != UaRecoveryPhase::Stopped
            && let Err(cause) = self.disconnect_untracked(id, Protocol::OpcUa)
        {
            self.stop_reconnect(id);
            self.next = next.successor();
            return Err(DispatchError::Closed {
                request_id: next,
                cause,
            });
        }
        // Old correlations may never authorize an operation in the next epoch.
        let cancelled = self.invalidate_session_requests(id);
        if !cancelled.is_empty() {
            self.invalidated.entry(id).or_default().extend(cancelled);
        }
        self.send(id, Protocol::OpcUa, CommandKind::Connect { endpoint }, ctx)
            .map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opclook_contract::model::{UaRecoveryMode, UaRecoveryState};

    fn connected() -> (Engine<()>, RequestId) {
        let mut engine = Engine::default();
        engine.test_skip_dispatch = true;
        engine.set_auto_reconnect(true);
        let sid = SessionId::FIRST;
        let endpoint = EndpointSpec::ua("opc.tcp://localhost:4840/");
        let connection = engine
            .send(
                sid,
                Protocol::OpcUa,
                CommandKind::Connect {
                    endpoint: endpoint.clone(),
                },
                (),
            )
            .unwrap();
        engine
            .accept(&Event {
                owner: sid.into(),
                origin: Origin::Reply(connection),
                kind: EventKind::Connected {
                    endpoint,
                    info: BackendMsg::raw("test"),
                },
            })
            .unwrap();
        (engine, connection)
    }

    fn transition(connection: RequestId, revision: u64, state: UaRecoveryState) -> Event {
        Event {
            owner: SessionId::FIRST.into(),
            origin: Origin::UaSession {
                connection,
                revision,
            },
            kind: EventKind::UaRecovery { state },
        }
    }

    #[test]
    fn sdk_owns_short_recovery_even_when_a_server_test_was_outstanding() {
        let (mut engine, connection) = connected();
        let sid = SessionId::FIRST;
        let probe = engine
            .send(sid, Protocol::OpcUa, CommandKind::Test, ())
            .unwrap();
        engine
            .accept(&transition(
                connection,
                1,
                UaRecoveryState::ConnectionLost { status: 1 },
            ))
            .unwrap();
        assert!(!engine.has_pending(sid, probe));
        assert!(
            engine
                .send(sid, Protocol::OpcUa, CommandKind::Test, ())
                .is_err()
        );
        engine
            .accept(&transition(
                connection,
                2,
                UaRecoveryState::Reconnected {
                    mode: UaRecoveryMode::ReactivatedSession,
                },
            ))
            .unwrap();
        engine
            .accept(&transition(
                connection,
                2,
                UaRecoveryState::Reconciled {
                    missing: vec![],
                    ambiguous: false,
                },
            ))
            .unwrap();
        assert!(
            engine
                .accept(&Event {
                    owner: sid.into(),
                    origin: Origin::Reply(probe),
                    kind: EventKind::Error {
                        operation: Operation::Test,
                        message: BackendMsg::NoConnection
                    }
                })
                .is_err()
        );
        assert_eq!(engine.session(sid).unwrap().state, SessionState::Connected);
        assert_eq!(engine.connection_id(sid), Some(connection));
    }

    #[test]
    fn terminal_handoff_is_single_use_and_manual_disconnect_wins() {
        let sid = SessionId::FIRST;
        let now = Instant::now();
        let (mut engine, c) = connected();
        let terminal = transition(c, 1, UaRecoveryState::Stopped { status: 1 });
        engine.accept_at(&terminal, now).unwrap();
        let disconnected = Event {
            owner: sid.into(),
            origin: Origin::Session(c),
            kind: EventKind::Disconnected {
                reason: BackendMsg::NoConnection,
            },
        };
        engine.accept_at(&disconnected, now).unwrap();
        assert!(engine.accept_at(&disconnected, now).is_err());
        let later = now + Duration::from_secs(10);
        assert!(engine.retry_ua(sid, now, ()).unwrap().is_none());
        engine.set_auto_reconnect(false);
        assert!(engine.retry_ua(sid, later, ()).unwrap().is_none());
        engine.set_auto_reconnect(true);
        let new = engine.retry_ua(sid, later, ()).unwrap().unwrap();
        assert_ne!(new, c);
        assert!(engine.retry_ua(sid, later, ()).unwrap().is_none());
        assert!(engine.accept_at(&terminal, later).is_err());
        engine
            .accept_at(
                &transition(new, 1, UaRecoveryState::Stopped { status: 2 }),
                later,
            )
            .unwrap();
        assert!(!engine.has_pending(sid, new));
        assert_eq!(engine.session(sid).unwrap().reconnect.attempt(), 2);
        engine.manual_disconnect(sid);
        assert!(
            engine
                .retry_ua(sid, later + Duration::from_secs(10), ())
                .unwrap()
                .is_none()
        );
        engine.remove_session(sid);
        assert!(engine.retry_ua(sid, later, ()).unwrap().is_none());
    }

    #[test]
    fn unverified_or_stale_registration_cannot_be_authorized_by_a_readd() {
        let mut view =
            SessionRuntime::new(EndpointSpec::ua("opc.tcp://localhost:4840"), Instant::now());
        let key = ItemKey::new(u32::MAX).unwrap();
        let mut items = vec![ItemSpec {
            ua_revision: 0,
            key,
            item_id: "ns=2;s=A".into(),
            ua_expected: None,
        }];
        view.ua_lifecycle.registering(&items);
        view.ua_lifecycle.prepare(&mut items, 0).unwrap();
        assert_eq!(items[0].ua_expected, Some(UaBinding::default().into()));
        let identity = UaBinding {
            identifier: "ns=2;s=A".into(),
            ..Default::default()
        };
        let info = ItemInfo {
            da_access_rights: None,
            data_type: None,
            type_id: None,
            writable: true,
            ua_binding: Some(identity.clone().into()),
        };
        view.ua_lifecycle.registered(key, &info);
        view.items.insert(key, false);
        view.ua_lifecycle.suspend();
        let mut items = view.ua_restore_items();
        view.ua_lifecycle.prepare(&mut items, 2).unwrap();
        assert_eq!(items[0].ua_revision, 2);
        assert_eq!(items[0].ua_expected.as_deref(), Some(&identity));
        view.ua_lifecycle.registering(&items);
        view.ua_lifecycle.registered(key, &info);
        assert!(view.ua_write_blocked(key));
        view.ua_lifecycle.observe(key, QualityKind::Uncertain);
        assert!(view.ua_write_blocked(key));
        view.ua_lifecycle.observe(key, QualityKind::Good);
        assert!(!view.ua_write_blocked(key));
        view.ua_lifecycle.retire(key);
        assert!(view.ua_restore_items().is_empty());
    }
}
