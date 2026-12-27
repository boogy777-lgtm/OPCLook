use crate::app::{
    App, CsvImportJob, CsvImportRow, CsvImportState,
    csv::{CsvServer, resolve_csv_session},
};
use crate::i18n::{Tr, fmt, tr};

/// UTF-8 byte order mark. Written first by the export (Excel only recognises a
/// UTF-8 CSV with it, otherwise Cyrillic and Chinese turn into mojibake) and
/// stripped by the import (a BOM in front of the header would hide it).
pub const CSV_BOM: char = '\u{feff}';

/// Serialize the signal table as CSV text (UTF-8 with BOM, `;` separated).
pub fn export_tree_csv(app: &App) -> String {
    let mut text = String::new();
    text.push(CSV_BOM);
    text.push_str("server;item_id;name;value;quality;time\n");
    for row in app.rows() {
        text.push_str(&format!(
            "{};{};{};{};{};{}\n",
            csv_escape(&row.server_label),
            csv_escape(&row.item_id),
            csv_escape(&row.display_name),
            csv_escape(&row.value.to_string()),
            csv_escape(row.quality.text()),
            csv_escape(&row.timestamp_text()),
        ));
    }
    text
}

/// Serialize the signal table to a file.
pub fn export_tree_csv_to_path(app: &App, path: &std::path::Path) -> std::io::Result<()> {
    std::fs::write(path, export_tree_csv(app))
}

const MAX_CSV_ISSUES: usize = 100;

#[derive(Debug, PartialEq, Eq)]
enum CsvIssueKind {
    MalformedQuote,
    MissingFields,
    EmptyItem,
}
#[derive(Debug, PartialEq, Eq)]
struct CsvIssue {
    line: usize,
    kind: CsvIssueKind,
}
#[derive(Default, Debug)]
struct CsvParseResult {
    rows: Vec<CsvImportRow>,
    issues: Vec<CsvIssue>,
    omitted: usize,
}
impl CsvParseResult {
    fn issue(&mut self, line: usize, kind: CsvIssueKind) {
        if self.issues.len() < MAX_CSV_ISSUES {
            self.issues.push(CsvIssue { line, kind });
        } else {
            self.omitted = self.omitted.saturating_add(1);
        }
    }
}

fn parse_csv_rows(text: &str) -> CsvParseResult {
    let mut result = CsvParseResult::default();
    let text = text.strip_prefix(CSV_BOM).unwrap_or(text);
    let mut chars = text.chars().peekable();
    let mut fields = Vec::new();
    let mut field = String::new();
    let mut field_started = false;
    let mut line = 1usize;
    let mut start = 1usize;
    let mut quoted = false;
    let mut closed = false;
    let mut malformed = false;
    let mut first = true;
    loop {
        let c = chars.next();
        if quoted {
            match c {
                Some('"') if chars.peek() == Some(&'"') => {
                    chars.next();
                    if fields.len() < 3 {
                        field.push('"');
                    }
                }
                Some('"') => {
                    quoted = false;
                    closed = true;
                }
                Some('\r') => {
                    if fields.len() < 3 {
                        field.push('\r');
                    }
                    if chars.peek() == Some(&'\n') {
                        chars.next();
                        if fields.len() < 3 {
                            field.push('\n');
                        }
                    }
                    line = line.saturating_add(1);
                }
                Some('\n') => {
                    if fields.len() < 3 {
                        field.push('\n');
                    }
                    line = line.saturating_add(1);
                }
                Some(ch) => {
                    if fields.len() < 3 {
                        field.push(ch);
                    }
                }
                None => {
                    malformed = true;
                    quoted = false;
                }
            }
            if c.is_some() {
                continue;
            }
        }
        match c {
            Some('"') if !field_started && !closed => {
                quoted = true;
                field_started = true;
            }
            Some('"') => {
                malformed = true;
                if fields.len() < 3 {
                    field.push('"');
                }
            }
            Some(';') => {
                if fields.len() < 3 {
                    fields.push(std::mem::take(&mut field));
                }
                field_started = false;
                closed = false;
            }
            Some('\r' | '\n') | None => {
                if c == Some('\r') && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                if fields.len() < 3 {
                    fields.push(std::mem::take(&mut field));
                }
                let blank = fields.len() == 1
                    && fields.first().is_some_and(|f| f.trim().is_empty())
                    && !malformed;
                if !blank {
                    let header = first
                        && fields
                            .first()
                            .is_some_and(|f| f.trim().eq_ignore_ascii_case("server"))
                        && fields
                            .get(1)
                            .is_some_and(|f| f.trim().eq_ignore_ascii_case("item_id"));
                    first = false;
                    if malformed {
                        result.issue(start, CsvIssueKind::MalformedQuote);
                    } else if !header {
                        match (fields.first(), fields.get(1)) {
                            (Some(server), Some(item)) if !item.trim().is_empty() => {
                                let item_id = item.trim().to_owned();
                                result.rows.push(CsvImportRow {
                                    line: start,
                                    server: server.trim().to_owned(),
                                    name: fields.get(2).cloned().unwrap_or_else(|| item_id.clone()),
                                    item_id,
                                });
                            }
                            (_, Some(_)) => result.issue(start, CsvIssueKind::EmptyItem),
                            _ => result.issue(start, CsvIssueKind::MissingFields),
                        }
                    }
                }
                fields.clear();
                field_started = false;
                malformed = false;
                closed = false;
                if c.is_none() {
                    break;
                }
                line = line.saturating_add(1);
                start = line;
            }
            Some(ch) => {
                if closed {
                    malformed = true;
                }
                field_started = true;
                if fields.len() < 3 {
                    field.push(ch);
                }
            }
        }
    }
    result
}

