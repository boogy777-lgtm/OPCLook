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
}
