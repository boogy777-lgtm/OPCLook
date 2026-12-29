//! Rune desktop entry point. The OPC engine is owned by App, never by a widget.
#![forbid(unsafe_code)]

mod actions;
mod dialogs;
mod filters;
mod grid;
mod inspector;
mod panels;

#[cfg(test)]
mod tests;

use crate::app::{App, SessionState, SessionView};
use crate::constants::*;
use crate::i18n::{Tr, fmt, tr};
use crate::settings::Theme;
pub use panels::csv::{export_tree_csv_to_path, import_tree_csv_from_path};
use rune::{AppSpec, Cx, El, Tx, col, el, row, text, tok::space};
use rune_kit_core::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, SplitPane,
};
use rune_theme_opencode::icons as ic;
use std::time::Duration;

use actions::Action;

const TITLE: &str = "OPCLook";
const WINDOW: (f32, f32) = (1280., 800.);
const MIN_WINDOW: (f32, f32) = (900., 600.);
// Timer for checking the non-blocking Engine mailbox, independent of server scan rates.
const MAILBOX_INTERVAL: Duration = Duration::from_millis(50);

struct State {
    app: App,
    grid: grid::GridState,
    context: Option<grid::context::Context>,
    inspector: Option<inspector::Inspector>,
    dialogs: dialogs::DialogState,
    panels: panels::PanelState,
    filters: filters::Filters,
    sidebar: Option<f32>,
    workspace: Option<f32>,
}

impl State {
    fn new(app: App) -> Self {
        let mut s = Self {
            app,
            grid: Default::default(),
            context: None,
            inspector: None,
            dialogs: Default::default(),
            panels: panels::PanelState::new(),
            filters: Default::default(),
            sidebar: None,
            workspace: None,
        };
        s.sync();
        s
    }
    fn sync(&mut self) -> bool {
        let dirty = panels::sync(self) | grid::sync(self);
        dialogs::sync(self);
        dirty | grid::context::sync(self) | inspector::sync(self)
    }
    fn active(&self) -> Option<&SessionView> {
        self.app
            .sessions
            .iter()
            .find(|v| Some(v.id) == self.app.active_session)
    }
    fn modal(&self) -> bool {
        self.app.dialogs.any_open() || self.app.csv_import.is_some()
    }
}

// Every step of a write needs its own plain Return, including when
// confirmation is disabled. Preview runs after Rune handles IME composition.
fn ignore_modified_enter(_: &mut State, event: &rune::KeyEvent, tx: &mut Tx) -> bool {
    event.key == rune::Key::Enter && (tx.key_repeat() || !event.mods.is_empty())
}

fn poll(s: &mut State, _: f64, tx: &mut Tx) -> bool {
    let dirty = s.app.poll() | s.sync();
    tx.wake_after(MAILBOX_INTERVAL);
    dirty
}

fn shutdown(s: &mut State, _: &mut Tx) {
    let messages = s.app.shutdown();
    if !messages.is_empty() {
        rfd::MessageDialog::new()
            .set_title(TITLE)
            .set_level(rfd::MessageLevel::Warning)
            .set_description(messages.join("\n"))
            .show();
    }
}

pub fn run() {
    rune::App::new(AppSpec {
        min_size: Some(MIN_WINDOW),
        poll: Some(poll),
        on_key: Some(actions::on_key),
        ..AppSpec::new(
            TITLE,
            WINDOW,
            || {
                let mut app = App::new();
                app.start_control();
                State::new(app)
            },
            view,
        )
    })
    .maximized(true)
    .on_close(shutdown)
    .run();
}

fn line(k: &Kit) -> El {
    el().w_full().h(1.0).fill(k.c.border_weak).a11y_hidden()
}

fn bar(k: &Kit) -> El {
    row()
        .w_full()
        .center_y()
        .gap(space::S1)
        .px(space::S2)
        .py(space::S1)
        .fill(k.c.bg_base)
}

