//! One GUI owner. Workers communicate through bounded request/reply channels.
//! No IPC operation targets the currently selected tab implicitly.
mod host;
mod network;
#[cfg(all(test, feature = "test-support"))]
mod tests;
mod watch;

use super::{App, SessionState};
use crate::bff::model::{EventKind, NodeKind, Protocol, RequestId, SessionId};
use crate::i18n::Tr;
use crate::journal::{ControlEvent, ControlRequest};
use host::Incoming;
#[cfg(all(test, feature = "test-support"))]
use opclook_control::Source;
use opclook_control::{DEFAULT_LIMIT, MAX_LISTED_SESSIONS, MAX_NODE_BYTES, Operation, transport};
use serde_json::{Value, json};
use std::hash::{BuildHasher, RandomState};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, SyncSender};
use std::time::Instant;
use watch::Watch;

type Outcome = Result<Value, &'static str>;
const MAX_PENDING: usize = 8;
const PER_TICK: usize = 4;
// UTF-8 previews in the GUI control protocol. The same prefix is used for
// display, sorting and filtering, independent of the transport frame limit.
const NAME_BYTES: usize = 256;
const ADDRESS_BYTES: usize = 512;
const HOST_BYTES: usize = 256;
const BROWSE_ENVELOPE_BYTES: usize = 1024;

pub(super) struct Control {
    // Drop calls and their reply senders before the listener joins its workers.
    inbox: Receiver<Incoming>,
    jobs: Vec<Job>,
    next_id: u64,
    instance: RandomState,
    _listener: Option<transport::Server>,
}

struct Job {
    trace: Rc<ControlRequest>,
    deadline: Instant,
    reply: SyncSender<Outcome>,
    session: SessionId,
    epoch: Option<RequestId>,
    generation: Option<u64>,
    stage: Stage,
}

enum Stage {
    Connect {
        folder: Option<String>,
    },
    Browse {
        request: RequestId,
        offset: Option<u32>,
        limit: u16,
        result: Option<Outcome>,
    },
    Watch(Watch),
}

enum Started {
    Immediate(Value),
    Pending(SessionId, Stage),
}

impl App {
    /// Only the desktop composition root opens IPC. Test/snapshot App instances
    /// and the CLI never create a listener as a side effect of construction.
    pub(crate) fn start_control(&mut self) {
        if self.control.is_some() {
            return;
        }
        match host::listen() {
            Ok((inbox, listener)) => {
                self.control = Some(Box::new(Control::new(inbox, Some(listener))));
                self.journal.info_l(Tr::ControlReady, &[]);
            }
            Err(error) => self
                .journal
                .error_l(Tr::ControlUnavailable, &[&error.code()]),
        }
    }

    pub(super) fn poll_control(&mut self) -> bool {
        let Some(mut control) = self.control.take() else {
            return false;
        };
        let changed = control.poll(self);
        self.control = Some(control);
        changed
    }
}

impl Control {
    fn new(inbox: Receiver<Incoming>, listener: Option<transport::Server>) -> Self {
        Self {
            inbox,
            jobs: Vec::new(),
            next_id: 1,
            instance: RandomState::new(),
            _listener: listener,
        }
    }

    fn poll(&mut self, app: &mut App) -> bool {
        let mut changed = false;
        let mut i = 0;
        while let Some(job) = self.jobs.get_mut(i) {
            if let Some(result) = job.poll(app) {
                let completed = self.jobs.swap_remove(i);
                finish(app, completed.trace, completed.reply, result);
                changed = true;
            } else {
                i += 1;
            }
        }
        for _ in 0..PER_TICK {
            let Ok(incoming) = self.inbox.try_recv() else {
                break;
            };
            // Polling the cache must not invalidate Rune frames or flood
            // the journal. User actions (browse, add) still get full traces.
            if matches!(
                incoming.request.op,
                Operation::UiSessions | Operation::UiSnapshot { .. }
            ) {
                let result = if Instant::now() >= incoming.deadline {
                    Err("timeout")
                } else {
                    self.read_cache(app, incoming.request.op)
                };
                let _ = incoming.reply.try_send(result);
            } else {
                self.accept(app, incoming);
                changed = true;
            }
        }
        changed
    }

    // Fresh per listener. Binds numeric IDs to this GUI and its current
    // connection, including UA recovery. This is a freshness check only;
    // authentication remains at the private transport boundary.
    fn epoch(&self, app: &App, sid: SessionId) -> Option<String> {
        let generation = app.session(sid)?.context_generation?;
        let epoch = self
            .instance
            .hash_one((sid, generation, app.engine.connection_id(sid)));
        Some(format!("{epoch:016x}"))
    }

