//! Optional read-only OPC DA validation. Validation uses physical CSV line
//! numbers, not Watch keys. The original, reversed import queue is immutable
//! until the user explicitly chooses to import it.
use super::{App, CsvImportState, PendingCtx, SessionState};
use crate::bff::model::{
    BackendMsg, CommandKind, MAX_ITEM_KEYS_PER_CONNECTION, Protocol, RequestId, SessionId,
};
use crate::i18n::Tr;
use std::collections::BTreeMap;
use std::rc::Rc;

/// How a CSV row's `server` column matched the open sessions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CsvServer {
    Session(crate::bff::model::SessionId),
    /// The column is empty: the row cannot be assigned to any server.
    Empty,
    /// Nothing matches.
    NotFound,
    /// Several sessions match with the same priority.
    Ambiguous,
}

/// Match a CSV `server` value to a session (A5): an EXACT match of the display
/// name / address wins (case-sensitive first, then case-insensitive); only
/// when there is none, a substring is accepted, and only if it is unambiguous.
/// An empty value never matches (`"".contains("")` used to send such rows to
/// the first session).
pub(crate) fn resolve_csv_session(app: &App, server: &str) -> CsvServer {
    let server = server.trim();
    if server.is_empty() {
        return CsvServer::Empty;
    }
    fn matches(s: &super::SessionView, predicate: impl Fn(&str) -> bool) -> bool {
        predicate(&s.endpoint().address)
            || predicate(&s.display_name)
            || predicate(&s.endpoint().display_name())
    }
    let exact = |case_insensitive: bool| {
        let mut matching = app.sessions.iter().filter_map(|s| {
            matches(s, |name| {
                if case_insensitive {
                    name.eq_ignore_ascii_case(server)
                } else {
                    name == server
                }
            })
            .then_some(s.id)
        });
        match (matching.next(), matching.next()) {
            (Some(id), None) => Some(CsvServer::Session(id)),
            (Some(_), Some(_)) => Some(CsvServer::Ambiguous),
            _ => None,
        }
    };
    if let Some(result) = exact(false).or_else(|| exact(true)) {
        return result;
    }
    let needle = server.to_lowercase();
    let mut partial = app
        .sessions
        .iter()
        .filter(|s| matches(s, |name| name.to_lowercase().contains(&needle)));
    match (partial.next(), partial.next()) {
        (Some(only), None) => CsvServer::Session(only.id),
        (Some(_), Some(_)) => CsvServer::Ambiguous,
        (None, _) => CsvServer::NotFound,
    }
}

const BATCH: usize = 256;
const MAX_DETAIL: usize = 512;

#[derive(Clone, Debug)]
pub(crate) enum Check {
    Waiting,
    Valid { vt: u16, rights: u32 },
    Rejected(Rc<str>),
    Unavailable(Tr),
}

