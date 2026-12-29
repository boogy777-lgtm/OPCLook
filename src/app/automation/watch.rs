//! Watch commands run on the GUI thread. The engine owns registration,
//! polling and recovery. No second OPC session and no simulated UI input.
use crate::app::state::{FolderReceipt, WatchedItems};
use crate::app::{App, Row, RowQuality, SessionState};
use crate::bff::model::{BrowseNode, Protocol, QualityKind, SessionId, Value};
use opclook_control::{MAX_LIMIT, MAX_NODES, MAX_RESPONSE};
use serde_json::{Value as Json, json};
use std::rc::Rc;
use std::time::{Duration, Instant};

const SCALAR_TEXT_BYTES: usize = 256;
const INITIAL_WAIT: Duration = Duration::from_secs(1);

enum Targets {
    Nodes(WatchedItems),
    Folder(FolderReceipt),
}

pub(super) struct Watch {
    session: SessionId,
    targets: Targets,
    limit: u16,
    waiting_since: Option<Instant>,
}

impl Watch {
    pub(super) fn start(
        app: &mut App,
        session: SessionId,
        nodes: Vec<String>,
        folder: Option<String>,
        limit: u16,
    ) -> Result<Self, &'static str> {
        if limit > MAX_LIMIT
            || nodes.len() > MAX_NODES
            || nodes.is_empty() != folder.is_some()
            || nodes
                .iter()
                .chain(folder.iter())
                .any(|n| n.trim().is_empty() || n == BrowseNode::VIEWS_ROOT_ID)
        {
            return Err("invalid_arguments");
        }
        let view = app.session(session).ok_or("session_missing")?;
        if view.state != SessionState::Connected
            || app.recovering(session)
            || !view.tree_available()
        {
            return Err("session_not_ready");
        }
        if app.add_children.contains_key(&session) {
            return Err("session_busy");
        }
        let targets = if let Some(folder) = folder {
            Targets::Folder(
                app.track_folder(session, &folder)
                    .ok_or("watch_unavailable")?,
            )
        } else {
            let mut selected = WatchedItems::default();
            let items = nodes.into_iter().map(|id| (id, String::new())).collect();
            if !app.add_tracked_items(session, items, &mut selected) {
                return Err("watch_dispatch_failed");
            }
            Targets::Nodes(selected)
        };
        Ok(Self {
            session,
            targets,
            limit,
            waiting_since: None,
        })
    }

    fn owns_folder(&self, app: &App) -> bool {
        matches!(&self.targets, Targets::Folder(receipt)
            if app.add_children.get(&self.session)
                .and_then(|job| job.tracking.as_ref())
                .is_some_and(|job| Rc::ptr_eq(&job.receipt, receipt)))
    }

    pub(super) fn cancel(&mut self, app: &mut App) {
        // An operator may have taken over this session between two ticks.
        // Leave their work and all already registered rows alone.
        if self.owns_folder(app) {
            app.cancel_add_children(self.session);
        }
    }

    pub(super) fn poll(&mut self, app: &mut App) -> Option<Result<Json, &'static str>> {
        let captured = match &self.targets {
            Targets::Nodes(rows) => rows,
            Targets::Folder(receipt) => match receipt.get() {
                Some(rows) => rows,
                None if self.owns_folder(app) => return None,
                None => return Some(Err("watch_cancelled")),
            },
        };
        let Some(protocol) = app.session_protocol(self.session) else {
            return Some(Err("session_missing"));
        };
        if captured.errors > 0 && captured.keys.is_empty() {
            return Some(Err("watch_browse_failed"));
        }
        // Do not wait on unrelated pre-existing rows or allocate a snapshot
        // each frame. A quiet subscription may never supply a first value.
        let since = self.waiting_since.get_or_insert_with(Instant::now);
        if since.elapsed() < INITIAL_WAIT
            && captured.keys.iter().any(|&key| {
                app.row_position(key)
                    .and_then(|p| app.rows().get(p))
                    .is_some_and(|row| waiting(row, protocol))
            })
        {
            return None;
        }
        Some(snapshot(
            app,
            self.session,
            None,
            false,
            self.limit,
            Some(captured),
        ))
    }
}

pub(super) fn inspect(
    app: &App,
    session: SessionId,
    filter: Option<&str>,
    issues: bool,
    limit: u16,
) -> Result<Json, &'static str> {
    snapshot(app, session, filter, issues, limit, None)
}

fn waiting(row: &Row, protocol: Protocol) -> bool {
    row.pending
        || row.awaiting_da_sample()
        || matches!(row.quality, RowQuality::Waiting(_) | RowQuality::NoData(_))
        || matches!(&row.quality, RowQuality::Server(q) if q.waiting_for_initial_data(protocol))
}

mod page;
pub(super) use page::Page;

fn snapshot(
    app: &App,
    session: SessionId,
    filter: Option<&str>,
    issues: bool,
    limit: u16,
    targets: Option<&WatchedItems>,
) -> Result<Json, &'static str> {
    let query = Page {
        filter,
        limit,
        quality: issues.then_some("issues"),
        ..Page::default()
    };
    query.project(app, session, targets, false)
}

// Node and value strings are bounded above to 2048 and 256 bytes.
pub(super) fn json_text_budget(text: &str) -> usize {
    text.bytes()
        .map(|b| match b {
            0..=31 => 6,
            b'"' | b'\\' => 2,
            _ => 1,
        })
        .sum()
}

// No recursive value formatting, UI cache clones, or rounded 64-bit integers.
fn scalar(value: &Value) -> (&'static str, Json) {
    match value {
        Value::Empty => ("empty", Json::Null),
        Value::Bool(v) => ("bool", (*v).into()),
        Value::I64(v) => ("i64", v.to_string().into()),
        Value::U64(v) => ("u64", v.to_string().into()),
        Value::F64(v) if v.is_finite() => ("f64", (*v).into()),
        Value::F64(v) if v.is_nan() => ("f64", "NaN".into()),
        Value::F64(v) if v.is_sign_positive() => ("f64", "Infinity".into()),
        Value::F64(_) => ("f64", "-Infinity".into()),
        Value::Str(v) if v.len() <= SCALAR_TEXT_BYTES => ("string", v.as_str().into()),
        Value::NodeId(v) if v.len() <= SCALAR_TEXT_BYTES => ("node_id", v.as_str().into()),
        Value::DateTime(t) => ("datetime", t.timestamp_millis().into()),
        _ => ("omitted", Json::Null),
    }
}

#[cfg(all(test, feature = "test-support"))]
mod tests;