fn report_csv_issues(app: &mut App, parsed: &CsvParseResult) {
    let lang = app.lang();
    for issue in &parsed.issues {
        let kind = tr(
            lang,
            match issue.kind {
                CsvIssueKind::MalformedQuote => Tr::CsvMalformedQuote,
                CsvIssueKind::MissingFields => Tr::CsvMissingFields,
                CsvIssueKind::EmptyItem => Tr::CsvEmptyItem,
            },
        );
        app.journal.warn(fmt(
            lang,
            Tr::CsvIssueLine,
            &[&issue.line.to_string(), &kind],
        ));
    }
    if parsed.omitted > 0 {
        app.journal.warn(fmt(
            lang,
            Tr::CsvIssuesOmitted,
            &[&parsed.omitted.to_string()],
        ));
    }
}

/// Begin a modal CSV import (TFormLoad-style progress window). The job is
/// advanced a chunk at a time from the UI and supports cancel.
pub fn start_csv_import(app: &mut App, text: String) {
    let parsed = parse_csv_rows(&text);
    report_csv_issues(app, &parsed);
    let rows = parsed.rows;
    let total = rows.len();
    if total == 0 {
        app.journal.warn(tr(app.lang(), Tr::CsvNoSignals));
        return;
    }
    // The job pops rows from the end; store them reversed so the signals reach
    // the table in file order.
    let mut rows = rows;
    rows.reverse();
    app.csv_import = Some(CsvImportJob {
        state: if app.can_validate_csv() {
            CsvImportState::Preview
        } else {
            CsvImportState::Running
        },
        validation: Default::default(),
        total,
        processed: 0,
        loaded: 0,
        remaining: rows,
    });
}

/// Process one bounded batch on the UI thread. A stopped job never dispatches
/// more rows and stays visible until the user dismisses its summary.
pub(super) fn advance_import(app: &mut App) -> bool {
    let Some(job) = app.csv_import.as_mut() else {
        return false;
    };
    if matches!(
        job.state,
        CsvImportState::Validating | CsvImportState::Reviewed
    ) {
        return app.advance_csv_validation();
    }
    if job.state != CsvImportState::Running {
        return false;
    }
    let start = job
        .remaining
        .len()
        .saturating_sub(crate::constants::READ_MAX_ITEMS_PER_CALL);
    let rows = job.remaining.split_off(start);
    let count = rows.len();
    let loaded = append_rows(app, rows.into_iter().rev());
    if let Some(job) = &mut app.csv_import {
        job.processed += count;
        job.loaded += loaded;
        if job.remaining.is_empty() {
            job.state = CsvImportState::Completed;
        }
    }
    true
}