fn toolbar(s: &State, k: &Kit) -> El {
    use Action::*;
    let mut bar = bar(k)
        .child(
            text(TITLE)
                .font(k.ty.small_medium)
                .color(k.c.text_base)
                .px(space::S2),
        )
        .child(Connect.button(s, k, true));
    for action in [
        Reconnect,
        Disconnect,
        Acquisition,
        Stop,
        Resume,
        RemoveServer,
    ] {
        if action.visible(s) {
            bar = bar.child(action.button(s, k, false));
        }
    }
    bar = bar.child(el().grow(1.0));
    if let Some(notice) = panels::about::notice(s, k) {
        bar = bar.child(notice);
    }
    for action in [Import, Export, Palette, Journal, Script, Settings, About] {
        bar = bar.child(action.button(s, k, false));
    }
    bar
}

fn tabs(s: &State, k: &Kit) -> El {
    let mut tabs = row()
        .key("sessions")
        .center_y()
        .gap(space::S1)
        .scroll_x()
        .grow(1.0)
        .min_w(0.);
    for session in &s.app.sessions {
        let id = session.id;
        let active = Some(id) == s.app.active_session;
        let label = &session.display_name;
        let title: String = label.chars().take(TRUNCATE_TAB_LABEL).collect();
        let kind = if active {
            ButtonVariant::Contrast
        } else if session.visible {
            ButtonVariant::Neutral
        } else {
            ButtonVariant::GhostMuted
        };
        let tab = Button::new(title)
            .control_size(ControlSize::Small)
            .variant(kind)
            .help(label.clone())
            .on_press(move |s: &mut State| {
                s.app.activate_container(id);
                s.sync();
            })
            .build(k)
            .key(format!("session-{}", id.get()))
            .on_secondary_press(move |s: &mut State, point, _| grid::context::server(s, id, point));
        tabs = tabs.child(tab);
        if active {
            let close = tr(s.app.lang(), Tr::CloseTabTooltip);
            tabs = tabs.child(
                IconButton::new(&ic::CLOSE)
                    .variant(IconButtonVariant::Ghost)
                    .label(close)
                    .help(close)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut State| {
                        s.app.close_tab(id);
                        s.sync();
                    })
                    .build(k)
                    .key("close-tab"),
            );
        }
    }
    bar(k)
        .fill(k.c.page)
        .child(tabs)
        .child(Action::New.button(s, k, false))
}

fn section(s: &State, k: &Kit, title: Tr, controls: &[Action], body: El) -> El {
    let mut header = bar(k)
        .child(
            text(tr(s.app.lang(), title))
                .font(k.ty.small_medium)
                .color(k.c.text_base)
                .shrink(),
        )
        .child(el().grow(1.0));
    if title == Tr::MenuSignals {
        header = header.child(filters::quality(s, false).build_trigger(k));
    }
    for action in controls {
        if action.visible(s) {
            header = header.child(action.button(s, k, false));
        }
    }
    col()
        .grow(1.0)
        .min_h(0.)
        .min_w(0.)
        .fill(k.c.bg_base)
        .clip_rounded(0.)
        .child(header)
        .child(line(k))
        .child(body)
}

fn workspace(s: &State, cx: &mut Cx<State>, k: &Kit) -> El {
    use Action::*;
    let [width, height] = cx.layout_size("workspace").unwrap_or([WINDOW.0, WINDOW.1]);
    let tree = section(
        s,
        k,
        Tr::MenuServers,
        &[Refresh, Add, AddChildren, Cancel],
        grid::tree(s, cx, k),
    );
    let table = section(
        s,
        k,
        Tr::MenuSignals,
        &[ByName, Read, Write, Remove, Columns],
        grid::table(s, cx, k),
    );
    let mut table = row().grow(1.).min_h(0.).min_w(0.).child(table);
    if let Some(details) = inspector::view(s, k) {
        table = table.child(details);
    }
    let browser = SplitPane::horizontal(
        s.sidebar
            .unwrap_or(LEFT_PANEL_DEFAULT_WIDTH / width.max(1.)),
        tree,
        table,
    )
    .key("browser")
    .min_sizes(LEFT_PANEL_DEFAULT_WIDTH * 0.75, LEFT_PANEL_DEFAULT_WIDTH)
    .label(tr(s.app.lang(), Tr::MenuServers))
    .on_change(|s: &mut State, r| s.sidebar = Some(r))
    .on_double_press(|s: &mut State| s.sidebar = None)
    .build(k);
    let main = if let Some(bottom) = panels::view(s, cx, k) {
        SplitPane::vertical(
            s.workspace
                .unwrap_or(1. - BOTTOM_PANEL_DEFAULT_HEIGHT / height.max(1.)),
            browser,
            bottom,
        )
        .key("panels")
        .min_sizes(BOTTOM_PANEL_MIN_HEIGHT, BOTTOM_PANEL_MIN_HEIGHT)
        .label(tr(s.app.lang(), Tr::MenuJournal))
        .on_change(|s: &mut State, r| s.workspace = Some(r))
        .on_double_press(|s: &mut State| s.workspace = None)
        .build(k)
    } else {
        browser
    };
    col()
        .key("workspace")
        .w_full()
        .grow(1.0)
        .min_h(0.)
        .child(main)
}

