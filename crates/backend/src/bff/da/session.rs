//! One Windows DA session. No raw COM or VARIANT manipulation in the data path.
use super::{NativeHost, browse, diagnostic, reply, sdk_failure};
use crate::bff::da_read::{self, Target};
use crate::bff::{da_convert, da_status, da_subscription::Subscription, model::*, vt::vt_name};
use opc_classic_utils::ComApartment;
use opc_da_abi::OPC_WRITEABLE;
use opc_da_bindings::client::{
    AddedItem, DaClient, DaGroup, DataSource, GroupOptions, ItemError, ItemSpec as NativeItem,
    ServerItemHandle, ServerStatus, WriteValue,
};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::Sender;

mod properties;

// Keep native item definitions and SDK result arrays bounded, independently
// of the size of one logical AddItems command (CSV, restore, tree, etc.).
const ITEM_BATCH: usize = 256;
/// Maximum UTF-8 bytes retained per DA vendor, property or diagnostic string.
const MAX_TEXT_BYTES: usize = 2048;

fn truncate_diagnostic(text: &mut String) {
    if text.len() > MAX_TEXT_BYTES {
        text.truncate(text.floor_char_boundary(MAX_TEXT_BYTES));
        text.shrink_to_fit();
    }
}

type ValidationResults = Vec<(usize, Result<(u16, u32), BackendMsg>)>;
type ItemResults = Vec<(ItemKey, Result<(), BackendMsg>)>;
type AddResults = Vec<(ItemKey, Result<ItemInfo, BackendMsg>)>;

fn item_error(error: ItemError) -> BackendMsg {
    BackendMsg::DaHresult {
        code: error.code.raw(),
        detail: String::new(),
        server: None,
    }
}

fn unknown(cause: BackendMsg) -> BackendMsg {
    BackendMsg::DaOutcomeUnknown {
        cause: Box::new(cause),
    }
}

// Ronbb returns positional results. Without one slot per request there is
// no way to tell which slot is missing; never shift or retry a mutation.
fn checked_reply<T>(
    expected: usize,
    reply: opc_classic_types::Result<Vec<Result<T, ItemError>>>,
) -> Result<Vec<Result<T, ItemError>>, BackendMsg> {
    let reply = reply.map_err(|e| unknown(sdk_failure(e)))?;
    if reply.len() != expected {
        return Err(unknown(BackendMsg::ItemNoResult));
    }
    Ok(reply)
}

fn snapshot(
    status: ServerStatus,
    requested_ms: u32,
    revised_ms: u32,
    subscribed: bool,
) -> DaSnapshot {
    let mut vendor = status.vendor_info;
    truncate_diagnostic(&mut vendor);
    DaSnapshot {
        requested_ms,
        revised_ms,
        subscribed,
        state: status.state.raw() as u32,
        vendor,
        version: status.version,
        group_count: status.group_count,
        started: crate::bff::filetime::ticks_to_utc(status.start_time.ticks()),
        captured: chrono::Utc::now(),
    }
}

struct Registration {
    target: Target<ServerItemHandle>,
    writable: bool,
}

pub(super) struct Session<'a> {
    // Drop order matters even during unwinding. Unadvise before RemoveGroup.
    subscription: Option<Subscription>,
    epoch: Option<RequestId>,
    requested_ms: u32,
    group: DaGroup<'a>,
    client: DaClient<'a>,
    items: HashMap<ItemKey, Registration>,
    server_handles: HashSet<ServerItemHandle>,
    // A group-level Add failure can leave an item on the server without a
    // usable handle. Keep just its key until this group is destroyed. Bounded
    // by the same per-connection key budget as the registrations.
    uncertain_adds: HashSet<ItemKey>,
    last_client_handle: u32,
}

