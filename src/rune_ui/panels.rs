//! Auxiliary views share the application model with the main workspace.
//! Rune owns transient editing, focus and drag state.

pub mod csv;
mod files;
mod palette;

pub(super) use files::{load_tree_csv, save_tree_csv};

use super::State;
use crate::app::{App, BottomTab, CsvImportJob, CsvImportState, SessionState};
use crate::columns::ColumnId;
use crate::constants::{BOTTOM_PANEL_DEFAULT_HEIGHT, ITEM_SPACING, TABLE_ROW_HEIGHT};
use crate::i18n::{Tr, fmt, tr};
use crate::journal::Level;
use rune::{Cx, El, GrowthSpec, Key, ScrollSpec, TextEdit, col, el, row, text};
use rune_kit_core::{
    Button, ButtonVariant, Checkbox, Dialog, Kit, Progress, SortableItem, SortableList,
    SortableState, TextArea,
};

#[derive(Default)]
pub(super) struct PanelState {
    script: TextEdit,
    script_loaded: bool,
    query: TextEdit,
    node: TextEdit,
    columns: SortableState,
}

/// Prepare data which cannot be fetched from the immutable view function.
/// Returns whether another commit is needed, including a job's final frame.
pub(super) fn sync(s: &mut State) -> bool {
    let mut dirty = csv::advance_import(&mut s.app);
    if !s.panels.script_loaded {
        s.panels.script = TextEdit::new(s.app.script_text.clone());
        s.panels.script_loaded = true;
        dirty = true;
    }
    let about = &mut s.app.dialogs.about;
    if about.open && about.certificate_subject.is_none() {
        about.certificate_subject = Some(crate::bff::ua::client_cert_subject());
        dirty = true;
    } else if !about.open {
        about.certificate_subject = None;
    }
    if s.app.dialogs.palette.open && s.app.dialogs.palette.focus_pending {
        s.app.prepare_palette_context();
        let palette = &mut s.app.dialogs.palette;
        s.panels.query = TextEdit::new(palette.query.clone());
        s.panels.node = TextEdit::new(palette.browse_node.clone());
        palette.focus_pending = false;
        dirty = true;
    }
    dirty
}

pub(super) fn editing(s: &State) -> bool {
    (active_tab(&s.app) == Some(BottomTab::Script) && s.panels.script.focused)
        || (s.app.dialogs.palette.open && (s.panels.query.focused || s.panels.node.focused))
}

pub(super) fn toggle_journal(app: &mut App) {
    let options = &mut app.settings.view.options;
    options.show_log = !options.show_log;
    if options.show_log {
        app.bottom_tab = BottomTab::Journal;
    }
    app.persist_settings();
}

pub(super) fn toggle_script(app: &mut App) {
    let options = &mut app.settings.view.options;
    options.show_script = !options.show_script;
    if options.show_script {
        app.bottom_tab = BottomTab::Script;
    }
    app.persist_settings();
}

fn active_tab(app: &App) -> Option<BottomTab> {
    let options = &app.settings.view.options;
    match (options.show_log, options.show_script) {
        (false, false) => None,
        (true, false) => Some(BottomTab::Journal),
        (false, true) => Some(BottomTab::Script),
        (true, true) => Some(app.bottom_tab),
    }
}