fn status(s: &State, k: &Kit) -> El {
    let app = &s.app;
    let lang = app.lang();
    let (state, c) = match s.active().map(|v| v.state) {
        Some(SessionState::Connected) if s.active().is_some_and(|v| app.recovering(v.id)) => {
            (Tr::Reconnecting, k.c.warning.fg)
        }
        Some(SessionState::Connected) => (Tr::Connected, k.c.success.fg),
        Some(SessionState::Connecting) => (Tr::Connecting, k.c.warning.fg),
        Some(SessionState::Disconnected) => (Tr::NoLink, k.c.danger.fg),
        None => (Tr::NoActiveServer, k.c.text_muted),
    };
    let msg = if app.write_batch.pending > 0 {
        fmt(
            lang,
            Tr::Writing,
            &[&app.write_batch.pending, &app.write_batch.total],
        )
    } else {
        app.reconnect_hint().unwrap_or_else(|| app.status.clone())
    };
    let count = fmt(
        lang,
        Tr::SignalsCount,
        &[&app.visible_row_count(), &app.selected_rows.len()],
    );
    let label = |msg: String| text(msg).font(k.ty.small_medium).color(k.c.text_muted);
    row()
        .key("status")
        .w_full()
        .h(STATUS_BAR_HEIGHT)
        .center_y()
        .px(space::S3)
        .gap(space::S3)
        .child(label(tr(lang, state).to_owned()).color(c))
        .child(
            el().grow(1.0)
                .min_w(0.)
                .clip_rounded(0.)
                .child(label(msg.clone()).help(msg)),
        )
        .child(label(count))
}

fn desktop_kit(dark: bool) -> Kit {
    fn build(dark: bool) -> Kit {
        use rune_kit_core::{TableStyle, legible_on_all, over};
        let mut kit = Kit::neutral(dark);
        let selection = TableStyle::from_kit(&kit).selected;
        let c = &mut kit.c;
        let fills = [c.bg_base, over(selection, c.bg_base), c.page];
        for ink in [
            &mut c.success.fg,
            &mut c.warning.fg,
            &mut c.danger.fg,
            &mut c.text_muted,
        ] {
            *ink = legible_on_all(*ink, &fills, 4.5);
        }
        c.text_faint = legible_on_all(c.text_faint, &[c.bg_base, c.page], 4.5);
        kit
    }
    // Resolve palette contrast once per theme, outside the per-cell path.
    thread_local! {
        static LIGHT: Kit = build(false);
        static DARK: Kit = build(true);
    }
    (if dark { &DARK } else { &LIGHT }).with(Clone::clone)
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    let dark = match s.app.settings.view.options.theme {
        Theme::System => cx.system_dark(),
        Theme::Dark => true,
        Theme::Light => false,
    };
    let kit = desktop_kit(dark);
    let k = &kit;
    let mut root = col()
        .key("opclook")
        .w_full()
        .h_full()
        .fill(k.c.page)
        .child(toolbar(s, k))
        .child(line(k));
    if !s.app.sessions.is_empty() {
        root = root.child(tabs(s, k)).child(line(k));
    }
    root = root
        .child(workspace(s, cx, k))
        .child(line(k))
        .child(status(s, k));
    root = grid::header::overlay(s, cx, k, root);
    if let Some(overlay) = dialogs::view(s, cx, k).or_else(|| panels::modal(s, cx, k)) {
        root = root.child(overlay);
    }
    grid::context::overlay(s, k, filters::overlay(s, k, root))
}