impl<'a> Session<'a> {
    pub(super) fn open(
        host: &NativeHost,
        apartment: &'a ComApartment,
        endpoint: &EndpointSpec,
        id: SessionId,
        request: Option<RequestId>,
        events: &Sender<Event>,
    ) -> Result<(Self, BackendMsg, DaSnapshot), BackendMsg> {
        crate::validate_acquisition(endpoint)
            .map_err(|e| BackendMsg::raw(format!("DA acquisition: {e:?}")))?;
        let profile = endpoint
            .acquisition
            .clone()
            .unwrap_or_else(AcquisitionConfig::da_available);
        let epoch = if profile.update_mode == UpdateMode::Subscription {
            Some(request.ok_or_else(|| {
                BackendMsg::raw("DA subscription requires a Connect request identity")
            })?)
        } else {
            None
        };
        let client = host.client(apartment, endpoint)?;
        // An empty name asks the server to allocate a unique private group.
        let mut options = GroupOptions::new("");
        options.requested_update_rate =
            u32::try_from(profile.interval_ms).map_err(|_| BackendMsg::InvalidItemHandle)?;
        // hClientGroup is scoped to this server instance (one group/session).
        options.client_handle =
            u32::try_from(id.get()).map_err(|_| BackendMsg::InvalidItemHandle)?;
        let requested_ms = options.requested_update_rate;
        let group = client
            .add_group(options)
            .map_err(|e| BackendMsg::DaGroupCreateFailed {
                code: e.code().raw(),
                detail: e.to_string(),
            })?;
        let state = group.state().map_err(sdk_failure)?;
        let status = client.status().map_err(|e| BackendMsg::DaLinkLost {
            code: e.code().raw(),
            detail: e.to_string(),
        })?;
        let snapshot = snapshot(
            status,
            requested_ms,
            group.revised_update_rate(),
            epoch.is_some(),
        );
        let info = da_status::format_connect_info(
            state.server_handle,
            group.revised_update_rate(),
            Some(&da_status::ServerStatusInfo {
                major: snapshot.version.0,
                minor: snapshot.version.1,
                build: snapshot.version.2,
                group_count: snapshot.group_count,
                vendor: &snapshot.vendor,
            }),
        );
        let subscription = if let Some(epoch) = epoch {
            if !state.active {
                return Err(BackendMsg::DaGroupEmpty);
            }
            Some(Subscription::attach(
                &group,
                id,
                epoch,
                state.client_handle,
                events.clone(),
            )?)
        } else {
            None
        };
        Ok((
            Self {
                subscription,
                epoch: request,
                requested_ms,
                group,
                client,
                items: HashMap::new(),
                server_handles: HashSet::new(),
                uncertain_adds: HashSet::new(),
                last_client_handle: 0,
            },
            info,
            snapshot,
        ))
    }

    pub(super) fn announce(&self, id: SessionId, snapshot: DaSnapshot, events: &Sender<Event>) {
        if let Some(epoch) = self.epoch
            && self.subscription.is_some()
        {
            let _ = events.send(Event {
                owner: id.into(),
                origin: Origin::Session(epoch),
                kind: EventKind::SubscriptionState {
                    state: SubscriptionState::Active,
                },
            });
        }
        self.publish_snapshot(id.into(), snapshot, events);
    }

    fn publish_snapshot(&self, owner: Owner, snapshot: DaSnapshot, events: &Sender<Event>) {
        if let Some(epoch) = self.epoch {
            let _ = events.send(Event {
                owner,
                origin: Origin::Session(epoch),
                kind: EventKind::DaSnapshot { snapshot },
            });
        }
    }

    pub(super) fn close(self) -> Result<(), BackendMsg> {
        drop(self.subscription);
        self.group.close(false).map_err(sdk_failure)
    }

    pub(super) fn run(&mut self, command: &Command, events: &Sender<Event>) {
        let result = match &command.kind {
            CommandKind::Browse { node_id, .. } => {
                browse(&self.client, node_id).map(|children| EventKind::Browse {
                    node_id: node_id.clone(),
                    children,
                })
            }
            CommandKind::DaProperties {
                key,
                item_id,
                locale,
            } => {
                if self.items.contains_key(key) {
                    properties::read(&self.client, item_id, *locale).map(|properties| {
                        EventKind::DaProperties {
                            key: *key,
                            properties,
                        }
                    })
                } else {
                    Err(BackendMsg::SignalNotSubscribed)
                }
            }
            CommandKind::Test => self
                .client
                .status()
                .map_err(|e| BackendMsg::DaLinkLost {
                    code: e.code().raw(),
                    detail: e.to_string(),
                })
                .and_then(|status| {
                    let verdict = da_status::check_server_state(status.state.raw());
                    // Preserve the server's report even when its state is not Running.
                    let snapshot = snapshot(
                        status,
                        self.requested_ms,
                        self.group.revised_update_rate(),
                        self.subscription.is_some(),
                    );
                    self.publish_snapshot(command.owner, snapshot, events);
                    verdict
                })
                .map(|message| EventKind::Log { message }),
            CommandKind::AddItems { items } => {
                let (results, accepted) = self.add(items);
                reply(events, command, Ok(EventKind::AddItems { results }));
                if let Some(subscription) = &self.subscription {
                    for packet in accepted.chunks(ITEM_BATCH) {
                        subscription.activate(packet);
                    }
                }
                return;
            }
            CommandKind::DaActive { keys, active } => {
                let (results, resume) = self.set_active(keys, *active);
                reply(
                    events,
                    command,
                    Ok(EventKind::DaActive {
                        active: *active,
                        results,
                    }),
                );
                if let Some(subscription) = &self.subscription {
                    for packet in resume.chunks(ITEM_BATCH) {
                        subscription.resume(packet);
                    }
                }
                return;
            }
            CommandKind::DaValidate { items } => Ok(EventKind::DaValidated {
                results: self.validate(items),
            }),
            CommandKind::RemoveItems { keys } => Ok(EventKind::DaRemoved {
                results: self.remove(keys),
            }),
            CommandKind::Read { keys } | CommandKind::ReadCached { keys, .. } => {
                Ok(self.read(keys, DataSource::Cache))
            }
            CommandKind::ReadFresh { keys } => Ok(self.read(keys, DataSource::Device)),
            CommandKind::Write { request } => Ok(EventKind::Wrote {
                key: request.key,
                result: self.write(request),
            }),
            _ => Err(BackendMsg::NoConnection),
        };
        reply(events, command, result);
    }

