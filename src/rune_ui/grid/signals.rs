use std::borrow::Cow;
use std::fmt::Write as _;
use std::rc::Rc;
use std::time::Instant;

use rune::{Align, Color, El, Icon, icon, text};
use rune_kit_core::{Cell, Kit, Table, TableColumn, TableRowNesting, TableStyle, glyphs};

use super::State;
use crate::app::{App, Row, RowQuality, TableLine};
use crate::bff::model::{ItemKey, QualityKind};
use crate::columns::ColumnId;
use crate::i18n::{Tr, tr};

// Both projections are Rc-cached by App. Rune requests cells for its viewport
// only, so no frame-wide Vec<Row>, sorting or value formatting is needed.
fn lines(s: &State) -> Rc<Vec<TableLine>> {
    s.app.table_lines(&s.app.visible_row_positions())
}

fn encode(key: ItemKey, path: &[u32]) -> String {
    let mut id = key.to_string();
    for index in path {
        let _ = write!(id, "/{index}");
    }
    id
}

fn decode(id: &str) -> Option<(ItemKey, Vec<u32>)> {
    let mut parts = id.split('/');
    let key = ItemKey::new(parts.next()?.parse().ok()?)?;
    let path = parts.map(str::parse).collect::<Result<Vec<_>, _>>().ok()?;
    Some((key, path))
}

fn row_id(s: &State, i: usize) -> Cow<'_, str> {
    match lines(s).get(i) {
        Some(TableLine::Row { position, .. }) => s
            .app
            .rows()
            .get(*position)
            .map(|r| Cow::Owned(r.key.to_string()))
            .unwrap_or_default(),
        Some(TableLine::Field { key, path, .. }) => Cow::Owned(encode(*key, path)),
        None => Cow::default(),
    }
}

fn nesting(s: &State, i: usize) -> TableRowNesting {
    match lines(s).get(i) {
        Some(TableLine::Row { position, .. }) => {
            let open = s
                .app
                .rows()
                .get(*position)
                .filter(|r| r.value.is_expandable())
                .map(|r| s.app.expanded_values().contains(&(r.key, Vec::new())));
            TableRowNesting::new(0, open)
        }
        Some(TableLine::Field {
            depth,
            expandable,
            expanded,
            ..
        }) => TableRowNesting::new(
            (*depth).try_into().unwrap_or(u32::MAX),
            expandable.then_some(*expanded),
        ),
        None => TableRowNesting::leaf(0),
    }
}

fn toggle(s: &mut State, id: &str, open: bool) {
    let Some((key, path)) = decode(id) else {
        return;
    };
    let Some(index) = s.app.visible_row_index(key) else {
        return;
    };
    let current = if path.is_empty() {
        let positions = s.app.visible_row_positions();
        positions
            .get(index)
            .and_then(|&i| s.app.rows().get(i))
            .filter(|r| r.value.is_expandable())
            .map(|_| s.app.expanded_values().contains(&(key, Vec::new())))
    } else {
        lines(s).iter().find_map(|line| match line {
            TableLine::Field {
                key: parent,
                path: field,
                expandable: true,
                expanded,
                ..
            } if *parent == key && *field == path => Some(*expanded),
            _ => None,
        })
    };
    if current == Some(!open) {
        s.app.toggle_value(key, path);
    }
}

fn open(s: &mut State, id: &str) {
    // Ctrl-click can leave Rune's cursor on a deselected row.
    if !s.grid.table.is_selected(id) {
        return;
    }
    // A structured field is inspectable but never an independent write target.
    let Some(key) = id.parse().ok().and_then(ItemKey::new) else {
        return;
    };
    if s.app.visible_row_index(key).is_some() {
        s.app.open_write_dialog(vec![key]);
    }
}

fn read_selection(s: &mut State) {
    s.grid.selection_len = s.grid.table.selected_len();
    let selected = s
        .grid
        .table
        .selected()
        .filter_map(|id| id.parse().ok().and_then(ItemKey::new));
    s.app.selected_rows.clear();
    s.app.selected_rows.extend(selected);
}

