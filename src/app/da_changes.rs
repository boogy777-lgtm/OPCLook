//! Changes to a DA group are committed by the worker's per-key replies.
//! A pending Add precedes Remove on the session FIFO; no second registration
//! is sent if the operator repeats the action while waiting.
use super::*;
use crate::bff::model::BackendMsg;
use std::collections::HashMap;

fn outcomes(
    results: Vec<(ItemKey, Result<(), BackendMsg>)>,
) -> HashMap<ItemKey, Result<(), BackendMsg>> {
    let mut by_key = HashMap::with_capacity(results.len());
    for (key, result) in results {
        by_key
            .entry(key)
            .and_modify(|r| {
                *r = Err(BackendMsg::DaOutcomeUnknown {
                    cause: Box::new(BackendMsg::ItemNoResult),
                })
            })
            .or_insert(result);
    }
    by_key
}

impl App {
    pub(super) fn remove_da(
        &mut self,
        session: SessionId,
        mut keys: Vec<ItemKey>,
        local: &mut HashSet<ItemKey>,
    ) {
        let connected = self
            .session(session)
            .is_some_and(|v| v.state == SessionState::Connected);
        keys.retain(|key| {
            let Some(row) = self.row_position(*key).and_then(|i| self.rows.get(i)) else {
                return false;
            };
            if !connected || (!row.pending && row.da_access_rights.is_none() && !row.da_unknown) {
                local.insert(*key);
                return false;
            }
            !row.removing && !row.da_unknown
        });
        if keys.is_empty() {
            return;
        }
        if self
            .send_with(
                session,
                Protocol::OpcDa,
                CommandKind::RemoveItems { keys: keys.clone() },
                PendingCtx::DaRemove(keys.clone()),
            )
            .is_some()
        {
            for key in keys {
                if let Some(row) = self.row_position(key).and_then(|i| self.rows.get_mut(i)) {
                    row.removing = true;
                }
            }
        }
    }

    pub(super) fn complete_da_remove(
        &mut self,
        session: SessionId,
        keys: Vec<ItemKey>,
        results: Vec<(ItemKey, Result<(), BackendMsg>)>,
    ) {
        let mut outcomes = outcomes(results);
        let mut removed = HashSet::new();
        for key in keys {
            let Some(row) = self
                .row_position(key)
                .and_then(|i| self.rows.get_mut(i))
                .filter(|r| r.session == session && r.removing)
            else {
                continue;
            };
            row.removing = false;
            match outcomes.remove(&key) {
                Some(Ok(())) => {
                    removed.insert(key);
                }
                error => {
                    let reason = error.and_then(Result::err).unwrap_or_else(|| {
                        BackendMsg::DaOutcomeUnknown {
                            cause: Box::new(BackendMsg::ItemNoResult),
                        }
                    });
                    row.da_unknown |= matches!(reason, BackendMsg::DaOutcomeUnknown { .. });
                    let name = row.display_name.clone();
                    let text = self.session_backend_text(session, &reason);
                    self.journal.error_l(Tr::DaChangeFailed, &[&name, &text]);
                }
            }
        }
        if !removed.is_empty() {
            self.selected_rows.retain(|key| !removed.contains(key));
            self.remove_rows(&removed);
            self.journal.info_l(Tr::RemovedSignals, &[&removed.len()]);
        }
    }
}

#[cfg(all(test, feature = "test-support"))]
mod tests {
    use super::*;
    use crate::bff::model::{Event, EventKind, Origin};

    fn registered() -> (App, SessionId, Vec<ItemKey>) {
        let mut app = App::new_test();
        let session = SessionId::FIRST;
        app.seed_session(session, EndpointSpec::da("", "Srv.Test"));
        let keys = (1..=4)
            .map(|i| app.seed_row(session, &i.to_string(), "tag", Value::I64(i)))
            .collect::<Vec<_>>();
        for row in &mut app.rows {
            row.da_access_rights = Some(1);
        }
        app.record_dispatches_for_test();
        app.tick_for_test();
        (app, session, keys)
    }

    fn success() -> Result<crate::bff::model::ItemInfo, BackendMsg> {
        Ok(crate::bff::model::ItemInfo {
            da_access_rights: Some(1),
            ua_binding: None,
            data_type: None,
            type_id: None,
            writable: false,
        })
    }