/// Load signal rows from CSV text synchronously. Returns the number of signals
/// added. Kept for tests and programmatic use.
pub fn import_tree_csv(app: &mut App, text: &str) -> usize {
    let parsed = parse_csv_rows(text);
    report_csv_issues(app, &parsed);
    append_rows(app, parsed.rows)
}

/// Group adjacent items for one server into one request. Grouping by server
/// across the whole file would reorder alternating server rows.
fn append_rows(app: &mut App, rows: impl IntoIterator<Item = CsvImportRow>) -> usize {
    let before = app.rows().len();
    let mut pending = None;
    let mut items = Vec::new();
    for row in rows {
        match resolve_csv_session(app, &row.server) {
            CsvServer::Session(session) => {
                if let Some(previous) = pending
                    && (previous != session
                        || items.len() >= crate::constants::READ_MAX_ITEMS_PER_CALL)
                {
                    app.add_items(previous, std::mem::take(&mut items));
                }
                pending = Some(session);
                items.push((row.item_id, row.name));
            }
            problem => report_csv_server_problem(app, &row, problem),
        }
    }
    if let Some(session) = pending {
        app.add_items(session, items);
    }
    app.rows().len().saturating_sub(before)
}

/// Journal why a CSV row was skipped.
pub(super) fn report_csv_server_problem(app: &mut App, row: &CsvImportRow, problem: CsvServer) {
    let lang = app.lang();
    let message = match problem {
        CsvServer::Session(_) => return,
        CsvServer::Empty => fmt(lang, Tr::CsvServerEmpty, &[&row.item_id]),
        CsvServer::NotFound => fmt(lang, Tr::CsvServerNotConnected, &[&row.server]),
        CsvServer::Ambiguous => fmt(lang, Tr::CsvServerAmbiguous, &[&row.server]),
    };
    app.journal.warn(fmt(
        lang,
        Tr::CsvIssueLine,
        &[&row.line.to_string(), &message],
    ));
}