    fn add(&mut self, items: &[ItemSpec]) -> (AddResults, Vec<u32>) {
        // Engine has already enforced the per-connection budget and unique
        // ItemKeys. Store only native client handles, never cloned ItemSpecs,
        // beyond a packet when the subscription needs deferred activation.
        let mut results = Vec::with_capacity(items.len());
        let mut accepted = Vec::with_capacity(if self.subscription.is_some() {
            items.len()
        } else {
            0
        });
        let size = ITEM_BATCH.min(items.len());
        let mut specs = Vec::with_capacity(size);
        let mut slots = Vec::with_capacity(size);
        let mut repeated = HashSet::new();
        for packet in items.chunks(ITEM_BATCH) {
            for item in packet {
                if self.uncertain_adds.contains(&item.key) {
                    results.push((item.key, Err(unknown(BackendMsg::ItemNoResult))));
                    continue;
                }
                let position = results.len();
                results.push((item.key, Err(BackendMsg::InvalidItemHandle)));
                if self.items.contains_key(&item.key) {
                    continue;
                }
                // A NUL would make the SDK reject the entire packet before COM.
                if item.item_id.contains('\0') {
                    if let Some((_, result)) = results.last_mut() {
                        *result = Err(diagnostic(opc_classic_types::ErrorCode::INVALID_ARGUMENT));
                    }
                    continue;
                }
                let Some(client) = self.last_client_handle.checked_add(1) else {
                    continue;
                };
                self.last_client_handle = client;
                slots.push((position, item.key));
                specs.push(NativeItem::new(&item.item_id, client));
            }
            if specs.is_empty() {
                continue;
            }

            if let Some(sub) = &self.subscription {
                sub.register(
                    specs
                        .iter()
                        .zip(&slots)
                        .map(|(spec, (_, key))| (spec.client_handle.0, *key)),
                );
            }
            // Do not hold the callback lock while entering COM. A reentrant
            // OnDataChange can already reach any slot in this packet.
            let reply = checked_reply(specs.len(), self.group.add_items(&specs));
            if let Ok(rows) = &reply {
                for added in rows.iter().flatten() {
                    // A duplicate is ambiguous even across packet boundaries.
                    // Keep the handle quarantined for the life of this group.
                    if !self.server_handles.insert(added.server_handle) {
                        repeated.insert(added.server_handle);
                    }
                }
            }
            for (index, ((position, _), spec)) in slots.drain(..).zip(specs.drain(..)).enumerate() {
                let client = spec.client_handle.0;
                let Some((key, result)) = results.get_mut(position) else {
                    if let Some(sub) = &self.subscription {
                        sub.retire(client);
                    }
                    continue;
                };
                *result = match &reply {
                    Err(e) => Err(e.clone()),
                    Ok(rows) => match rows.get(index) {
                        None => Err(unknown(BackendMsg::ItemNoResult)),
                        Some(Err(e)) => Err(item_error(*e)),
                        Some(Ok(added)) if repeated.contains(&added.server_handle) => {
                            Err(unknown(BackendMsg::InvalidItemHandle))
                        }
                        Some(Ok(added)) => Ok(self.register(*key, client, added)),
                    },
                };
                if matches!(result, Err(BackendMsg::DaOutcomeUnknown { .. })) {
                    self.uncertain_adds.insert(*key);
                }
                if let Some(sub) = &self.subscription {
                    if result.is_ok() {
                        accepted.push(client);
                    } else {
                        sub.retire(client);
                    }
                }
            }
        }
        if !repeated.is_empty() {
            // A previous packet (or command) may already have registered
            // this handle. Block both aliases before any read, write or
            // removal can be redirected to the wrong item. The extra scan
            // happens only on malformed responses, once per command.
            self.items.retain(|key, item| {
                if !repeated.contains(&item.target.server) {
                    return true;
                }
                self.uncertain_adds.insert(*key);
                if let Some(sub) = &self.subscription {
                    sub.retire(item.target.client);
                }
                false
            });
            accepted.clear();
            for (key, result) in &mut results {
                if result.is_err() {
                    continue;
                }
                if self.uncertain_adds.contains(key) {
                    *result = Err(unknown(BackendMsg::InvalidItemHandle));
                } else if self.subscription.is_some()
                    && let Some(item) = self.items.get(key)
                {
                    accepted.push(item.target.client);
                }
            }
        }
        (results, accepted)
    }