    fn check_epoch(&self, app: &App, session: u64, epoch: &str) -> Result<SessionId, &'static str> {
        let sid = existing(app, session)?;
        if self.epoch(app, sid).as_deref() != Some(epoch) {
            return Err("session_changed");
        }
        Ok(sid)
    }

    fn read_cache(&self, app: &App, op: Operation) -> Outcome {
        match op {
            Operation::UiSessions => Ok(session_list(app, Some(self))),
            Operation::UiSnapshot {
                session,
                epoch,
                offset,
                limit,
                keys,
                filter,
                quality,
                sort,
                desc,
            } => {
                let sid = self.check_epoch(app, session, &epoch)?;
                let query = watch::Page {
                    offset,
                    limit,
                    keys: &keys,
                    filter: filter.as_deref(),
                    quality: quality.as_deref(),
                    sort: sort.as_deref(),
                    desc,
                };
                query.read(app, sid)
            }
            _ => Err("invalid_request"),
        }
    }

    fn accept(&mut self, app: &mut App, incoming: Incoming) {
        let Incoming {
            request,
            inventory,
            deadline,
            reply,
        } = incoming;
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        let trace = Rc::new(ControlRequest {
            id,
            source: request.source,
            client: request.client,
        });
        app.journal.control(
            Rc::clone(&trace),
            ControlEvent::Started(description(&request.op)),
        );
        let result = if Instant::now() >= deadline {
            Err("timeout")
        } else {
            self.begin(app, request.op, inventory)
        };
        match result {
            Err(error) => finish(app, trace, reply, Err(error)),
            Ok(Started::Immediate(data)) => finish(app, trace, reply, Ok(data)),
            Ok(Started::Pending(session, stage)) => {
                self.jobs.push(Job {
                    trace,
                    session,
                    epoch: app.engine.connection_id(session),
                    generation: app.session(session).and_then(|v| v.context_generation),
                    stage,
                    deadline,
                    reply,
                });
            }
        }
    }

    fn begin(
        &self,
        app: &mut App,
        op: Operation,
        inventory: Result<Vec<crate::net::AdapterInfo>, &'static str>,
    ) -> Result<Started, &'static str> {
        let offset = match &op {
            Operation::UiBrowse {
                session,
                epoch,
                offset,
                ..
            } => {
                self.check_epoch(app, *session, epoch)?;
                Some(*offset)
            }
            Operation::UiWatch { session, epoch, .. } => {
                self.check_epoch(app, *session, epoch)?;
                None
            }
            _ => None,
        };
        match op {
            Operation::UiSessions | Operation::UiSnapshot { .. } => {
                self.read_cache(app, op).map(Started::Immediate)
            }
            Operation::Ping => Ok(Started::Immediate(json!({"v":opclook_control::VERSION}))),
            Operation::Sessions => Ok(Started::Immediate(sessions(app))),
            Operation::Network { adapter, ip } => {
                network::refresh(app, inventory, adapter, ip).map(Started::Immediate)
            }
            Operation::Inspect {
                session,
                filter,
                issues,
                limit,
            } => {
                let sid = existing(app, session)?;
                watch::inspect(app, sid, filter.as_deref(), issues, limit).map(Started::Immediate)
            }
            _ if self.jobs.len() >= MAX_PENDING => Err("busy"),
            Operation::Connect {
                url,
                adapter,
                ip,
                folder,
            } => {
                let sid = network::connect(app, inventory, url, adapter, ip)?;
                if folder.is_some() {
                    self.ensure_available(sid)?;
                }
                Ok(Started::Pending(sid, Stage::Connect { folder }))
            }
            Operation::UiBrowse {
                session,
                node,
                limit,
                ..
            }
            | Operation::Browse {
                session,
                node,
                limit,
            } => {
                let sid = live(app, session)?;
                self.ensure_available(sid)?;
                let request = app
                    .browse(sid, node.unwrap_or_default())
                    .ok_or("browse_unavailable")?;
                Ok(Started::Pending(
                    sid,
                    Stage::Browse {
                        request,
                        offset,
                        limit,
                        result: None,
                    },
                ))
            }
            Operation::UiWatch {
                session,
                nodes,
                folder,
                limit,
                ..
            }
            | Operation::Watch {
                session,
                nodes,
                folder,
                limit,
            } => {
                let sid = live(app, session)?;
                self.ensure_available(sid)?;
                let watch = Watch::start(app, sid, nodes, folder, limit)?;
                Ok(Started::Pending(sid, Stage::Watch(watch)))
            }
        }
    }

    fn ensure_available(&self, session: SessionId) -> Result<(), &'static str> {
        if self
            .jobs
            .iter()
            .any(|j| j.session == session && !matches!(j.stage, Stage::Connect { folder: None }))
        {
            return Err("session_busy");
        }
        Ok(())
    }

    /// The Engine has already accepted this exact reply. Capture a bounded
    /// projection before Rune consumes the full node list for its tree.
    pub(super) fn observe(&mut self, session: SessionId, request: RequestId, kind: &EventKind) {
        for job in &mut self.jobs {
            if job.session != session {
                continue;
            }
            if let Stage::Browse {
                request: expected,
                offset,
                limit,
                result,
            } = &mut job.stage
                && *expected == request
            {
                *result = Some(match kind {
                    EventKind::Browse { children, .. } => {
                        let mut budget =
                            opclook_control::MAX_RESPONSE.saturating_sub(BROWSE_ENVELOPE_BYTES);
                        let mut rows = Vec::with_capacity(children.len().min(usize::from(*limit)));
                        let start = offset.unwrap_or_default() as usize;
                        for n in children.iter().skip(start).take(usize::from(*limit)) {
                            let name = short(&n.name, NAME_BYTES);
                            let node =
                                (n.node_id.len() <= MAX_NODE_BYTES).then_some(n.node_id.as_str());
                            let cost = 32
                                + watch::json_text_budget(name)
                                + node.map_or(0, watch::json_text_budget);
                            if cost > budget {
                                break;
                            }
                            budget -= cost;
                            let kind = match n.kind {
                                NodeKind::Branch => "branch",
                                NodeKind::Item => "item",
                            };
                            rows.push(json!([node, name, kind, n.has_children]));
                        }
                        let end = start.saturating_add(rows.len());
                        let mut data = json!({
                            "session": session.get(), "total":children.len(),
                            "truncated":end<children.len(),
                            "columns":["node","name","kind","has_children"]
                        });
                        if let Some(fields) = data.as_object_mut() {
                            if offset.is_some() {
                                fields.insert("offset".into(), start.into());
                                fields.insert(
                                    "next".into(),
                                    ((end < children.len()) && end > start)
                                        .then_some(end)
                                        .into(),
                                );
                            }
                            fields.insert("rows".into(), Value::Array(rows));
                        }
                        Ok(data)
                    }
                    _ => Err("browse_failed"),
                });
                break;
            }
        }
    }
}

