//! Only an explicit operator action starts a request. Each entry is bounded
//! by the SDK adapter's whitelist and text limits, independent of Watch size.
use super::*;
use crate::bff::model::DaProperty;
use std::collections::VecDeque;

const LIMIT: usize = 32;

#[derive(Default)]
pub(super) struct Cache(VecDeque<Entry>);
struct Entry {
    session: SessionId,
    epoch: RequestId,
    key: ItemKey,
    state: PropertyState,
}
enum PropertyState {
    Pending(RequestId),
    Ready(Result<Vec<DaProperty>, String>),
}

impl Cache {
    pub(super) fn clear_session(&mut self, id: SessionId) {
        self.0.retain(|e| e.session != id);
    }
    pub(super) fn remove(&mut self, keys: &HashSet<ItemKey>) {
        self.0.retain(|e| !keys.contains(&e.key));
    }
}

impl App {
    pub(crate) fn da_properties(&self, key: ItemKey) -> Option<Result<&[DaProperty], &str>> {
        let session = self.active_session?;
        let epoch = self.engine.connection_id(session)?;
        let entry = self
            .properties
            .0
            .iter()
            .find(|e| e.session == session && e.epoch == epoch && e.key == key)?;
        Some(match &entry.state {
            PropertyState::Pending(_) => Err(tr(self.lang(), Tr::PropertyPending)),
            PropertyState::Ready(Ok(values)) => Ok(values),
            PropertyState::Ready(Err(error)) => Err(error),
        })
    }

    pub(crate) fn request_da_properties(&mut self, key: ItemKey) {
        let Some(session) = self.active_session else {
            return;
        };
        let Some(epoch) = self.engine.connection_id(session) else {
            return;
        };
        if !self
            .session(session)
            .is_some_and(|s| s.protocol() == Protocol::OpcDa && s.state == SessionState::Connected)
        {
            return;
        }
        let Some(row) = self
            .row_position(key)
            .and_then(|i| self.rows.get(i))
            .filter(|r| {
                r.session == session
                    && r.da_access_rights.is_some()
                    && r.registration_guard().is_none()
            })
        else {
            self.journal.warn_l(Tr::InvalidItemHandle, &[]);
            return;
        };
        let entries = &mut self.properties.0;
        if let Some(i) = entries
            .iter()
            .position(|e| e.session == session && e.key == key && e.epoch == epoch)
        {
            // Do not retry failed reads on render. An explicit action can retry them.
            if !entries
                .get(i)
                .is_some_and(|e| matches!(e.state, PropertyState::Ready(Err(_))))
            {
                return;
            }
            entries.remove(i);
        }
        if entries.len() >= LIMIT {
            let Some(i) = entries
                .iter()
                .position(|e| matches!(e.state, PropertyState::Ready(_)))
            else {
                self.journal.warn_l(Tr::ReadBusy, &[]);
                return;
            };
            entries.remove(i);
        }
        let item_id = row.item_id.clone();
        let locale = match self.lang() {
            Lang::Ru => 0x419,
            Lang::En => 0x409,
            Lang::Zh => 0x804,
        };
        if let Some(request) = self.send_with(
            session,
            Protocol::OpcDa,
            CommandKind::DaProperties {
                key,
                item_id,
                locale,
            },
            PendingCtx::Properties(key),
        ) {
            self.properties.0.push_back(Entry {
                session,
                epoch,
                key,
                state: PropertyState::Pending(request),
            });
        }
    }

    pub(super) fn complete_properties(
        &mut self,
        session: SessionId,
        key: ItemKey,
        request: Option<RequestId>,
        result: Result<Vec<DaProperty>, String>,
    ) {
        let Some(epoch) = self.engine.connection_id(session) else {
            return;
        };
        if let Some(entry) = self.properties.0.iter_mut().find(|e| {
            e.session == session
                && e.epoch == epoch
                && e.key == key
                && matches!(e.state,PropertyState::Pending(id) if Some(id)==request)
        }) {
            entry.state = PropertyState::Ready(result);
        }
    }
}

#[cfg(all(test, feature = "test-support"))]
mod tests {
    use super::*;
    use crate::bff::model::EventKind;

    #[test]
    fn properties_are_explicit_coalesced_scoped_and_invalidated() {
        let mut a = App::new_test();
        let id = SessionId::FIRST;
        a.seed_session(id, EndpointSpec::da("", "Srv.Test"));
        let key = a.seed_row(id, "L", "Level", Value::Empty);
        a.rows[0].da_access_rights = Some(1);
        a.rows[0].description = "CSV".into();
        a.record_dispatches_for_test();
        a.tick_for_test();
        let count = |a: &App| {
            a.dispatched_for_test()
                .into_iter()
                .filter(|cmd| matches!(cmd.kind, CommandKind::DaProperties { .. }))
                .count()
        };
        assert!(a.da_properties(key).is_none());
        a.rows[0].removing = true;
        a.request_da_properties(key);
        assert_eq!(count(&a), 0);
        a.rows[0].removing = false;
        a.request_da_properties(key);
        a.request_da_properties(key);
        assert_eq!(count(&a), 1);
        let req = a
            .dispatched_for_test()
            .into_iter()
            .find(|cmd| matches!(cmd.kind, CommandKind::DaProperties { .. }))
            .unwrap()
            .request_id
            .unwrap();
        a.on_event_for_test_with_request(
            id,
            req,
            EventKind::DaProperties {
                key,
                properties: vec![DaProperty {
                    id: 103,
                    description: String::new(),
                    value: Ok("0".into()),
                    related: Err(crate::bff::model::BackendMsg::ItemNoResult),
                }],
            },
        );
        a.request_da_properties(key);
        assert_eq!(count(&a), 1);
        assert_eq!(
            a.da_properties(key).unwrap().unwrap()[0].value.as_deref(),
            Ok("0")
        );
        assert_eq!(a.rows[0].description, "CSV");
        a.remove_rows(&[key].into_iter().collect());
        a.complete_properties(id, key, Some(req), Ok(vec![]));
        assert!(a.da_properties(key).is_none());
    }
}