impl Check {
    fn rejected(message: &str) -> Self {
        Self::Rejected(Rc::from(
            message
                .get(..message.floor_char_boundary(MAX_DETAIL))
                .unwrap_or_default(),
        ))
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Validation {
    /// Same reversed indexes as CsvImportJob::remaining.
    pub(crate) results: Vec<Check>,
    pub(crate) valid: usize,
    sessions: BTreeMap<SessionId, Plan>,
}

#[derive(Clone, Debug)]
struct Plan {
    generation: u64,
    epoch: RequestId,
    /// Reversed offsets are queued in ascending physical line order.
    offsets: Vec<usize>,
    cursor: usize,
    pending: Option<RequestId>,
}

impl Plan {
    fn current(&self, app: &App, id: SessionId) -> bool {
        app.engine.connection_id(id) == Some(self.epoch)
            && app.session(id).is_some_and(|v| {
                v.protocol() == Protocol::OpcDa
                    && v.state == SessionState::Connected
                    && v.context_generation == Some(self.generation)
            })
    }

    fn batch(&self) -> &[usize] {
        let start = self.cursor;
        let end = start.saturating_add(BATCH).min(self.offsets.len());
        self.offsets.get(start..end).unwrap_or_default()
    }

    fn fail_remaining(&mut self, results: &mut [Check], error: Check) {
        for &offset in self.offsets.iter().skip(self.cursor) {
            if let Some(slot) = results.get_mut(offset) {
                *slot = error.clone();
            }
        }
        self.cursor = self.offsets.len();
        self.pending = None;
    }
}

type Reply = Vec<(usize, Result<(u16, u32), BackendMsg>)>;

impl App {
    pub(crate) fn can_validate_csv(&self) -> bool {
        self.sessions
            .iter()
            .any(|v| v.protocol() == Protocol::OpcDa && v.state == SessionState::Connected)
    }

    pub(crate) fn begin_csv_import(&mut self) {
        if let Some(job) = &mut self.csv_import
            && matches!(
                job.state,
                CsvImportState::Preview | CsvImportState::Reviewed
            )
        {
            job.validation = Validation::default();
            job.processed = 0;
            job.state = CsvImportState::Running;
        }
    }

    pub(crate) fn cancel_csv_preview(&mut self) {
        if let Some(job) = self.csv_import.take() {
            for (id, plan) in job.validation.sessions {
                if let Some(request) = plan.pending {
                    self.engine.discard_pending(id, request);
                }
            }
        }
    }

    pub(crate) fn start_csv_validation(&mut self) {
        let Some(job) = self.csv_import.as_ref() else {
            return;
        };
        if !matches!(
            job.state,
            CsvImportState::Preview | CsvImportState::Reviewed
        ) || job.total > MAX_ITEM_KEYS_PER_CONNECTION
        {
            return;
        }
        let Some(mut job) = self.csv_import.take() else {
            return;
        };
        let mut report = Validation {
            results: vec![Check::Waiting; job.total],
            ..Default::default()
        };
        let mut cache: Option<(&str, CsvServer)> = None;
        for (offset, row) in job.remaining.iter().enumerate().rev() {
            let Some(slot) = report.results.get_mut(offset) else {
                continue;
            };
            let server = match cache {
                Some((name, server)) if name == row.server.as_str() => server,
                _ => {
                    let server = resolve_csv_session(self, &row.server);
                    cache = Some((&row.server, server));
                    server
                }
            };
            let CsvServer::Session(id) = server else {
                *slot = Check::Unavailable(Tr::CsvUnresolved);
                continue;
            };
            let Some((generation, epoch)) = self
                .session(id)
                .filter(|v| v.state == SessionState::Connected && v.protocol() == Protocol::OpcDa)
                .and_then(|v| v.context_generation)
                .zip(self.engine.connection_id(id))
            else {
                *slot = Check::Unavailable(Tr::CsvDaOnly);
                continue;
            };
            if row.item_id.len() > crate::constants::MAX_LOCAL_ITEM_ID_BYTES
                || row.item_id.contains('\0')
            {
                *slot = Check::Unavailable(Tr::ActionPayloadInvalid);
                continue;
            }
            report
                .sessions
                .entry(id)
                .or_insert_with(|| Plan {
                    generation,
                    epoch,
                    offsets: Vec::new(),
                    cursor: 0,
                    pending: None,
                })
                .offsets
                .push(offset);
        }
        job.state = CsvImportState::Validating;
        job.validation = report;
        self.csv_import = Some(job);
        self.advance_csv_validation();
    }

    /// One in-flight ValidateItems batch per session. A slow server holds no
    /// queue or lock needed by any other session or by normal acquisition.
    pub(crate) fn advance_csv_validation(&mut self) -> bool {
        let Some(mut job) = self.csv_import.take() else {
            return false;
        };
        if !matches!(
            job.state,
            CsvImportState::Validating | CsvImportState::Reviewed
        ) {
            self.csv_import = Some(job);
            return false;
        }
        let mut remaining = 0usize;
        let mut changed = false;
        let report = &mut job.validation;
        for (&id, plan) in report.sessions.iter_mut() {
            if !plan.current(self, id) {
                if let Some(request) = plan.pending.take() {
                    self.engine.discard_pending(id, request);
                }
                // A server can reconnect between packets or while the report
                // is open. Retire completed checks from that epoch as well.
                for &offset in &plan.offsets {
                    let Some(slot) = report.results.get_mut(offset) else {
                        continue;
                    };
                    if matches!(slot, Check::Valid { .. }) {
                        report.valid = report.valid.saturating_sub(1);
                    }
                    *slot = Check::Unavailable(Tr::CsvValidationStale);
                }
                plan.offsets.clear();
                changed = true;
                continue;
            }
            if plan.cursor == plan.offsets.len() {
                continue;
            }
            if plan
                .pending
                .is_some_and(|rid| !self.engine.has_pending(id, rid))
            {
                plan.fail_remaining(
                    &mut report.results,
                    Check::Unavailable(Tr::CsvValidationStale),
                );
                changed = true;
                continue;
            }
            if plan.pending.is_none() {
                let items = plan
                    .batch()
                    .iter()
                    .filter_map(|&offset| {
                        let row = job.remaining.get(offset)?;
                        Some((row.line, row.item_id.clone()))
                    })
                    .collect();
                plan.pending = self.send_with(
                    id,
                    Protocol::OpcDa,
                    CommandKind::DaValidate { items },
                    PendingCtx::DaValidate,
                );
                if plan.pending.is_none() {
                    plan.fail_remaining(&mut report.results, Check::rejected(&self.status));
                }
                changed = true;
            }
            remaining = remaining.saturating_add(plan.offsets.len().saturating_sub(plan.cursor));
        }
        if changed {
            report.sessions.retain(|_, plan| !plan.offsets.is_empty());
        }
        let processed = job.total.saturating_sub(remaining);
        changed |= job.processed != processed;
        job.processed = processed;
        if remaining == 0 && job.state == CsvImportState::Validating {
            job.state = CsvImportState::Reviewed;
            changed = true;
        }
        self.csv_import = Some(job);
        changed
    }

    pub(super) fn on_da_validated(
        &mut self,
        session: SessionId,
        request: Option<RequestId>,
        results: Reply,
    ) {
        self.finish_csv_batch(session, request, Ok(results));
    }

    pub(super) fn da_validation_failed(
        &mut self,
        session: SessionId,
        request: Option<RequestId>,
        message: String,
    ) {
        self.finish_csv_batch(session, request, Err(message));
    }

    fn finish_csv_batch(
        &mut self,
        session: SessionId,
        request: Option<RequestId>,
        result: Result<Reply, String>,
    ) {
        let Some(request) = request else { return };
        let Some(mut job) = self.csv_import.take() else {
            return;
        };
        let report = &mut job.validation;
        if let Some(plan) = report.sessions.get_mut(&session)
            && plan.pending == Some(request)
            && plan.current(self, session)
        {
            plan.pending = None;
            match result {
                Err(message) => plan.fail_remaining(&mut report.results, Check::rejected(&message)),
                Ok(results) => {
                    // A missing, repeated or unrelated line must not shift a later result.
                    let batch = plan.batch();
                    for (line, result) in results {
                        let Ok(i) = batch.binary_search_by_key(&line, |&pos| {
                            job.remaining.get(pos).map_or(usize::MAX, |r| r.line)
                        }) else {
                            continue;
                        };
                        let Some(slot) = batch
                            .get(i)
                            .and_then(|&offset| report.results.get_mut(offset))
                        else {
                            continue;
                        };
                        *slot = if matches!(slot, Check::Waiting) {
                            match result {
                                Ok((vt, rights)) => Check::Valid { vt, rights },
                                Err(error) => {
                                    Check::rejected(&self.session_backend_text(session, &error))
                                }
                            }
                        } else {
                            Check::Unavailable(Tr::CsvInvalidReply)
                        };
                    }
                    for &offset in batch {
                        if let Some(slot) = report.results.get_mut(offset) {
                            match slot {
                                Check::Waiting => *slot = Check::Unavailable(Tr::CsvInvalidReply),
                                Check::Valid { .. } => {
                                    report.valid = report.valid.saturating_add(1)
                                }
                                _ => {}
                            }
                        }
                    }
                    plan.cursor = plan.cursor.saturating_add(batch.len());
                }
            }
        }
        self.csv_import = Some(job);
    }
}