pub(super) fn sync_selection(s: &mut State) {
    // Rune's keyboard select-all and Escape don't necessarily move the
    // cursor, so on_select alone can't observe these transitions.
    if s.grid.table.selected_len() != s.grid.selection_len {
        read_selection(s);
    } else if s.app.selected_rows.is_empty()
        && s.grid.table.selected_len() > 0
        && s.grid.table.selected().any(|id| !id.contains('/'))
    {
        s.grid.table.reset_selection();
    } else if s.app.selected_rows.len() == 1
        && let Some(key) = s.app.selected_rows.iter().next()
        && !s.grid.table.is_selected(&key.to_string())
    {
        s.grid.table.select(key.to_string());
    }
    s.grid.selection_len = s.grid.table.selected_len();
}

fn select(s: &mut State, id: &str) {
    let Some((key, _)) = decode(id) else { return };
    let Some(i) = s.app.visible_row_index(key) else {
        return;
    };
    s.app.focus_row_only(i);
    read_selection(s);
}

fn status(row: &Row, kit: &Kit) -> (&'static Icon, Color) {
    let c = &kit.c;
    if row.pending || matches!(row.quality, RowQuality::Waiting(_)) {
        return (&glyphs::CLOCK, c.text_muted);
    }
    match row.quality.kind() {
        QualityKind::Good => (&glyphs::CIRCLE_CHECK, c.success.fg),
        QualityKind::Uncertain => (&glyphs::WARNING, c.warning.fg),
        QualityKind::Bad => (&glyphs::CIRCLE_X, c.danger.fg),
    }
}

fn signal(app: &App, row: &Row, id: ColumnId, kit: &Kit) -> Cell {
    if id == ColumnId::Status && (row.removing || row.da_unknown) {
        let label = tr(
            app.lang(),
            if row.removing {
                Tr::DaRemoving
            } else {
                Tr::DaUncertain
            },
        );
        return Cell::el(
            icon(
                if row.removing {
                    &glyphs::CLOCK
                } else {
                    &glyphs::WARNING
                },
                kit.ty.ui.size,
            )
            .color(kit.c.warning.fg)
            .help(label),
        )
        .label(label);
    }
    if row.paused || row.pause_pending || row.awaiting_da_sample() {
        let marker = tr(
            app.lang(),
            if row.pause_pending {
                Tr::DaChanging
            } else if row.paused {
                Tr::DaPaused
            } else {
                Tr::DaWaitingSample
            },
        );
        match id {
            ColumnId::Status => {
                return Cell::el(
                    icon(&glyphs::CLOCK, kit.ty.ui.size)
                        .color(kit.c.text_muted)
                        .help(marker),
                )
                .label(marker);
            }
            ColumnId::FullName => {
                return Cell::el(
                    text(format!("{} · {marker}", row.display_name))
                        .font(kit.ty.text_small)
                        .truncate()
                        .help(&row.item_id),
                )
                .label(&row.item_id);
            }
            ColumnId::Value => {
                // Keep the sample right-aligned. The label is independent of
                // quality, the colour preference and the optional name/status.
                let value = row.value_text();
                let label = format!("{marker} · {value}");
                return Cell::el(
                    rune::row()
                        .w_full()
                        .center_y()
                        .gap(4.)
                        .child(
                            text(marker)
                                .font(kit.ty.small_medium)
                                .color(kit.c.text_base),
                        )
                        .child(rune::el().grow(1.))
                        .child(
                            text(value)
                                .font(kit.ty.mono)
                                .color(kit.c.text_muted)
                                .shrink()
                                .truncate(),
                        )
                        .help(&label),
                )
                .label(label);
            }
            ColumnId::Quality => {
                let quality = row.quality.text();
                let label = format!("{marker} · {quality}");
                if !app.settings.view.columns.is_visible(ColumnId::Value) {
                    return Cell::text(&label).label(label).muted();
                }
                return Cell::text(quality).label(label).muted();
            }
            _ => {}
        }
    }
    let colors = app.settings.view.options.show_colors;
    match id {
        ColumnId::Status => {
            let (glyph, color) = status(row, kit);
            let ink = if colors { color } else { kit.c.icon_muted };
            Cell::el(
                icon(glyph, kit.ty.ui.size)
                    .color(ink)
                    .help(row.quality.text()),
            )
            .label(row.quality.text())
        }
        ColumnId::FullName => Cell::el(
            text(&row.display_name)
                .font(kit.ty.text_small)
                .color(kit.c.text_base)
                .truncate()
                .shrink()
                .selectable(true)
                .help(&row.item_id),
        )
        .label(&row.item_id),
        ColumnId::WriteType => Cell::text(row.write_type_text()),
        ColumnId::Type => Cell::text(row.data_type.as_deref().unwrap_or_default()),
        ColumnId::Value => {
            let cell = Cell::text(row.value_text()).mono();
            if colors && row.change_flash(Instant::now()) > 0.0 {
                cell.color(kit.c.text_accent)
            } else {
                cell
            }
        }
        ColumnId::Quality => {
            let cell = Cell::text(row.quality.text());
            if colors {
                cell.color(status(row, kit).1)
            } else {
                cell
            }
        }
        ColumnId::Time => Cell::el(
            text(row.timestamp_text())
                .font(kit.ty.mono)
                .color(kit.c.text_base)
                .truncate()
                .shrink()
                .selectable(true)
                .help(row.time_details(app.lang())),
        ),
        ColumnId::Server => match app.sessions.iter().find(|s| s.id == row.session) {
            Some(s) if s.endpoint().da_auth.is_some() => Cell::text(&s.display_name),
            _ => Cell::text(&row.server_label),
        },
        ColumnId::Description => Cell::text(&row.description),
    }
}

