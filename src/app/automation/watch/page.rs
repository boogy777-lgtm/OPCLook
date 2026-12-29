//! One projection for inspect, watch and the interactive page. No subscription,
//! reads, mutable GUI selection, or retained data on the IPC thread.
use super::super::{NAME_BYTES, Outcome, short, state_name};
use super::*;
use opclook_contract::model::MAX_ITEM_KEYS_PER_CONNECTION;
use opclook_control::MAX_NODE_BYTES;
use std::cmp::Ordering;

const TYPE_BYTES: usize = 96;
const QUALITY_BYTES: usize = 256;
const PAGE_ENVELOPE_BYTES: usize = 4096;

#[derive(Default)]
pub(in super::super) struct Page<'a> {
    pub offset: u32,
    pub limit: u16,
    pub keys: &'a [u64],
    pub filter: Option<&'a str>,
    pub quality: Option<&'a str>,
    pub sort: Option<&'a str>,
    pub desc: bool,
}

#[derive(Default)]
struct Counts {
    good: usize,
    uncertain: usize,
    bad: usize,
    waiting: usize,
}

struct Sample<'a> {
    row: &'a Row,
    quality: &'static str,
    stale: bool,
}

impl Counts {
    fn observe<'a>(&mut self, row: &'a Row, protocol: Protocol, disconnected: bool) -> Sample<'a> {
        // A retained sample can predate a pause or resume. An explicit read
        // during pause is still valid, but the prior value is not current.
        let unavailable =
            disconnected || row.da_unknown || matches!(row.quality, RowQuality::Error(_));
        let retained = row.da_awaiting_sample || row.removing;
        let quality = if unavailable {
            self.bad += 1;
            "bad"
        } else if retained || waiting(row, protocol) {
            self.waiting += 1;
            "waiting"
        } else {
            match row.quality.kind() {
                QualityKind::Good => {
                    self.good += 1;
                    "good"
                }
                QualityKind::Uncertain => {
                    self.uncertain += 1;
                    "uncertain"
                }
                QualityKind::Bad => {
                    self.bad += 1;
                    "bad"
                }
            }
        };
        Sample {
            row,
            quality,
            stale: unavailable || retained,
        }
    }
}

impl Sample<'_> {
    fn available(&self) -> bool {
        matches!(self.quality, "good" | "uncertain")
    }

    fn columns(&self, ui: bool, budget: &mut usize, omitted: &mut usize) -> Option<Json> {
        let row = self.row;
        let node = (row.item_id.len() <= MAX_NODE_BYTES).then_some(row.item_id.as_str());
        let code = match &row.quality {
            RowQuality::Server(q) if !self.stale && !row.pending => Some(q.code),
            _ => None,
        };
        let (kind, value) = if self.available() {
            scalar(&row.value)
        } else {
            ("unavailable", Json::Null)
        };
        let mut cost =
            192 + node.map_or(0, json_text_budget) + value.as_str().map_or(0, json_text_budget);
        let name = short(&row.display_name, NAME_BYTES);
        let data_type = row.data_type.as_deref().map(|t| short(t, TYPE_BYTES));
        let detail = short(row.quality.text(), QUALITY_BYTES);
        if ui {
            cost += 32
                + json_text_budget(name)
                + data_type.map_or(0, json_text_budget)
                + json_text_budget(detail);
        }
        *budget = budget.checked_sub(cost)?;
        if node.is_none() || kind == "omitted" {
            *omitted += 1;
        }
        let key = if ui {
            Json::String(row.key.to_string())
        } else {
            row.key.get().into()
        };
        let mut cells = Vec::with_capacity(if ui { 13 } else { 9 });
        cells.extend([
            key,
            node.into(),
            self.quality.into(),
            code.into(),
            value,
            kind.into(),
            row.timestamp.map(|t| t.timestamp_millis()).into(),
            row.times.received_at.map(|t| t.timestamp_millis()).into(),
            self.stale.into(),
        ]);
        if ui {
            cells.extend([
                Json::from(name),
                data_type.into(),
                detail.into(),
                row.paused.into(),
            ]);
        }
        Some(Json::Array(cells))
    }

    fn compare(&self, rhs: &Self, sort: &str) -> Ordering {
        let a = self.row;
        let b = rhs.row;
        match sort {
            "node" => short(&a.item_id, MAX_NODE_BYTES).cmp(short(&b.item_id, MAX_NODE_BYTES)),
            "name" => short(&a.display_name, NAME_BYTES).cmp(short(&b.display_name, NAME_BYTES)),
            "quality" => self.quality.cmp(rhs.quality),
            "type" => a
                .data_type
                .as_deref()
                .map(|s| short(s, TYPE_BYTES))
                .cmp(&b.data_type.as_deref().map(|s| short(s, TYPE_BYTES))),
            "timestamp" => a.timestamp.cmp(&b.timestamp),
            "received_at" => a.times.received_at.cmp(&b.times.received_at),
            "value" if self.available() && rhs.available() => value_cmp(&a.value, &b.value),
            "value" => self.available().cmp(&rhs.available()),
            _ => Ordering::Equal,
        }
        .then_with(|| a.key.cmp(&b.key))
    }
}

