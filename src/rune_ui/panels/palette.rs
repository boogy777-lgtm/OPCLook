use super::State;
use crate::app::App;
use crate::constants::ITEM_SPACING;
use crate::i18n::{Tr, fmt, tr};
use opclook_contract::actions::{ActionId, ActionSpec, CATALOG};
use rune::{Key, KeyEvent, Tx, col, row, text};
use rune_kit_core::{Button, ButtonVariant, Dialog, Kit, TextInput};

fn label(id: ActionId) -> Tr {
    match id {
        ActionId::OpenConnectDialog => Tr::ConnectEllipsis,
        ActionId::Browse => Tr::PaletteBrowse,
        ActionId::Write => Tr::PaletteWrite,
    }
}

fn filtered(app: &App) -> Vec<&'static ActionSpec> {
    let query = app.dialogs.palette.query.trim().to_lowercase();
    CATALOG
        .iter()
        .filter(|spec| {
            query.is_empty()
                || tr(app.lang(), label(spec.id))
                    .to_lowercase()
                    .contains(&query)
                || spec.semantic_id.to_lowercase().contains(&query)
                || spec.code.to_string().contains(&query)
        })
        .collect()
}

/// A changed query can remove the selected item. Derive a valid selection for
/// both drawing and dispatch, even if an input and Enter share one event turn.
fn selected(app: &App, matches: &[&ActionSpec]) -> Option<ActionId> {
    app.dialogs
        .palette
        .selected
        .filter(|&id| matches.iter().any(|spec| spec.id == id))
        .or_else(|| matches.first().map(|spec| spec.id))
}

fn execute(s: &mut State) {
    if !s.app.dialogs.palette.open {
        return;
    }
    let Some(id) = selected(&s.app, &filtered(&s.app)) else {
        return;
    };
    if let Err(reason) = s.app.execute_palette_action(id) {
        s.app.status = tr(s.app.lang(), reason).to_owned();
    }
}

fn key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if s.panels.query.preedit().is_some() || s.panels.node.preedit().is_some() {
        return false;
    }
    if event.key == Key::Enter {
        if event.mods.is_empty() && !tx.key_repeat() {
            execute(s);
        }
        return true;
    }
    if !s.panels.query.focused || !event.mods.is_empty() {
        return false;
    }
    let delta = match event.key {
        Key::Up => -1,
        Key::Down => 1,
        _ => return false,
    };
    let matches = filtered(&s.app);
    let current = selected(&s.app, &matches);
    if let Some(index) = matches.iter().position(|spec| Some(spec.id) == current) {
        let next = index.saturating_add_signed(delta);
        if let Some(spec) = matches.get(next) {
            s.app.dialogs.palette.selected = Some(spec.id);
        }
    }
    true
}

pub(super) fn dialog(s: &State, k: &Kit) -> Dialog {
    let app = &s.app;
    let lang = app.lang();
    let matches = filtered(app);
    let current = selected(app, &matches);
    let search = tr(lang, Tr::PaletteSearch);
    let mut body = col().w_full().gap(ITEM_SPACING.1).child(
        TextInput::new(&s.panels.query)
            .label(search)
            .placeholder(search)
            .width(None)
            .on_edit(|s: &mut State| &mut s.panels.query)
            .on_key_preview(key)
            .on_change(|s: &mut State, _| {
                s.app.dialogs.palette.query.clone_from(&s.panels.query.text);
                s.app.dialogs.palette.selected = selected(&s.app, &filtered(&s.app));
            })
            .build(k)
            .key("search"),
    );
    let caption = |message: String| {
        text(message)
            .w_full()
            .wrap_anywhere()
            .font(k.ty.ui)
            .color(k.c.text_muted)
    };
    if matches.is_empty() {
        body = body.child(caption(tr(lang, Tr::PaletteNoResults).to_owned()));
    }
    for spec in matches {
        let id = spec.id;
        let active = Some(id) == current;
        let title = tr(lang, label(id));
        let button = Button::new(format!("{title} · {} · {}", spec.semantic_id, spec.code))
            .variant(if active {
                ButtonVariant::Outline
            } else {
                ButtonVariant::Ghost
            })
            .pressed(active)
            .on_press(move |s: &mut State| s.app.dialogs.palette.selected = Some(id))
            .build(k)
            .key(spec.semantic_id)
            .w_full();
        body = body.child(button);
    }
    if matches!(current, Some(ActionId::Browse | ActionId::Write))
        && let Some(view) = app
            .dialogs
            .palette
            .context_session
            .and_then(|id| app.sessions.iter().find(|view| view.id == id))
    {
        body = body.child(caption(fmt(lang, Tr::PaletteTarget, &[&view.display_name])));
    }
    if current == Some(ActionId::Browse) {
        let label = tr(lang, Tr::PaletteBrowseNode);
        body = body.child(caption(label.to_owned())).child(
            TextInput::new(&s.panels.node)
                .label(label)
                .placeholder(tr(lang, Tr::HintItemId))
                .width(None)
                .on_edit(|s: &mut State| &mut s.panels.node)
                .on_key_preview(key)
                .on_change(|s: &mut State, _| {
                    s.app
                        .dialogs
                        .palette
                        .browse_node
                        .clone_from(&s.panels.node.text)
                })
                .build(k)
                .key("browse-node"),
        );
    }
    let reason = current.and_then(|id| app.palette_unavailable(id));
    if let Some(reason) = reason {
        body = body.child(caption(tr(lang, reason).to_owned()).color(k.c.warning.fg));
    }
    let cancel = |s: &mut State| s.app.dialogs.palette.open = false;
    Dialog::new("commands", tr(lang, Tr::PaletteTitle))
        .close_button(false)
        .on_close(cancel)
        .child(body)
        .footer(
            row()
                .w_full()
                .justify_end()
                .gap(ITEM_SPACING.0)
                .child(Button::new(tr(lang, Tr::Cancel)).on_press(cancel).build(k))
                .child(
                    Button::new(tr(lang, Tr::PaletteExecute))
                        .variant(ButtonVariant::Submit)
                        .disabled(current.is_none() || reason.is_some())
                        .on_press(execute)
                        .build(k),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_matches_stable_code_and_clears_an_invisible_selection() {
        let mut app = App::new_test();
        app.open_command_palette();
        app.dialogs.palette.selected = Some(ActionId::Write);
        let browse = opclook_contract::actions::BROWSE;
        for query in [
            browse.semantic_id.to_uppercase(),
            browse.code.to_string(),
            tr(app.lang(), label(browse.id)).to_owned(),
        ] {
            app.dialogs.palette.query = query;
            assert_eq!(selected(&app, &filtered(&app)), Some(browse.id));
        }
        app.dialogs.palette.query = "unknown.command".into();
        assert_eq!(selected(&app, &filtered(&app)), None);
    }
}