impl Job {
    fn poll(&mut self, app: &mut App) -> Option<Outcome> {
        let view = app.session(self.session);
        let state = view.map(|view| view.state);
        let error = if Instant::now() >= self.deadline {
            Some("timeout")
        } else if state.is_none() {
            Some("session_missing")
        } else if state == Some(SessionState::Disconnected) {
            Some("session_disconnected")
        } else if view.is_some_and(|v| !v.visible) {
            Some("session_hidden")
        } else if app.engine.connection_id(self.session) != self.epoch
            || self.generation.is_none()
            || view.and_then(|v| v.context_generation) != self.generation
        {
            Some("session_changed")
        } else {
            None
        };
        if let Some(error) = error {
            if let Stage::Watch(watch) = &mut self.stage {
                watch.cancel(app);
            }
            return Some(Err(error));
        }
        match &mut self.stage {
            Stage::Connect { folder } => {
                if state != Some(SessionState::Connected) || app.recovering(self.session) {
                    return None;
                }
                if let Some(folder) = folder.take() {
                    match Watch::start(app, self.session, Vec::new(), Some(folder), DEFAULT_LIMIT) {
                        Ok(watch) => {
                            self.stage = Stage::Watch(watch);
                            None
                        }
                        Err(error) => Some(Err(error)),
                    }
                } else {
                    let ip = app
                        .session(self.session)
                        .and_then(|v| v.endpoint().ua_bind.as_ref())
                        .map(|b| b.local_ip);
                    Some(Ok(
                        json!({"session":self.session.get(),"ip":ip,"state":"connected"}),
                    ))
                }
            }
            Stage::Browse {
                request, result, ..
            } => result.take().or_else(|| {
                (!app.engine.has_pending(self.session, *request)).then_some(Err("browse_failed"))
            }),
            Stage::Watch(watch) => watch.poll(app),
        }
    }
}

fn existing(app: &App, session: u64) -> Result<SessionId, &'static str> {
    let id = SessionId::new(session).ok_or("invalid_session")?;
    let view = app.session(id).ok_or("session_missing")?;
    if !view.visible {
        return Err("session_hidden");
    }
    Ok(id)
}

fn live(app: &App, session: u64) -> Result<SessionId, &'static str> {
    let id = existing(app, session)?;
    if app
        .session(id)
        .is_none_or(|v| v.state != SessionState::Connected)
        || app.recovering(id)
    {
        return Err("session_not_ready");
    }
    Ok(id)
}

fn sessions(app: &App) -> Value {
    session_list(app, None)
}