// Mixed OPC types form separate groups. Never cast integer counters to f64.
fn value_cmp(a: &Value, b: &Value) -> Ordering {
    use Value::*;
    let rank = |v: &Value| match v {
        Bool(_) => 1,
        I64(_) | U64(_) => 2,
        F64(_) => 3,
        DateTime(_) => 4,
        Str(_) | NodeId(_) => 5,
        _ => 0,
    };
    match (a, b) {
        (I64(a), I64(b)) => a.cmp(b),
        (U64(a), U64(b)) => a.cmp(b),
        (I64(a), U64(b)) => i128::from(*a).cmp(&i128::from(*b)),
        (U64(a), I64(b)) => i128::from(*a).cmp(&i128::from(*b)),
        (F64(a), F64(b)) => a.total_cmp(b),
        (Bool(a), Bool(b)) => a.cmp(b),
        (DateTime(a), DateTime(b)) => a.cmp(b),
        (Str(a) | NodeId(a), Str(b) | NodeId(b)) => {
            short(a, SCALAR_TEXT_BYTES).cmp(short(b, SCALAR_TEXT_BYTES))
        }
        _ => rank(a).cmp(&rank(b)),
    }
}

impl Page<'_> {
    pub(in super::super) fn read(&self, app: &App, session: SessionId) -> Outcome {
        self.project(app, session, None, true)
    }

    pub(super) fn project(
        &self,
        app: &App,
        session: SessionId,
        targets: Option<&WatchedItems>,
        ui: bool,
    ) -> Outcome {
        if self.limit > MAX_LIMIT {
            return Err("invalid_arguments");
        }
        let view = app.session(session).ok_or("session_missing")?;
        let disconnected = view.state != SessionState::Connected || app.recovering(session);
        let mut counts = Counts::default();
        let mut matching = 0usize;
        let offset = self.offset as usize;
        let limit = usize::from(self.limit);
        let mut samples = Vec::with_capacity(limit);
        let sort = self
            .sort
            .or(self.desc.then_some("key"))
            .filter(|_| limit > 0);
        let search = self.filter.filter(|_| ui).map(str::to_lowercase);
        for row in app.rows() {
            if row.session != session
                || targets.is_some_and(|items| !items.keys.contains(&row.key))
                || (!self.keys.is_empty() && !self.keys.contains(&u64::from(row.key.get())))
                || (!ui
                    && self.filter.is_some_and(|part| {
                        !row.item_id.contains(part) && !row.display_name.contains(part)
                    }))
            {
                continue;
            }
            // Legacy inspect counts the textual subset. The interactive page
            // always keeps the complete session counters above its filters.
            let sample = counts.observe(row, view.protocol(), disconnected);
            let accepted = match self.quality {
                None => true,
                Some("issues") => sample.quality != "good",
                Some("stale") => sample.stale,
                Some(q) => sample.quality == q,
            };
            if !accepted
                || search.as_deref().is_some_and(|part| {
                    !short(&row.item_id, MAX_NODE_BYTES)
                        .to_lowercase()
                        .contains(part)
                        && !short(&row.display_name, NAME_BYTES)
                            .to_lowercase()
                            .contains(part)
                })
            {
                continue;
            }
            if sort.is_some() || (matching >= offset && samples.len() < limit) {
                if samples.len() >= MAX_ITEM_KEYS_PER_CONNECTION {
                    return Err("too_many_rows");
                }
                samples.push(sample);
            }
            matching += 1;
        }
        let total = counts.good + counts.uncertain + counts.bad + counts.waiting;
        if targets.is_some_and(|items| items.keys.len() != total)
            || (!self.keys.is_empty() && total != self.keys.len())
        {
            // A removed row can be replaced under the same name but a new key.
            return Err("watch_changed");
        }
        let visible = if let Some(sort) = sort {
            // Partition in linear time and order only the requested window.
            // No cloned strings, compound OPC values or persistent cache.
            let cmp = |a: &Sample<'_>, b: &Sample<'_>| {
                let order = a.compare(b, sort);
                if self.desc { order.reverse() } else { order }
            };
            if offset > 0 && offset < samples.len() {
                samples.select_nth_unstable_by(offset, cmp);
            }
            let tail = samples.get_mut(offset..).unwrap_or_default();
            if limit < tail.len() {
                tail.select_nth_unstable_by(limit, cmp);
            }
            let end = limit.min(tail.len());
            let window = tail.get_mut(..end).unwrap_or_default();
            window.sort_unstable_by(cmp);
            window
        } else {
            samples.as_mut_slice()
        };
        let mut rows = Vec::with_capacity(visible.len());
        let mut budget = MAX_RESPONSE.saturating_sub(PAGE_ENVELOPE_BYTES);
        let mut omitted = 0usize;
        for sample in visible {
            let Some(row) = sample.columns(ui, &mut budget, &mut omitted) else {
                break;
            };
            rows.push(row);
        }
        if !self.keys.is_empty() && rows.len() != self.keys.len() {
            return Err("selection_too_large");
        }
        let end = offset.saturating_add(rows.len());
        let mut reply = json!({
            "session": session.get(), "source": "watch", "total": total,
            "good": counts.good, "uncertain": counts.uncertain, "bad": counts.bad, "waiting": counts.waiting,
            "truncated": end < matching, "omitted": omitted
        });
        if let Some(fields) = reply.as_object_mut() {
            if !rows.is_empty() || ui {
                let mut columns = vec![
                    "key",
                    "node",
                    "quality",
                    "code",
                    "value",
                    "type",
                    "timestamp",
                    "received_at",
                    "stale",
                ];
                if ui {
                    columns.extend(["name", "data_type", "detail", "paused"]);
                }
                fields.insert("columns".into(), json!(columns));
            }
            if ui {
                fields.insert("matching".into(), matching.into());
                fields.insert("offset".into(), offset.into());
                fields.insert(
                    "next".into(),
                    (end < matching && end > offset).then_some(end).into(),
                );
                fields.insert("state".into(), state_name(app, session, view.state).into());
                fields.insert("revision".into(), app.rows_revision.to_string().into());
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
}