/// Load signal rows from a CSV file. Returns the number of signals added.
pub fn import_tree_csv_from_path(app: &mut App, path: &std::path::Path) -> std::io::Result<usize> {
    let text = std::fs::read_to_string(path)?;
    Ok(import_tree_csv(app, &text))
}
pub(super) fn csv_escape(text: &str) -> String {
    if text.contains([';', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_string()
    }
}

pub(super) fn validation_dialog(
    app: &App,
    job: &CsvImportJob,
    kit: &rune_kit_core::Kit,
) -> rune_kit_core::Dialog {
    use super::{State, dismiss_import};
    use crate::app::csv::Check;
    use crate::bff::model::{MAX_ITEM_KEYS_PER_CONNECTION, VarType};
    use crate::constants::{ITEM_SPACING, TABLE_ROW_HEIGHT};
    use rune::{GrowthSpec, col, el, row, text};
    use rune_kit_core::{Button, ButtonVariant, Dialog};

    let lang = app.lang();
    let validating = job.state == CsvImportState::Validating;
    let over_limit = job.total > MAX_ITEM_KEYS_PER_CONNECTION;
    let hint = if over_limit {
        fmt(lang, Tr::CsvCheckLimit, &[&MAX_ITEM_KEYS_PER_CONNECTION])
    } else {
        fmt(lang, Tr::CsvCheckHint, &[&job.total])
    };
    let mut dialog = Dialog::new("import", tr(lang, Tr::LoadTreeDialog))
        .width(760.)
        .click_outside(false)
        .on_close(dismiss_import)
        .child(
            text(hint)
                .font(kit.ty.ui)
                .color(kit.c.text_base)
                .wrap_anywhere(),
        );
    if job.state != CsvImportState::Preview {
        let mono = kit.ty.mono;
        let c = kit.c;
        let viewport = col()
            .key("csv-viewport")
            .w_full()
            .h((job.total as f32 * TABLE_ROW_HEIGHT).min(260.))
            .scroll(rune::ScrollSpec {
                stick_bottom: false,
            });
        dialog = dialog.child(
            text(fmt(
                lang,
                Tr::CsvValidationProgress,
                &[&job.processed, &job.total, &job.validation.valid],
            ))
            .font(kit.ty.ui_medium)
            .color(c.text_base),
        );
        dialog = dialog.child(
            viewport.child(
                col()
                    .key("csv-rows")
                    .w_full()
                    // Validation mutates only the result slots. The physical
                    // line order stays fixed throughout the review.
                    .virtual_rows_version(job.total)
                    .growth(GrowthSpec::default())
                    .virtual_rows::<State>(
                        job.total,
                        TABLE_ROW_HEIGHT,
                        |_, i| i.to_string().into(),
                        move |s, i| {
                            let Some(job) = &s.app.csv_import else {
                                return el();
                            };
                            let Some(offset) = job.remaining.len().checked_sub(i.saturating_add(1))
                            else {
                                return el();
                            };
                            let Some((source, check)) = job
                                .remaining
                                .get(offset)
                                .zip(job.validation.results.get(offset))
                            else {
                                return el();
                            };
                            let lang = s.app.lang();
                            let (summary, color) = match check {
                                Check::Valid { vt, rights } => {
                                    let ty = crate::bff::da_variant::vt_name(VarType(*vt));
                                    (
                                        fmt(
                                            lang,
                                            Tr::CsvValidationFacts,
                                            &[
                                                &ty,
                                                &format!("0x{vt:04X}"),
                                                &format!("0x{rights:08X}"),
                                            ],
                                        ),
                                        c.success.fg,
                                    )
                                }
                                Check::Waiting => {
                                    (tr(lang, Tr::FilterWaiting).to_owned(), c.text_muted)
                                }
                                Check::Rejected(error) => (error.to_string(), c.danger.fg),
                                Check::Unavailable(reason) => {
                                    (tr(lang, *reason).to_owned(), c.warning.fg)
                                }
                            };
                            fn short(text: &str) -> &str {
                                text.get(..text.floor_char_boundary(512))
                                    .unwrap_or_default()
                            }
                            let server = short(&source.server);
                            let item = short(&source.item_id);
                            let detail = format!("{} · {server} · {item} · {summary}", source.line);
                            row()
                                .w_full()
                                .h(TABLE_ROW_HEIGHT)
                                .center_y()
                                .gap(ITEM_SPACING.0)
                                .child(
                                    text(source.line.to_string())
                                        .w(54.)
                                        .font(mono)
                                        .color(c.text_muted),
                                )
                                .child(
                                    text(server)
                                        .w(125.)
                                        .truncate()
                                        .font(mono)
                                        .color(c.text_muted),
                                )
                                .child(text(item).w(180.).truncate().font(mono).color(c.text_base))
                                .child(
                                    text(summary)
                                        .grow(1.)
                                        .shrink()
                                        .truncate()
                                        .font(mono)
                                        .color(color),
                                )
                                .help(detail)
                        },
                    ),
            ),
        );
    }
    let footer = row()
        .w_full()
        .center_y()
        .gap(ITEM_SPACING.0)
        .child(
            Button::new(tr(lang, Tr::CsvCheck))
                .disabled(validating || over_limit)
                .on_press(|s: &mut State| s.app.start_csv_validation())
                .build(kit)
                .key("csv-check"),
        )
        .child(el().grow(1.))
        .child(
            Button::new(tr(lang, Tr::Cancel))
                .on_press(dismiss_import)
                .build(kit),
        )
        .child(
            Button::new(tr(lang, Tr::CsvImportAll))
                .variant(ButtonVariant::Contrast)
                .disabled(validating)
                .on_press(|s: &mut State| s.app.begin_csv_import())
                .build(kit)
                .key("csv-import"),
        );
    dialog.footer(footer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bff::model::{EndpointSpec, Value};

    fn app_with(servers: &[&str]) -> App {
        let mut app = App::new_test();
        for (index, address) in servers.iter().enumerate() {
            app.seed_session(
                crate::bff::model::SessionId::new(index as u64 + 1).unwrap(),
                EndpointSpec::da("", *address),
            );
        }
        app
    }

    #[test]
    fn validation_reports_physical_lines_by_session_without_touching_watch() {
        use crate::app::csv::Check;
        use crate::bff::model::{BackendMsg, CommandKind, EventKind, SessionId};
        let mut app = app_with(&["A.OPC", "B.OPC"]);
        app.record_dispatches_for_test();
        start_csv_import(
            &mut app,
            "server;item_id;name\nA.OPC;x;\"A\nx\"\nB.OPC;y;y\nA.OPC;z;z\nmissing;tag;tag".into(),
        );
        assert!(!advance_import(&mut app));
        assert!(app.dispatched_for_test().is_empty());
        app.start_csv_validation();
        let sent = app.dispatched_for_test();
        assert_eq!(sent.len(), 2);
        assert!(matches!(&sent[0].kind, CommandKind::DaValidate { items }
            if items == &vec![(2, "x".to_owned()), (5, "z".to_owned())]));
        assert!(matches!(&sent[1].kind, CommandKind::DaValidate { items }
            if items == &vec![(4, "y".to_owned())]));
        let first = SessionId::FIRST;
        let second = SessionId::new(2).unwrap();
        app.on_event_for_test_with_request(
            second,
            sent[1].request_id.unwrap(),
            EventKind::DaValidated {
                results: vec![(4, Ok((5, 3)))],
            },
        );
        app.on_event_for_test_with_request(
            first,
            sent[0].request_id.unwrap(),
            EventKind::DaValidated {
                results: vec![(5, Err(BackendMsg::raw("unknown tag"))), (2, Ok((3, 1)))],
            },
        );
        assert!(advance_import(&mut app));
        let job = app.csv_import.as_ref().unwrap();
        assert_eq!(job.state, CsvImportState::Reviewed);
        assert_eq!((job.processed, job.validation.valid), (4, 2));
        assert!(matches!(&job.validation.results[..], [
            Check::Unavailable(Tr::CsvUnresolved), Check::Rejected(message),
            Check::Valid {vt: 5, rights: 3}, Check::Valid {vt: 3, rights: 1}
        ] if message.as_ref() == "unknown tag"));
        assert!(app.rows().is_empty());
        app.begin_csv_import();
        assert!(advance_import(&mut app));
        assert_eq!(
            app.rows()
                .iter()
                .map(|row| row.item_id.as_str())
                .collect::<Vec<_>>(),
            ["x", "y", "z"]
        );
    }

    #[test]
    fn validation_batches_reject_duplicate_missing_and_late_results() {
        use crate::app::csv::Check;
        use crate::bff::model::{CommandKind, EventKind, SessionId};
        let mut app = app_with(&["A.OPC"]);
        app.record_dispatches_for_test();
        start_csv_import(&mut app, "A.OPC;x;x\n".repeat(257));
        app.start_csv_validation();
        assert!(!advance_import(&mut app));
        let sent = app.dispatched_for_test();
        assert_eq!(sent.len(), 1);
        assert!(matches!(&sent[0].kind, CommandKind::DaValidate { items } if items.len() == 256));
        let session = SessionId::FIRST;
        app.on_event_for_test_with_request(
            session,
            sent[0].request_id.unwrap(),
            EventKind::DaValidated {
                results: vec![(1, Ok((2, 1))), (1, Ok((2, 1))), (257, Ok((5, 3)))],
            },
        );
        assert!(advance_import(&mut app));
        let job = app.csv_import.as_ref().unwrap();
        assert_eq!((job.processed, job.validation.valid), (256, 0));
        assert!(matches!(job.validation.results[0], Check::Waiting));
        assert!(
            job.validation.results[1..]
                .iter()
                .all(|c| matches!(c, Check::Unavailable(Tr::CsvInvalidReply)))
        );
        let next = app.dispatched_for_test();
        assert_eq!(next.len(), 2);
        assert!(
            matches!(&next[1].kind, CommandKind::DaValidate { items } if items.len() == 1 && items[0].0 == 257)
        );
        app.cancel_csv_preview();
        assert!(app.pending_request_ids_for_test(session).is_empty());
        app.on_event_for_test_with_request(
            session,
            next[1].request_id.unwrap(),
            EventKind::DaValidated {
                results: vec![(257, Ok((5, 3)))],
            },
        );
        assert!(app.csv_import.is_none());
        assert!(app.rows().is_empty());
    }

    #[test]
    fn validation_stops_when_session_changes_and_rejects_ambiguous_names() {
        use crate::app::csv::Check;
        use crate::bff::model::SessionId;
        let mut app = app_with(&["A.OPC", "B.OPC", "B.OPC"]);
        app.record_dispatches_for_test();
        start_csv_import(&mut app, "A.OPC;x;x\nB.OPC;y;y".into());
        app.start_csv_validation();
        assert_eq!(app.dispatched_for_test().len(), 1);
        app.sessions[0].context_generation = Some(2);
        assert!(advance_import(&mut app));
        let job = app.csv_import.as_ref().unwrap();
        assert_eq!(job.state, CsvImportState::Reviewed);
        assert!(matches!(
            &job.validation.results[..],
            [
                Check::Unavailable(Tr::CsvUnresolved),
                Check::Unavailable(Tr::CsvValidationStale)
            ]
        ));
        assert!(
            app.pending_request_ids_for_test(SessionId::FIRST)
                .is_empty()
        );
        assert!(app.rows().is_empty());
    }

    #[test]
    fn completed_csv_checks_expire_per_server_during_validation_and_review() {
        use crate::app::csv::Check;
        use crate::bff::model::{EventKind, SessionId};
        let mut app = app_with(&["A.OPC", "B.OPC"]);
        app.record_dispatches_for_test();
        start_csv_import(&mut app, "A.OPC;x;x\nB.OPC;y;y".into());
        app.start_csv_validation();
        let reply = |app: &mut App, session: SessionId, line: usize| {
            let id = app.pending_request_ids_for_test(session)[0];
            app.on_event_for_test_with_request(
                session,
                id,
                EventKind::DaValidated {
                    results: vec![(line, Ok((3, 1)))],
                },
            );
        };
        reply(&mut app, SessionId::FIRST, 1);
        assert!(advance_import(&mut app));
        assert_eq!(app.csv_import.as_ref().unwrap().validation.valid, 1);
        app.sessions[0].context_generation = Some(2);
        assert!(advance_import(&mut app));
        let job = app.csv_import.as_ref().unwrap();
        assert_eq!(job.validation.valid, 0);
        assert!(matches!(
            &job.validation.results[..],
            [Check::Waiting, Check::Unavailable(Tr::CsvValidationStale)]
        ));
        reply(&mut app, SessionId::new(2).unwrap(), 2);
        assert!(advance_import(&mut app));
        let job = app.csv_import.as_ref().unwrap();
        assert_eq!(job.state, CsvImportState::Reviewed);
        assert_eq!(job.validation.valid, 1);
        app.sessions[1].context_generation = Some(2);
        assert!(advance_import(&mut app));
        assert_eq!(app.csv_import.as_ref().unwrap().validation.valid, 0);
        assert!(!advance_import(&mut app));
        assert_eq!(app.dispatched_for_test().len(), 2);
        assert!(app.rows().is_empty());
    }

    #[test]
    fn import_keeps_file_order_and_counts_only_inserted_rows() {
        let mut app = app_with(&["A.OPC", "B.OPC"]);
        start_csv_import(&mut app, "server;item_id;name\nA.OPC;first;one\nB.OPC;second;two\nA.OPC;third;three\nA.OPC;first;duplicate\n".into());
        app.begin_csv_import();
        assert!(advance_import(&mut app));
        assert!(!advance_import(&mut app));
        let job = app.csv_import.as_ref().unwrap();
        assert_eq!(job.state, CsvImportState::Completed);
        assert_eq!((job.processed, job.loaded), (4, 3));
        assert_eq!(
            app.rows()
                .iter()
                .map(|r| r.item_id.as_str())
                .collect::<Vec<_>>(),
            ["first", "second", "third"]
        );
    }

    #[test]
    fn cancelling_prevents_dispatch_of_next_batch() {
        let mut app = app_with(&["A.OPC"]);
        let batch = crate::constants::READ_MAX_ITEMS_PER_CALL;
        let mut file = String::from("server;item_id;name\n");
        for i in 0..=batch {
            file.push_str(&format!("A.OPC;tag{i};name{i}\n"));
        }
        start_csv_import(&mut app, file);
        app.begin_csv_import();
        assert!(advance_import(&mut app));
        let job = app.csv_import.as_mut().unwrap();
        assert_eq!(job.state, CsvImportState::Running);
        assert_eq!(job.processed, batch);
        job.state = CsvImportState::Cancelled;
        assert!(!advance_import(&mut app));
        assert_eq!(app.rows().len(), batch);
    }

    #[test]
    fn a5_exact_server_match_beats_an_earlier_substring_match() {
        // "A.OPC.2" comes first and contains "A.OPC": the old code picked it.
        let app = app_with(&["A.OPC.2", "A.OPC"]);
        assert_eq!(
            resolve_csv_session(&app, "A.OPC"),
            CsvServer::Session(crate::bff::model::SessionId::new(2).unwrap())
        );
        assert_eq!(
            resolve_csv_session(&app, "a.opc.2"),
            CsvServer::Session(crate::bff::model::SessionId::new(1).unwrap())
        );
    }

    #[test]
    fn a5_empty_server_is_a_row_error_not_the_first_session() {
        let mut app = app_with(&["A.OPC", "B.OPC"]);
        assert_eq!(resolve_csv_session(&app, ""), CsvServer::Empty);
        assert_eq!(resolve_csv_session(&app, "   "), CsvServer::Empty);
        let added = import_tree_csv(&mut app, "server;item_id;name\n;Tag1;One\n");
        assert_eq!(added, 0);
        assert!(
            app.rows().is_empty(),
            "nothing may land in the first session"
        );
        let log: Vec<String> = app
            .journal
            .entries()
            .iter()
            .map(|e| e.render(crate::i18n::Lang::Ru))
            .collect();
        assert!(
            log.iter()
                .any(|l| l.contains("Tag1") && l.contains("не указан")),
            "{log:?}"
        );
    }

    #[test]
    fn a5_substring_is_only_a_fallback_and_must_be_unambiguous() {
        let app = app_with(&["Vendor.Alpha.OPC", "Vendor.Beta.OPC"]);
        assert_eq!(
            resolve_csv_session(&app, "alpha"),
            CsvServer::Session(crate::bff::model::SessionId::new(1).unwrap())
        );
        assert_eq!(resolve_csv_session(&app, "Vendor"), CsvServer::Ambiguous);
        assert_eq!(resolve_csv_session(&app, "Gamma"), CsvServer::NotFound);
    }

    #[test]
    fn a6_export_starts_with_a_bom_for_excel() {
        let app = app_with(&["A.OPC"]);
        let text = export_tree_csv(&app);
        assert!(text.starts_with(CSV_BOM));
        assert!(text.trim_start_matches(CSV_BOM).starts_with("server;"));
    }

    #[test]
    fn a6_import_ignores_a_bom_in_front_of_the_header() {
        let rows = parse_csv_rows("\u{feff}server;item_id;name\r\nA.OPC;Tag1;One\r\n").rows;
        assert_eq!(rows.len(), 1, "the header must not become a data row");
        assert_eq!(rows[0].server, "A.OPC");
        assert_eq!(rows[0].item_id, "Tag1");
        assert_eq!(rows[0].name, "One");
    }

    #[test]
    fn a6_quoted_fields_with_newlines_and_separators_roundtrip() {
        let mut app = app_with(&["A.OPC"]);
        let nasty = "Line one\nLine \"two\"; and more\r\nthird";
        let key = app.seed_row(
            crate::bff::model::SessionId::new(1).unwrap(),
            "Tag.1",
            nasty,
            Value::I64(5),
        );
        let plain = app.seed_row(
            crate::bff::model::SessionId::new(1).unwrap(),
            "Tag.2",
            "Plain",
            Value::I64(6),
        );
        assert!(key != plain);
        let text = export_tree_csv(&app);
        let rows = parse_csv_rows(&text).rows;
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert_eq!(rows[0].name, nasty);
        assert_eq!(rows[1].name, "Plain");

        let mut other = app_with(&["A.OPC"]);
        assert_eq!(import_tree_csv(&mut other, &text), 2);
        assert_eq!(other.rows().len(), 2);
        assert_eq!(other.rows()[0].display_name, nasty);
        assert_eq!(other.rows()[0].item_id, "Tag.1");
    }

    #[test]
    fn diagnostics_track_physical_lines_and_preserve_valid_records() {
        let parsed = parse_csv_rows(
            "serverName;id;\"a\r\nb;\"\"c\"\"\"\r\n\rmissing\nA;\rB;x;bad\"quote\rC;y;\"unterminated",
        );
        assert_eq!(parsed.rows.len(), 1);
        assert_eq!(parsed.rows[0].server, "serverName");
        assert_eq!(parsed.rows[0].name, "a\r\nb;\"c\"");
        assert_eq!(
            parsed.issues,
            vec![
                CsvIssue {
                    line: 4,
                    kind: CsvIssueKind::MissingFields
                },
                CsvIssue {
                    line: 5,
                    kind: CsvIssueKind::EmptyItem
                },
                CsvIssue {
                    line: 6,
                    kind: CsvIssueKind::MalformedQuote
                },
                CsvIssue {
                    line: 7,
                    kind: CsvIssueKind::MalformedQuote
                }
            ]
        );
    }

    #[test]
    fn issue_collection_is_bounded() {
        let parsed = parse_csv_rows(&"missing\n".repeat(MAX_CSV_ISSUES + 7));
        assert_eq!(parsed.issues.len(), MAX_CSV_ISSUES);
        assert_eq!(parsed.omitted, 7);
    }

    #[test]
    fn extra_columns_are_discarded_but_quotes_are_validated() {
        let input = format!("A;tag;name;{}\nB;id;ok;bad\"quote", ";".repeat(100_000));
        let parsed = parse_csv_rows(&input);
        assert_eq!(parsed.rows.len(), 1);
        assert_eq!(parsed.rows[0].name, "name");
        assert_eq!(
            parsed.issues,
            vec![CsvIssue {
                line: 2,
                kind: CsvIssueKind::MalformedQuote
            }]
        );
    }

    #[test]
    fn both_import_paths_report_parse_errors_and_source_lines() {
        for modal in [false, true] {
            let mut app = app_with(&["A.OPC"]);
            app.journal.clear();
            let input = "server;item_id;name\nmissing\nA.OPC;T;ok";
            if modal {
                start_csv_import(&mut app, input.to_owned());
            } else {
                assert_eq!(import_tree_csv(&mut app, input), 1);
            }
            assert!(app.journal.entries().iter().any(|entry| matches!(&entry.message, crate::journal::JournalMessage::Plain(text) if text.contains('2'))));
        }
    }

    #[test]
    fn interactive_import_keeps_the_file_order() {
        let mut app = app_with(&["A.OPC"]);
        start_csv_import(
            &mut app,
            "server;item_id;name\nA.OPC;T1;One\nA.OPC;T2;Two\nA.OPC;T3;Three\n".to_string(),
        );
        let job = app.csv_import.as_mut().expect("job");
        let popped: Vec<String> = std::iter::from_fn(|| job.remaining.pop())
            .map(|r| r.item_id)
            .collect();
        assert_eq!(popped, ["T1", "T2", "T3"]);
    }
}