fn state_name(app: &App, id: SessionId, state: SessionState) -> &'static str {
    match state {
        SessionState::Connected if app.recovering(id) => "recovering",
        SessionState::Connected => "connected",
        SessionState::Connecting => "connecting",
        SessionState::Disconnected => "disconnected",
    }
}

fn session_list(app: &App, control: Option<&Control>) -> Value {
    let mut visible = app.sessions.iter().filter(|s| s.visible);
    let mut rows = Vec::new();
    for session in visible.by_ref().take(MAX_LISTED_SESSIONS) {
        let state = state_name(app, session.id, session.state);
        // Keep credentials, query strings, and security material out of IPC.
        let endpoint = session.endpoint();
        let address = endpoint
            .address
            .split(['?', '#'])
            .next()
            .filter(|a| !a.contains('@'))
            .unwrap_or_default();
        let protocol = match endpoint.protocol {
            Protocol::OpcUa => "ua",
            Protocol::OpcDa => "da",
        };
        let mut row = json!({
            "session":session.id.get(),"protocol":protocol,
            "address":short(address,ADDRESS_BYTES),"host":short(&endpoint.host,HOST_BYTES),
            "ip":endpoint.ua_bind.as_ref().map(|b|b.local_ip),"state":state,
        });
        if let Some(control) = control
            && let Some(fields) = row.as_object_mut()
        {
            fields.insert("epoch".into(), control.epoch(app, session.id).into());
        }
        rows.push(row);
    }
    let mut data = json!({"active":app.active_session.map(SessionId::get),"truncated":visible.next().is_some()});
    if let Some(fields) = data.as_object_mut() {
        fields.insert("sessions".into(), Value::Array(rows));
    }
    data
}

fn short(s: &str, n: usize) -> &str {
    s.get(..s.floor_char_boundary(n)).unwrap_or_default()
}

/// Bounded, escaped command preview. Never echo raw shell input or credentials.
fn description(op: &Operation) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(96);
    let mut option = |name: &str, value: Option<&str>| {
        if let Some(s) = value {
            let _ = write!(out, " {name}{:?}", short(s, 160));
        }
    };
    let (name, adapter, ip) = match op {
        Operation::Ping => return "ping".into(),
        Operation::Sessions => return "sessions".into(),
        Operation::UiSessions => return "ui_sessions".into(),
        Operation::UiSnapshot { .. } => return "ui_snapshot".into(),
        Operation::Network { adapter, ip } => ("network", adapter, ip),
        Operation::Connect {
            url,
            adapter,
            ip,
            folder,
        } => {
            option("", Some(url));
            option("--folder ", folder.as_deref());
            ("connect", adapter, ip)
        }
        Operation::UiBrowse {
            session,
            node,
            limit,
            ..
        }
        | Operation::Browse {
            session,
            node,
            limit,
        } => {
            option("", node.as_deref());
            return format!("browse {session}{out} --limit {limit}");
        }
        Operation::Inspect {
            session,
            filter,
            issues,
            limit,
        } => {
            option("--filter ", filter.as_deref());
            let flag = if *issues { " --issues" } else { "" };
            return format!("inspect {session}{out}{flag} --limit {limit}");
        }
        Operation::UiWatch {
            session,
            nodes,
            folder,
            limit,
            ..
        }
        | Operation::Watch {
            session,
            nodes,
            folder,
            limit,
        } => {
            option("--folder ", folder.as_deref());
            for id in nodes.iter().take(2) {
                option("", Some(id));
            }
            if nodes.len() > 2 {
                let _ = write!(out, " (+{})", nodes.len() - 2);
            }
            return format!("watch {session}{out} --limit {limit}");
        }
    };
    option("--adapter ", adapter.as_deref());
    if let Some(ip) = ip {
        let _ = write!(out, " --ip {ip}");
    }
    format!("{name}{out}")
}

fn finish(app: &mut App, trace: Rc<ControlRequest>, reply: SyncSender<Outcome>, result: Outcome) {
    let event = match &result {
        Ok(_) => ControlEvent::Done,
        Err(error) => ControlEvent::Rejected(error),
    };
    app.journal.control(trace, event);
    let _ = reply.try_send(result);
}

#[cfg(all(test, feature = "test-support"))]
pub(super) fn invoke_for_test(app: &mut App, op: Operation) -> Outcome {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    app.control = Some(Box::new(Control::new(rx, None)));
    let worker = std::thread::spawn(move || {
        let request = opclook_control::Request {
            v: opclook_control::VERSION,
            source: Source::Mcp,
            client: Some("ses_ua_lab".into()),
            timeout_ms: 20_000,
            op,
        };
        host::forward(&tx, &serde_json::to_vec(&request).unwrap())
    });
    while !worker.is_finished() {
        app.poll();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    app.control = None;
    worker.join().unwrap()
}