fn cell(s: &State, i: usize, column: ColumnId, tree_column: ColumnId, kit: &Kit) -> Cell {
    match lines(s).get(i) {
        Some(TableLine::Row { position, .. }) => s
            .app
            .rows()
            .get(*position)
            .map_or_else(|| Cell::text(""), |row| signal(&s.app, row, column, kit)),
        Some(TableLine::Field {
            name,
            value_text,
            type_text,
            numeric,
            ..
        }) => match column {
            id if id == tree_column => match id {
                ColumnId::Type => Cell::text(format!("{name} · {type_text}")).muted(),
                ColumnId::Value => Cell::text(format!("{name} · {value_text}")),
                _ => Cell::text(name).muted(),
            },
            ColumnId::Value if *numeric => Cell::text(value_text).mono(),
            ColumnId::Value => Cell::text(value_text),
            ColumnId::Type => Cell::text(type_text).muted(),
            _ => Cell::text(""),
        },
        None => Cell::text(""),
    }
}

fn reorder(s: &mut State, from: usize, to: usize) {
    s.grid.table.reset_column_order();
    let Some(&id) = s.app.settings.watch_columns().get(from) else {
        return;
    };
    let gap = if to > from { to.saturating_add(1) } else { to };
    if s.app.settings.move_visible_column_to_insert(id, gap) {
        s.app.persist_settings();
    }
}