pub(super) fn view(s: &State, cx: &mut Cx<State>, k: &Kit) -> Option<El> {
    let app = &s.app;
    let lang = app.lang();
    let selected = active_tab(app)?;
    let options = &app.settings.view.options;
    let mut bar = row().w_full().center_y().gap(ITEM_SPACING.0).flex_wrap();
    for (tab, title, enabled) in [
        (BottomTab::Journal, Tr::JournalTab, options.show_log),
        (BottomTab::Script, Tr::ScriptTab, options.show_script),
    ] {
        if enabled {
            bar = bar.child(
                Button::new(tr(lang, title))
                    .variant(if selected == tab {
                        ButtonVariant::Outline
                    } else {
                        ButtonVariant::Ghost
                    })
                    .pressed(selected == tab)
                    .on_press(move |s: &mut State| s.app.bottom_tab = tab)
                    .build(k)
                    .key(format!("tab-{tab:?}")),
            );
        }
    }
    type Tool = (Tr, fn(&mut State));
    let (tools, note): (&[Tool], _) = match selected {
        BottomTab::Journal => (
            &[
                (Tr::Clear, |s| s.app.journal.clear()),
                (Tr::SaveJournal, |s| files::save_journal(&mut s.app)),
                (Tr::LoadJournal, |s| files::load_journal(&mut s.app)),
            ],
            text(fmt(lang, Tr::EntriesCount, &[&app.journal.entries().len()])),
        ),
        BottomTab::Script => (
            &[
                (Tr::SaveScriptLabel, |s| files::save_script_file(&mut s.app)),
                (Tr::LoadScriptLabel, |s| {
                    files::load_script_file(&mut s.app);
                    if s.panels.script.text != s.app.script_text {
                        s.panels.script = TextEdit::new(s.app.script_text.clone());
                    }
                }),
            ],
            text(tr(lang, Tr::ScriptsNotImpl)).help(app.script_protocol_note()),
        ),
    };
    bar = bar.child(
        note.font(k.ty.ui)
            .color(k.c.text_muted)
            .grow(1.0)
            .shrink()
            .truncate(),
    );
    for &(title, run) in tools {
        bar = bar.child(
            Button::new(tr(lang, title))
                .on_press(run)
                .build(k)
                .key(format!("tool-{title:?}")),
        );
    }
    let body = match selected {
        BottomTab::Journal => journal(app, k),
        BottomTab::Script => TextArea::new(&s.panels.script)
            .label(tr(lang, Tr::ScriptTab))
            .width(None)
            .max_height(
                cx.layout_with("script", |[_, _, _, h]| h)
                    .unwrap_or(BOTTOM_PANEL_DEFAULT_HEIGHT),
            )
            .scroll_bar(true)
            .return_inserts_newline(true)
            .line_home_end(true)
            .on_edit(|s: &mut State| &mut s.panels.script)
            .on_change(|s: &mut State, _| s.app.script_text.clone_from(&s.panels.script.text))
            .build(k)
            .key("script"),
    };
    Some(
        col()
            .key("bottom")
            .w_full()
            .grow(1.0)
            .shrink()
            .min_h(0.0)
            .fill(k.c.bg_base)
            .px(ITEM_SPACING.0)
            .py(ITEM_SPACING.1)
            .gap(ITEM_SPACING.1)
            .child(bar)
            .child(body.grow(1.0).shrink().min_h(0.0)),
    )
}

fn journal(app: &App, k: &Kit) -> El {
    let (colors, mono, ui) = (k.c, k.ty.mono, k.ty.ui);
    let list = col()
        .key("entries")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows::<State>(
            app.journal.entries().len(),
            TABLE_ROW_HEIGHT,
            |_, index| index.to_string().into(),
            move |s, index| {
                let Some(entry) = s.app.journal.entries().get(index) else {
                    return el();
                };
                let color = match entry.level {
                    Level::Info => colors.text_base,
                    Level::Warning => colors.warning.fg,
                    Level::Error => colors.danger.fg,
                };
                row()
                    .w_full()
                    .min_h(TABLE_ROW_HEIGHT)
                    .center_y()
                    .gap(ITEM_SPACING.0)
                    .child(
                        text(entry.time.format("%H:%M:%S%.3f").to_string())
                            .font(mono)
                            .color(colors.text_muted),
                    )
                    .child(
                        text(entry.render(s.app.lang()))
                            .font(ui)
                            .color(color)
                            .grow(1.0)
                            .shrink()
                            .wrap_anywhere()
                            .selectable(true),
                    )
            },
        );
    col()
        .key("journal")
        .w_full()
        .scroll(ScrollSpec { stick_bottom: true })
        .child(list)
}

pub(super) fn modal(s: &State, _cx: &mut Cx<State>, k: &Kit) -> Option<El> {
    let app = &s.app;
    let dialog = if let Some(job) = &app.csv_import {
        import_dialog(app, job, k)
    } else if app.dialogs.columns.open {
        columns(s, k)
    } else if app.dialogs.palette.open {
        palette::dialog(s, k)
    } else if app.dialogs.about.open {
        about(app, k)
    } else {
        return None;
    };
    let mut layer = Vec::new();
    dialog
        .open(true)
        .fit()
        .body_padded(true)
        .body_scrollable(true)
        .close_label(tr(app.lang(), Tr::Close))
        .build(k, &mut layer);
    Some(
        el().key("panel-overlay")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .children(layer),
    )
}