    fn register(&mut self, key: ItemKey, client: u32, added: &AddedItem) -> ItemInfo {
        let canonical = VarType(added.canonical_data_type.raw());
        let writable = added.access_rights & OPC_WRITEABLE != 0;
        self.items.insert(
            key,
            Registration {
                target: Target {
                    client,
                    server: added.server_handle,
                    canonical,
                },
                writable,
            },
        );
        ItemInfo {
            ua_binding: None,
            da_access_rights: Some(added.access_rights),
            type_id: Some(canonical.0),
            data_type: Some(vt_name(canonical).into()),
            writable,
        }
    }

    // Validation neither allocates client handles nor touches callback slots.
    // CSV line numbers are opaque, including gaps and repeated ItemIDs.
    fn validate(&self, items: &[(usize, String)]) -> ValidationResults {
        let size = items.len().min(ITEM_BATCH);
        let mut specs = Vec::with_capacity(size);
        let mut positions = Vec::with_capacity(size);
        let mut results = Vec::with_capacity(items.len());
        for packet in items.chunks(ITEM_BATCH) {
            for (row, id) in packet {
                if id.is_empty() || id.contains('\0') {
                    results.push((
                        *row,
                        Err(diagnostic(opc_classic_types::ErrorCode::INVALID_ARGUMENT)),
                    ));
                    continue;
                }
                positions.push(results.len());
                results.push((*row, Err(BackendMsg::ItemNoResult)));
                let mut spec = NativeItem::new(id, 0);
                spec.active = false;
                specs.push(spec);
            }
            if specs.is_empty() {
                continue;
            }
            let reply = self
                .group
                .validate_items(&specs, false)
                .map_err(sdk_failure);
            for (index, position) in positions.drain(..).enumerate() {
                let Some((_, result)) = results.get_mut(position) else {
                    continue;
                };
                *result = match &reply {
                    Err(e) => Err(e.clone()),
                    Ok(rows) if rows.len() == specs.len() => match rows.get(index) {
                        Some(Ok(item)) => Ok((item.canonical_data_type.raw(), item.access_rights)),
                        Some(Err(error)) => Err(item_error(*error)),
                        None => Err(BackendMsg::ItemNoResult),
                    },
                    Ok(_) => Err(BackendMsg::ItemNoResult),
                };
            }
            specs.clear();
        }
        results
    }

    fn set_active(&mut self, keys: &[ItemKey], active: bool) -> (ItemResults, Vec<u32>) {
        let mut resume = Vec::new();
        let results = self.mutate_registered(
            keys,
            Err(BackendMsg::SignalNotSubscribed),
            |group, handles| group.set_items_active(handles, active),
            |session, key| {
                if let (Some(sub), Some(item)) = (&session.subscription, session.items.get(&key)) {
                    // Hold callbacks until the acknowledgement is queued.
                    // The client explicitly refreshes resumed items once.
                    if active {
                        resume.push(item.target.client);
                    } else {
                        sub.pause(item.target.client);
                    }
                }
            },
        );
        (results, resume)
    }

    fn remove(&mut self, keys: &[ItemKey]) -> ItemResults {
        // A rejected registration has nothing to remove. A queued removal
        // behind AddItems sees the actual result in this session's own map.
        self.mutate_registered(
            keys,
            Ok(()),
            |group, handles| group.remove_items(handles),
            |session, key| {
                if let Some(registration) = session.items.remove(&key) {
                    if let Some(sub) = &session.subscription {
                        sub.retire(registration.target.client);
                    }
                    session.server_handles.remove(&registration.target.server);
                }
            },
        )
    }