    #[test]
    fn ambiguous_registration_never_enters_the_schedule_or_consumes_a_late_value() {
        let (mut app, session, old) = registered();
        assert!(app.add_items(
            session,
            vec![("new1".into(), "X".into()), ("new2".into(), "Y".into())]
        ));
        let first = app.rows[4].key;
        let second = app.rows[5].key;
        let request = app
            .dispatched_for_test()
            .into_iter()
            .find(|cmd| matches!(cmd.kind, CommandKind::AddItems { .. }))
            .unwrap();
        app.on_event(Event {
            owner: session.into(),
            origin: Origin::Reply(request.request_id.unwrap()),
            kind: EventKind::AddItems {
                results: vec![
                    (first, success()),
                    (first, success()),
                    (old[0], Err(BackendMsg::InvalidItemHandle)),
                ],
            },
        });
        let items = &app.engine.session(session).unwrap().items;
        assert!(items.contains_key(&old[0]));
        assert!(!items.contains_key(&first) && !items.contains_key(&second));
        assert!(app.rows[4..].iter().all(|r| r.da_unknown && !r.pending));
        assert!(app.rows[0].da_access_rights.is_some());
        let mut late = crate::bff::model::DataValue::bad(BackendMsg::NoConnection);
        late.value = Value::I64(123);
        app.on_event(Event {
            owner: session.into(),
            origin: Origin::Session(app.engine.connection_id(session).unwrap()),
            kind: EventKind::Values {
                values: vec![(first, late)],
            },
        });
        assert!(matches!(app.rows[4].value, Value::Empty));
    }

    #[test]
    fn remove_commits_only_confirmed_da_keys_and_quarantines_missing_or_duplicate() {
        let (mut app, session, keys) = registered();
        app.selected_rows.extend(keys.iter().copied());
        app.remove_selected_rows();
        app.remove_selected_rows();
        let requests: Vec<_> = app
            .dispatched_for_test()
            .into_iter()
            .filter(|cmd| matches!(cmd.kind, CommandKind::RemoveItems { .. }))
            .collect();
        assert_eq!(requests.len(), 1);
        assert!(app.rows.iter().all(|row| row.removing));
        assert_eq!(app.engine.session(session).unwrap().items.len(), 4);
        app.on_event(Event {
            owner: session.into(),
            origin: Origin::Reply(requests[0].request_id.unwrap()),
            kind: EventKind::DaRemoved {
                results: vec![
                    (keys[0], Ok(())),
                    (keys[1], Err(BackendMsg::InvalidItemHandle)),
                    (keys[2], Ok(())),
                    (keys[2], Ok(())),
                ],
            },
        });
        assert_eq!(app.rows.len(), 3);
        assert!(app.rows.iter().all(|row| !row.removing));
        assert!(!app.rows[0].da_unknown);
        assert!(app.rows[1].da_unknown && app.rows[2].da_unknown);
        let items = &app.engine.session(session).unwrap().items;
        assert_eq!(items.len(), 3);
        assert!(!items.contains_key(&keys[0]));
        assert!(items.contains_key(&keys[1]));
    }
    #[test]
    fn reconnect_restores_only_previously_paused_registered_items() {
        let (mut app, session, keys) = registered();
        for row in &mut app.rows[..3] {
            row.paused = true;
        }
        let endpoint = app.session(session).unwrap().endpoint().clone();
        app.engine.manual_disconnect(session);
        app.mark_link_lost(session, None);
        // Dispatch after route preparation. This fixture has no host network service.
        let req = app
            .send(
                session,
                Protocol::OpcDa,
                CommandKind::Connect {
                    endpoint: endpoint.clone(),
                },
            )
            .unwrap();
        app.on_event(Event {
            owner: session.into(),
            origin: Origin::Reply(req),
            kind: EventKind::Connected {
                endpoint,
                info: BackendMsg::raw("test"),
            },
        });
        let add = app
            .dispatched_for_test()
            .into_iter()
            .rev()
            .find(|cmd| matches!(cmd.kind, CommandKind::AddItems { .. }))
            .unwrap();
        app.on_event(Event {
            owner: session.into(),
            origin: Origin::Reply(add.request_id.unwrap()),
            kind: EventKind::AddItems {
                results: keys
                    .iter()
                    .map(|&key| {
                        (
                            key,
                            if key == keys[2] {
                                Err(BackendMsg::InvalidItemHandle)
                            } else {
                                success()
                            },
                        )
                    })
                    .collect(),
            },
        });
        let active = app
            .dispatched_for_test()
            .into_iter()
            .rev()
            .find(|cmd| matches!(cmd.kind, CommandKind::DaActive { .. }))
            .unwrap();
        assert!(
            matches!(active.kind, CommandKind::DaActive{active:false,keys:ref sent} if sent == &keys[..2])
        );
        app.on_event(Event {
            owner: session.into(),
            origin: Origin::Reply(active.request_id.unwrap()),
            kind: EventKind::DaActive {
                active: false,
                results: vec![
                    (keys[0], Ok(())),
                    (keys[1], Err(BackendMsg::InvalidItemHandle)),
                ],
            },
        });
        assert!(app.rows[0].paused);
        assert!(!app.rows[1].paused);
        assert!(app.rows[2].da_access_rights.is_none());
        assert!(!app.rows[3].paused);
        assert!(app.rows.iter().all(|row| !row.pause_pending));
    }