fn dismiss_import(s: &mut State) {
    if let Some(job) = &mut s.app.csv_import
        && job.state == CsvImportState::Running
    {
        job.state = CsvImportState::Cancelled;
        job.remaining = Vec::new();
    } else {
        s.app.csv_import = None;
    }
}

fn import_dialog(app: &App, job: &CsvImportJob, k: &Kit) -> Dialog {
    let lang = app.lang();
    let (message, action) = match job.state {
        CsvImportState::Running => (
            fmt(lang, Tr::ImportProgress, &[&job.processed, &job.total]),
            Tr::Cancel,
        ),
        CsvImportState::Completed => (fmt(lang, Tr::ImportDone, &[&job.loaded]), Tr::Close),
        CsvImportState::Cancelled => (tr(lang, Tr::ImportStopped).to_owned(), Tr::Close),
    };
    let progress = job.processed as f32 / job.total.max(1) as f32;
    Dialog::new("import", tr(lang, Tr::LoadTreeDialog))
        .click_outside(false)
        .on_close(dismiss_import)
        .child(
            Progress::new(Some(progress))
                .label(message)
                .show_value()
                .build(k),
        )
        .footer(
            Button::new(tr(lang, action))
                .on_press(dismiss_import)
                .build(k),
        )
}

fn move_column(app: &mut App, column: ColumnId, direction: isize) {
    let order = app.settings.resolved_order();
    let Some(index) = order.iter().position(|&id| id == column) else {
        return;
    };
    let Some(next) = index
        .checked_add_signed(direction)
        .filter(|&i| i < order.len())
    else {
        return;
    };
    reorder_column(app, column, index, next);
}

/// Sortable reports the destination after removal. The settings model stores
/// insertions as gaps in the original order, including hidden columns.
fn reorder_column(app: &mut App, column: ColumnId, from: usize, to: usize) {
    let before = to.saturating_add(usize::from(to > from));
    if app.settings.move_column_to_insert(column, before) {
        app.persist_settings();
    }
}