pub(super) fn view(s: &State, kit: &Kit) -> El {
    let lang = s.app.lang();
    let columns = s.app.settings.watch_columns();
    // A structured value must remain expandable even if the name is hidden.
    // Prefer a text column over the narrow status indicator.
    let tree_column = if columns.contains(&ColumnId::FullName) {
        ColumnId::FullName
    } else {
        columns
            .iter()
            .copied()
            .find(|id| *id != ColumnId::Status)
            .unwrap_or(ColumnId::Status)
    };
    let mut table = Table::new(
        |s: &State| &s.grid.table,
        |s: &mut State| &mut s.grid.table,
        |s| lines(s).len(),
        row_id,
    )
    .version(s.app.table_keys_revision())
    .name(tr(lang, Tr::MenuSignals))
    .scroll_wide(true)
    .frozen_columns(usize::from(s.app.settings.view.columns.name_pinned))
    .on_header_secondary_press(|s, _, point, _| {
        if !s.modal() {
            s.grid.header = Some(super::header::Anchor::Pointer(point));
        }
    })
    .scroll_bar(true)
    .keyboard_resize(true)
    .selectable_cells(true)
    .row(|s, i, row| {
        // Only top-level rows can be command targets. Capture a scalar key
        // rather than formatting a second string for every mounted row.
        let lines = lines(s);
        let Some(TableLine::Row { position, .. }) = lines.get(i) else {
            return row;
        };
        let Some(item) = s.app.rows().get(*position) else {
            return row;
        };
        let (key, session, generation) = (item.key, item.session, s.grid.generation);
        row.on_secondary_press(move |s: &mut State, point, tx| {
            if s.modal()
                || s.grid.generation != generation
                || s.app.active_session != Some(session)
                || s.app.visible_row_index(key).is_none()
            {
                return;
            }
            let id = key.to_string();
            if !s.grid.table.is_selected(&id) {
                s.grid.table.select(&id);
            }
            select(s, &id);
            tx.focus("signals", false);
            super::context::watch(s, key, point);
        })
    })
    .on_select(|s, key, _| select(s, key))
    .on_open(|s, key, tx| {
        if !tx.key_repeat() && tx.mods().is_empty() && !s.modal() {
            open(s, key);
        }
    })
    .on_reorder(|s, from, to, _| reorder(s, from, to));
    let mut ids = Vec::with_capacity(columns.len());
    for id in columns {
        let key = format!("{id:?}");
        let mut column = TableColumn::new(&key, tr(lang, id.title_tr()))
            .label(tr(lang, id.hint_tr()))
            .width(id.width());
        if id == ColumnId::Status {
            let style = TableStyle::from_kit(kit);
            column = column
                .min(style.cell_pad * 2.0 + kit.ty.ui.size)
                .align(Align::Center);
        } else if id == ColumnId::FullName {
            column = column.min(id.width()).flex(1.0);
        } else if id == ColumnId::Value {
            column = column.align(Align::End);
        }
        if id == tree_column {
            column = column.row_header(true);
            table = table
                .tree_column(&key)
                .row_nesting(nesting)
                .on_toggle(|s, key, open, _| toggle(s, key, open));
        }
        table = table.column(column);
        ids.push((key, id));
    }
    let palette = kit.clone();
    table
        .cell(move |s, i, column| {
            ids.iter().find(|(key, _)| key == column).map_or_else(
                || Cell::text(""),
                |(_, id)| cell(s, i, *id, tree_column, &palette),
            )
        })
        .build(s, kit)
        .on_key_preview(super::header::key)
        .on_focus_change(|s: &mut State, focused, _| {
            if focused {
                s.app.tree_focused = false;
            }
        })
        .grow(1.0)
        .min_h(0.0)
        .min_w(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signal_and_field_ids_never_alias() {
        let key = ItemKey::FIRST;
        for path in [vec![], vec![0], vec![1, 0, u32::MAX]] {
            let id = encode(key, &path);
            assert_eq!(
                id.parse().ok().and_then(ItemKey::new),
                path.is_empty().then_some(key)
            );
            assert_eq!(decode(&id), Some((key, path)));
        }
        for bad in ["", "0", "1/", "1//0", "1/x", "1/4294967296"] {
            assert!(decode(bad).is_none());
        }
    }

    #[cfg(feature = "test-support")]
    #[test]
    fn fields_and_rows_from_other_sessions_cannot_open_a_write() {
        use crate::bff::model::{EndpointSpec, SessionId, Value};
        let session = SessionId::FIRST;
        let mut app = App::new_test();
        app.seed_session(session, EndpointSpec::ua("opc.tcp://fixture.invalid"));
        let key = app.seed_writable_row(
            session,
            "ns=2;s=A/B",
            "A/B",
            Value::Array(vec![Value::Array(vec![Value::I64(7)])]),
        );
        let mut s = State::new(app);
        assert!(Rc::ptr_eq(&lines(&s), &lines(&s)));
        let parent = key.to_string();
        toggle(&mut s, &parent, true);
        let child = encode(key, &[0]);
        assert_eq!(row_id(&s, 1), child);
        toggle(&mut s, &child, true);
        assert_eq!(row_id(&s, 2), encode(key, &[0, 0]));
        s.grid.table.select(&child);
        select(&mut s, &child);
        assert!(s.app.selected_rows.is_empty());
        open(&mut s, &child);
        assert!(!s.app.dialogs.write.open);
        s.grid.table.select(&parent);
        select(&mut s, &parent);
        assert!(s.app.selected_rows.contains(&key));
        s.grid.table.clear_selection();
        assert_eq!(s.grid.table.cursor(), Some(parent.as_str()));
        open(&mut s, &parent);
        assert!(!s.app.dialogs.write.open);

        let Some(next) = session.successor() else {
            return;
        };
        s.app.seed_session(next, EndpointSpec::da("", "Other.Test"));
        s.sync();
        assert_eq!(s.grid.table.selected_len(), 0);
        assert!(s.app.selected_rows.is_empty());
        // A stale selection from another session is not a visible write target.
        s.grid.table.select(&parent);
        open(&mut s, &parent);
        assert!(!s.app.dialogs.write.open);
        s.app.active_session = Some(session);
        s.sync();
        open(&mut s, &parent);
        assert!(!s.app.dialogs.write.open);
        s.grid.table.select(&parent);
        select(&mut s, &parent);
        open(&mut s, &parent);
        assert_eq!(s.app.dialogs.write.keys, vec![key]);
        let _ = s.app.shutdown();
    }

    #[cfg(feature = "test-support")]
    #[test]
    fn rune_mounts_only_a_viewport_of_the_live_signal_table() {
        use crate::bff::model::{EndpointSpec, SessionId, Value};
        use rune::{Cx, Env, Key, KeyEvent, Runtime};

        fn render(s: &State, cx: &mut Cx<State>) -> El {
            rune::col()
                .w_full()
                .h_full()
                .child(super::super::table(s, cx, &Kit::neutral(false)))
        }

        let session = SessionId::FIRST;
        let mut app = App::new_test();
        app.seed_session(session, EndpointSpec::da("", "Signals.Test"));
        for i in 0..1_000 {
            let item = format!("Plant/Variable/{i}");
            app.seed_row(session, &item, &item, Value::I64(i));
        }
        let count = app.visible_row_count();
        let style = TableStyle::from_kit(&Kit::neutral(false));
        let viewport = (
            ColumnId::ALL.into_iter().map(ColumnId::width).sum(),
            style.header_height + 8.0 * style.row_height,
        );
        let mut rt = Runtime::new(State::new(app), render, viewport, Env::new(false, 1.0));
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        let mounted = rt
            .elements()
            .into_iter()
            .filter(|e| {
                e.role == "row" && e.key.as_deref().is_some_and(|id| id.parse::<u32>().is_ok())
            })
            .count();
        assert!(
            mounted > 0 && mounted < count,
            "mounted {mounted} out of {count}"
        );
        let first = row_id(&rt.state, 0).into_owned();
        rt.click(&first);
        assert_eq!(rt.state.grid.table.cursor(), Some(first.as_str()));
        rt.key(KeyEvent::from(Key::Down));
        rt.frame(0.0);
        assert_eq!(rt.state.app.table_focus, Some(1));
        assert_eq!(rt.state.app.selected_rows.len(), 1);
        rt.key(KeyEvent::from(Key::Enter));
        rt.frame(0.0);
        assert_eq!(
            rt.state.app.dialogs.write.keys,
            rt.state.app.row_key(1).into_iter().collect::<Vec<_>>()
        );
        let _ = rt.state.app.shutdown();
    }
}
