//! Watch commands run on the GUI thread. The engine owns registration,
//! polling and recovery. No second OPC session and no simulated UI input.
use crate::app::state::{FolderReceipt, WatchedItems};
use crate::app::{App, Row, RowQuality, SessionState};
use crate::bff::model::{BrowseNode, Protocol, QualityKind, SessionId, Value};
use opclook_control::{MAX_LIMIT, MAX_NODES, MAX_RESPONSE};
use serde_json::{Value as Json, json};
use std::rc::Rc;
use std::time::{Duration, Instant};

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
        || (row.da_awaiting_sample && !row.paused && !row.da_unknown)
        || matches!(row.quality, RowQuality::Waiting(_) | RowQuality::NoData(_))
        || matches!(&row.quality, RowQuality::Server(q) if q.waiting_for_initial_data(protocol))
}

fn snapshot(
    app: &App,
    session: SessionId,
    filter: Option<&str>,
    issues: bool,
    limit: u16,
    targets: Option<&WatchedItems>,
) -> Result<Json, &'static str> {
    if limit > MAX_LIMIT {
        return Err("invalid_arguments");
    }
    let view = app.session(session).ok_or("session_missing")?;
    let disconnected = view.state != SessionState::Connected || app.recovering(session);
    let mut rows = Vec::new();
    let (mut good, mut uncertain, mut bad, mut pending) = (0usize, 0usize, 0usize, 0usize);
    // Keep room for the response envelope. Stop projecting rows, never
    // stop counting, and never truncate a NodeId to another valid ID.
    let mut budget = MAX_RESPONSE.saturating_sub(4096);
    let mut omitted = 0usize;
    for row in app.rows() {
        if row.session != session
            || targets.is_some_and(|items| !items.keys.contains(&row.key))
            || filter
                .is_some_and(|part| !row.item_id.contains(part) && !row.display_name.contains(part))
        {
            continue;
        }
        // A retained Watch sample can predate a pause or resume. An explicit
        // read during pause is still valid, but a prior read is not evidence
        // of a new sample. Preserve the existing IPC envelope and counters.
        let unavailable =
            disconnected || row.da_unknown || matches!(row.quality, RowQuality::Error(_));
        let retained = row.da_awaiting_sample || row.removing;
        let stale = unavailable || retained;
        let quality = if unavailable {
            bad += 1;
            "bad"
        } else if retained || waiting(row, view.protocol()) {
            pending += 1;
            "waiting"
        } else {
            match row.quality.kind() {
                QualityKind::Good => {
                    good += 1;
                    if issues {
                        continue;
                    }
                    "good"
                }
                QualityKind::Uncertain => {
                    uncertain += 1;
                    "uncertain"
                }
                QualityKind::Bad => {
                    bad += 1;
                    "bad"
                }
            }
        };
        if rows.len() >= usize::from(limit) || budget == 0 {
            continue;
        }
        let node = (row.item_id.len() <= 2048).then_some(row.item_id.as_str());
        let code = match &row.quality {
            RowQuality::Server(q) if !stale && !row.pending => Some(q.code),
            _ => None,
        };
        let (kind, value) = match quality {
            "good" | "uncertain" => scalar(&row.value),
            _ => ("unavailable", Json::Null),
        };
        let cost =
            192 + node.map_or(0, json_text_budget) + value.as_str().map_or(0, json_text_budget);
        if cost > budget {
            budget = 0;
            continue;
        }
        budget -= cost;
        if node.is_none() || kind == "omitted" {
            omitted += 1;
        }
        rows.push(Json::Array(vec![
            row.key.get().into(),
            node.into(),
            quality.into(),
            code.into(),
            value,
            kind.into(),
            row.timestamp.map(|t| t.timestamp_millis()).into(),
            row.times.received_at.map(|t| t.timestamp_millis()).into(),
            stale.into(),
        ]));
    }
    let total = good + uncertain + bad + pending;
    if targets.is_some_and(|items| items.keys.len() != total) {
        // A removed row can be replaced under the same name but a new key.
        return Err("watch_changed");
    }
    let matching = if issues { total - good } else { total };
    let mut reply = json!({
        "session": session.get(), "source": "watch", "total": total,
        "good": good, "uncertain": uncertain, "bad": bad, "waiting": pending,
        "truncated": rows.len() < matching, "omitted": omitted
    });
    if let Some(fields) = reply.as_object_mut() {
        if !rows.is_empty() {
            fields.insert(
                "columns".into(),
                json!([
                    "key",
                    "node",
                    "quality",
                    "code",
                    "value",
                    "type",
                    "timestamp",
                    "received_at",
                    "stale"
                ]),
            );
        }
        fields.insert("rows".into(), Json::Array(rows));
        if let Some(targets) = targets {
            fields.insert("added".into(), targets.added.into());
            fields.insert("browse_errors".into(), targets.errors.into());
            fields.insert("capped".into(), targets.capped.into());
        }
    }
    Ok(reply)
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
        Value::Str(v) if v.len() <= 256 => ("string", v.as_str().into()),
        Value::NodeId(v) if v.len() <= 256 => ("node_id", v.as_str().into()),
        Value::DateTime(t) => ("datetime", t.timestamp_millis().into()),
        _ => ("omitted", Json::Null),
    }
}

#[cfg(all(test, feature = "test-support"))]
mod tests;