    #[test]
    fn pending_pause_defers_background_reads_but_allows_explicit_refresh() {
        let (mut app, session, keys) = registered();
        app.selected_rows.extend(keys.iter().copied());
        app.set_selected_da_active(false);
        let now = Instant::now() + Duration::from_secs(60);
        assert!(app.engine.due(now, Duration::from_secs(1), None).is_empty());
        let refresh = app.engine.request_refresh(session, keys[1]);
        if !cfg!(windows) {
            assert_eq!(
                refresh,
                Err(opclook_engine::DemandError::UnsupportedFreshness)
            );
            return;
        }
        refresh.unwrap();
        let due = app.engine.due(now, Duration::from_secs(1), None);
        assert!(
            matches!(due.as_slice(), [opclook_engine::Due::Read { keys: read, .. }] if read == &[keys[1]])
        );
    }

    #[test]
    fn queued_remove_keeps_unknown_registration_and_retires_confirmed_key() {
        let (mut app, session, _) = registered();
        assert!(app.add_items(
            session,
            vec![("new1".into(), "X".into()), ("new2".into(), "Y".into())]
        ));
        let first = app.rows[4].key;
        let second = app.rows[5].key;
        app.selected_rows.extend([first, second]);
        app.remove_selected_rows();
        let commands = app.dispatched_for_test();
        let add = commands
            .iter()
            .find(|c| matches!(c.kind, CommandKind::AddItems { .. }))
            .unwrap();
        let remove = commands
            .iter()
            .find(|c| matches!(c.kind, CommandKind::RemoveItems { .. }))
            .unwrap();
        let uncertain = || BackendMsg::DaOutcomeUnknown {
            cause: Box::new(BackendMsg::ItemNoResult),
        };
        app.on_event(Event {
            owner: session.into(),
            origin: Origin::Reply(add.request_id.unwrap()),
            kind: EventKind::AddItems {
                results: vec![(first, success()), (second, Err(uncertain()))],
            },
        });
        assert!(app.rows[4..].iter().all(|row| row.removing));
        app.on_event(Event {
            owner: session.into(),
            origin: Origin::Reply(remove.request_id.unwrap()),
            kind: EventKind::DaRemoved {
                results: vec![(first, Ok(())), (second, Err(uncertain()))],
            },
        });
        assert!(app.row_position(first).is_none());
        let remaining = app.row_position(second).unwrap();
        assert!(app.rows[remaining].da_unknown);
        assert_eq!(app.engine.session(session).unwrap().items.len(), 4);
    }