fn columns(s: &State, k: &Kit) -> Dialog {
    let app = &s.app;
    let lang = app.lang();
    let order = app.settings.resolved_order();
    let mut list = SortableList::new("column-order")
        .label(tr(lang, Tr::ColumnsSetup))
        .gap(ITEM_SPACING.1)
        .state(&s.panels.columns, |s: &mut State| &mut s.panels.columns)
        .on_move(|s, movement| {
            let order = s.app.settings.resolved_order();
            if let Some(&column) = order.get(movement.from_index)
                && movement.item_id == format!("{column:?}")
                && movement.to_index < order.len()
            {
                reorder_column(&mut s.app, column, movement.from_index, movement.to_index);
            }
        });
    for (index, &column) in order.iter().enumerate() {
        let visible = app.settings.view.columns.is_visible(column);
        let mut line = row()
            .key(format!("column-{column:?}"))
            .w_full()
            .center_y()
            .gap(ITEM_SPACING.0)
            .on_key_preview(move |s: &mut State, event, _| {
                if !event.mods.ctrl && !event.mods.alt {
                    return false;
                }
                let direction = match event.key {
                    Key::Up => -1,
                    Key::Down => 1,
                    _ => return false,
                };
                move_column(&mut s.app, column, direction);
                true
            })
            .child(
                Checkbox::new(visible)
                    .label(tr(lang, column.title_tr()))
                    .on_toggle(move |s: &mut State| {
                        let columns = &mut s.app.settings.view.columns;
                        columns.set_visible(column, !columns.is_visible(column));
                        s.app.persist_settings();
                    })
                    .build(k)
                    .help(tr(lang, column.hint_tr()))
                    .grow(1.0),
            );
        for (glyph, direction, disabled) in
            [("↑", -1, index == 0), ("↓", 1, index + 1 == order.len())]
        {
            line = line.child(
                Button::new(glyph)
                    .disabled(disabled)
                    .on_press(move |s: &mut State| move_column(&mut s.app, column, direction))
                    .build(k)
                    .key(glyph)
                    .help(tr(lang, Tr::ColumnsReorderHint)),
            );
        }
        let grip = el()
            .size(TABLE_ROW_HEIGHT, TABLE_ROW_HEIGHT)
            .center()
            .key(format!("grip-{column:?}"))
            .help(tr(lang, Tr::ColumnsDragHandle))
            .child(
                rune::icon(&rune_theme_opencode::icons::DOT_GRID, k.ty.ui.size)
                    .color(k.c.text_muted),
            );
        list = list.item(SortableItem::with_handle(
            format!("{column:?}"),
            tr(lang, column.title_tr()),
            move |handle| {
                row()
                    .w_full()
                    .center_y()
                    .gap(ITEM_SPACING.0)
                    .child(handle.bind(grip))
                    .child(line.grow(1.0).shrink().min_w(0.0))
            },
        ));
    }
    let close = |s: &mut State| {
        s.app.dialogs.columns.open = false;
        s.panels.columns = SortableState::default();
    };
    Dialog::new("columns", tr(lang, Tr::ColumnsSetup))
        .on_close(close)
        .description(format!(
            "{} {}",
            tr(lang, Tr::ColumnsHint),
            tr(lang, Tr::ColumnsReorderHint)
        ))
        .child(list.build(k))
        .footer(
            row()
                .w_full()
                .justify_end()
                .gap(ITEM_SPACING.0)
                .child(
                    Button::new(tr(lang, Tr::Reset))
                        .on_press(|s: &mut State| {
                            s.panels.columns = SortableState::default();
                            s.app.settings.view.columns.reset();
                            s.app.settings.view.column_order = None;
                            s.app.persist_settings();
                        })
                        .build(k),
                )
                .child(
                    Button::new(tr(lang, Tr::Apply))
                        .variant(ButtonVariant::Submit)
                        .on_press(close)
                        .build(k),
                ),
        )
}

fn about(app: &App, k: &Kit) -> Dialog {
    let lang = app.lang();
    let heading = |label| {
        text(tr(lang, label))
            .font(k.ty.ui_medium)
            .color(k.c.text_base)
            .wrap()
    };
    let detail = |value: String| {
        text(value)
            .font(k.ty.ui)
            .color(k.c.text_muted)
            .w_full()
            .wrap_anywhere()
            .selectable(true)
    };
    let mut body = col()
        .w_full()
        .gap(ITEM_SPACING.1)
        .child(heading(Tr::ConnectedServers));
    if app.sessions.is_empty() {
        body = body.child(detail(tr(lang, Tr::NoConnectedServers).to_owned()));
    }
    for session in &app.sessions {
        let state = match session.state {
            SessionState::Connected => Tr::Connected,
            SessionState::Connecting => Tr::Connecting,
            SessionState::Disconnected => Tr::NoLink,
        };
        body = body.child(detail(format!(
            "{} ({}) · {}",
            session.display_name,
            session.protocol(),
            tr(lang, state)
        )));
        if !session.info.is_empty() {
            body = body.child(detail(session.info.clone()));
        }
    }
    let pki = crate::bff::ua::pki_dir_public();
    body = body
        .child(heading(Tr::PkiPathLabel))
        .child(detail(pki.display().to_string()))
        .child(heading(Tr::ClientCertSubjectLabel));
    if let Some(subject) = &app.dialogs.about.certificate_subject {
        body = body.child(detail(
            subject
                .as_deref()
                .unwrap_or_else(|| tr(lang, Tr::NoClientCert))
                .to_owned(),
        ));
    }
    let close = |s: &mut State| {
        s.app.dialogs.about.open = false;
        s.app.dialogs.about.certificate_subject = None;
    };
    Dialog::new("about", tr(lang, Tr::AboutTitle))
        .description(format!(
            "{} {}",
            tr(lang, Tr::TestOpcClient),
            env!("CARGO_PKG_VERSION")
        ))
        .on_close(close)
        .child(body)
        .footer(Button::new(tr(lang, Tr::Close)).on_press(close).build(k))
}

#[cfg(test)]
mod tests;