    fn mutate_registered(
        &mut self,
        keys: &[ItemKey],
        absent: Result<(), BackendMsg>,
        call: impl Fn(
            &DaGroup<'_>,
            &[ServerItemHandle],
        ) -> opc_classic_types::Result<Vec<Result<(), ItemError>>>,
        mut accepted: impl FnMut(&mut Self, ItemKey),
    ) -> ItemResults {
        let size = keys.len().min(ITEM_BATCH);
        let mut handles = Vec::with_capacity(size);
        let mut positions = Vec::with_capacity(size);
        let mut results = Vec::with_capacity(keys.len());
        for packet in keys.chunks(ITEM_BATCH) {
            for &key in packet {
                if let Some(item) = self.items.get(&key) {
                    handles.push(item.target.server);
                    positions.push(results.len());
                } else if self.uncertain_adds.contains(&key) {
                    // A removal can be queued before the GUI sees AddItems.
                    // Absence of a confirmed handle does not imply removal.
                    results.push((key, Err(unknown(BackendMsg::ItemNoResult))));
                    continue;
                }
                results.push((key, absent.clone()));
            }
            if handles.is_empty() {
                continue;
            }
            let reply = checked_reply(handles.len(), call(&self.group, &handles));
            handles.clear();
            for (index, position) in positions.drain(..).enumerate() {
                let Some((key, result)) = results.get_mut(position) else {
                    continue;
                };
                *result = match &reply {
                    Err(e) => Err(e.clone()),
                    Ok(rows) => match rows.get(index) {
                        None => Err(unknown(BackendMsg::ItemNoResult)),
                        Some(Err(e)) => Err(item_error(*e)),
                        Some(Ok(())) => {
                            accepted(self, *key);
                            Ok(())
                        }
                    },
                };
            }
        }
        results
    }

    fn read(&self, keys: &[ItemKey], source: DataSource) -> EventKind {
        let requests = keys
            .iter()
            .map(|key| (*key, self.items.get(key).map(|item| item.target)));
        let values = da_read::read(requests, |handles| {
            let readings = self.group.read(source, handles).map_err(|e| {
                // Both conversion and COM failures use the library's error
                // type. No per-item HRESULT is available on this path.
                BackendMsg::DaReadFailure {
                    adapter: None,
                    service: None,
                    item: None,
                    quality: None,
                    filetime: None,
                    vartype: None,
                    cause: Some(Box::new(sdk_failure(e))),
                }
            })?;
            Ok(readings
                .into_iter()
                .map(|reading| match reading {
                    Ok(data) => Ok((
                        data.client_handle.0,
                        da_convert::sample(
                            data.value,
                            data.quality,
                            data.timestamp.ticks(),
                            ValueOrigin::Read,
                        ),
                    )),
                    Err(e) => Err(BackendMsg::DaReadFailure {
                        adapter: None,
                        service: None,
                        item: Some(e.code.raw()),
                        quality: None,
                        filetime: None,
                        vartype: None,
                        cause: None,
                    }),
                })
                .collect())
        });
        if let Some(sub) = &self.subscription {
            for packet in values.chunks(ITEM_BATCH) {
                sub.observe_reads(packet.iter().filter_map(|(key, value)| {
                    Some((
                        self.items.get(key)?.target.client,
                        value.times.da_timestamp?,
                    ))
                }));
            }
        }
        EventKind::Values { values }
    }

    fn write(&self, request: &WriteRequest) -> Result<WriteOutcome, BackendMsg> {
        let item = self
            .items
            .get(&request.key)
            .ok_or(BackendMsg::SignalNotSubscribed)?;
        if !item.writable {
            return Err(BackendMsg::WriteRejected {
                status: "OPC_WRITEABLE absent".into(),
            });
        }
        let value = da_convert::encode(
            &request.value,
            request.type_hint.unwrap_or(item.target.canonical),
        )?;
        let entry = WriteValue {
            server_handle: item.target.server,
            value,
        };
        Ok(match self.group.write(&[entry]) {
            // A failed call does not prove that the server rejected the write.
            Err(e) => WriteOutcome::unknown_because(sdk_failure(e)),
            Ok(mut results) => match results.pop() {
                None => WriteOutcome::unknown_because(BackendMsg::NoWriteResult),
                Some(Err(e)) => WriteOutcome::from_da(e.code.raw(), String::new()),
                // The safe API folds all successful HRESULTs into (). Do not
                // fabricate S_OK or claim a verified physical change.
                Some(Ok(())) => WriteOutcome {
                    disposition: WriteDisposition::Accepted,
                    raw: None,
                    detail: String::new(),
                    reason: None,
                },
            },
        })
    }
}

#[cfg(test)]
mod tests;