    #[test]
    fn pause_is_per_key_and_resume_requests_one_fresh_value() {
        let (mut app, session, keys) = registered();
        app.selected_rows.extend([keys[0], keys[1]]);
        app.set_selected_da_active(false);
        app.set_selected_da_active(false);
        let id = |app: &App, active: bool| {
            app.dispatched_for_test()
                .into_iter()
                .find_map(|cmd| match cmd.kind {
                    CommandKind::DaActive { active: state, .. } if active == state => {
                        cmd.request_id
                    }
                    _ => None,
                })
                .unwrap()
        };
        app.on_event(Event {
            owner: session.into(),
            origin: Origin::Reply(id(&app, false)),
            kind: EventKind::DaActive {
                active: false,
                results: vec![
                    (keys[0], Ok(())),
                    (keys[1], Err(BackendMsg::InvalidItemHandle)),
                ],
            },
        });
        assert!(app.rows[0].paused);
        assert!(!app.rows[1].paused);
        let now = Instant::now() + Duration::from_secs(60);
        let due = app.engine.due(now, Duration::from_secs(1), None);
        let opclook_engine::Due::Read {
            keys: due_keys,
            permit,
            ..
        } = &due[0]
        else {
            panic!("expected poll")
        };
        assert!(!due_keys.contains(&keys[0]));
        assert!(due_keys.contains(&keys[1]));
        let request = app
            .engine
            .send_due_read(
                session,
                Protocol::OpcDa,
                due_keys.clone(),
                *permit,
                PendingCtx::None,
            )
            .unwrap();
        app.on_event(Event {
            owner: session.into(),
            origin: Origin::Reply(request),
            kind: EventKind::Values { values: vec![] },
        });
        app.on_event(Event {
            owner: session.into(),
            origin: Origin::Session(app.engine.connection_id(session).unwrap()),
            kind: EventKind::Values {
                values: vec![(
                    keys[0],
                    crate::bff::model::DataValue::bad(BackendMsg::NoConnection),
                )],
            },
        });
        assert!(matches!(app.rows[0].value, Value::I64(1)));
        app.set_selected_da_active(true);
        app.on_event(Event {
            owner: session.into(),
            origin: Origin::Reply(id(&app, true)),
            kind: EventKind::DaActive {
                active: true,
                results: vec![(keys[0], Ok(()))],
            },
        });
        assert!(!app.rows[0].paused);
        let due = app
            .engine
            .due(Instant::now(), Duration::from_secs(60), None);
        assert!(
            matches!(due.as_slice(), [opclook_engine::Due::Read{ keys: read, .. }] if read==&[keys[0]])
        );
        assert!(
            app.dispatched_for_test()
                .iter()
                .all(|cmd| !matches!(cmd.kind, CommandKind::Write { .. }))
        );
    }
}

impl Row {
    pub(crate) fn can_set_active(&self, active: bool) -> bool {
        self.paused == active
            && self.da_access_rights.is_some()
            && !self.pending
            && !self.removing
            && !self.pause_pending
            && !self.da_unknown
    }
}

impl App {
    pub(crate) fn set_selected_da_active(&mut self, active: bool) {
        let Some(session) = self.active_session.filter(|&s| {
            self.session(s).is_some_and(|v| {
                v.protocol() == Protocol::OpcDa && v.state == SessionState::Connected
            })
        }) else {
            return;
        };
        let keys = self
            .visible_row_positions()
            .iter()
            .filter_map(|&i| self.rows.get(i))
            .filter(|r| {
                r.session == session
                    && self.selected_rows.contains(&r.key)
                    && r.can_set_active(active)
            })
            .map(|r| r.key)
            .collect();
        self.send_active(session, keys, active);
    }

    pub(super) fn send_active(&mut self, session: SessionId, keys: Vec<ItemKey>, active: bool) {
        if keys.is_empty() {
            return;
        }
        let sent = self
            .send_with(
                session,
                Protocol::OpcDa,
                CommandKind::DaActive {
                    keys: keys.clone(),
                    active,
                },
                PendingCtx::DaActive {
                    keys: keys.clone(),
                    active,
                },
            )
            .is_some();
        for key in keys {
            if let Some(row) = self.row_position(key).and_then(|i| self.rows.get_mut(i)) {
                row.pause_pending = sent;
                if !sent && !active {
                    row.paused = false;
                }
            }
        }
    }

    pub(super) fn complete_da_active(
        &mut self,
        session: SessionId,
        keys: Vec<ItemKey>,
        active: bool,
        results: Vec<(ItemKey, Result<(), BackendMsg>)>,
    ) {
        let mut outcomes = outcomes(results);
        for key in keys {
            let Some(row) = self
                .row_position(key)
                .and_then(|i| self.rows.get_mut(i))
                .filter(|r| r.session == session && r.pause_pending)
            else {
                continue;
            };
            row.pause_pending = false;
            match outcomes.remove(&key) {
                Some(Ok(())) => {
                    row.paused = !active;
                    row.da_awaiting_sample = true;
                }
                error => {
                    let reason = error.and_then(Result::err).unwrap_or_else(|| {
                        BackendMsg::DaOutcomeUnknown {
                            cause: Box::new(BackendMsg::ItemNoResult),
                        }
                    });
                    row.da_unknown |= matches!(reason, BackendMsg::DaOutcomeUnknown { .. });
                    if !active && !row.da_unknown {
                        // A failed restore leaves the new item active.
                        row.paused = false;
                    }
                    let name = row.display_name.clone();
                    let text = self.session_backend_text(session, &reason);
                    self.journal.error_l(Tr::DaChangeFailed, &[&name, &text]);
                }
            }
        }
    }
}
