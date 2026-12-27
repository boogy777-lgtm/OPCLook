//! Quality is a Watch projection. Journal predicates match structured client
//! and request identities, independently of the current UI language.
use super::State;
use crate::app::WatchFilter;
use crate::i18n::{Tr, tr};
use crate::journal::LogSource;
use rune::{El, TextEdit, row, tok::space};
use rune_kit_core::{Button, ButtonVariant, ControlSize, Kit, Select, SelectOption, TextInput};

#[derive(Default)]
pub(super) struct Filters {
    quality_open: bool,
    source: LogSource,
    client: TextEdit,
    request: TextEdit,
}

impl Filters {
    pub(super) fn editing(&self) -> bool {
        self.quality_open || self.client.focused || self.request.focused
    }
}

const QUALITY: [(&str, WatchFilter, Tr); 7] = [
    ("all", WatchFilter::All, Tr::FilterAll),
    ("issues", WatchFilter::Issues, Tr::FilterIssues),
    ("waiting", WatchFilter::Waiting, Tr::FilterWaiting),
    ("bad", WatchFilter::Bad, Tr::FilterBad),
    ("uncertain", WatchFilter::Uncertain, Tr::FilterUncertain),
    ("error", WatchFilter::LocalError, Tr::FilterLocalError),
    ("none", WatchFilter::NoData, Tr::NoData),
];

pub(super) fn quality(s: &State, overlay: bool) -> Select {
    let lang = s.app.lang();
    let current = QUALITY
        .iter()
        .find(|(_, value, _)| *value == s.app.watch_filter());
    let choices = QUALITY
        .into_iter()
        .filter(move |_| overlay)
        .map(|(id, _, label)| SelectOption::new(id, tr(lang, label)));
    Select::options("watch-quality", choices)
        .label(tr(lang, Tr::ColQuality))
        .help(tr(lang, Tr::ColQuality))
        .current(current.map(|(id, _, _)| *id))
        .current_label(current.map(|(_, _, label)| tr(lang, *label)))
        .control_size(ControlSize::Small)
        .key_repeat(false)
        .press_on_return(true)
        .open(s.filters.quality_open)
        .on_toggle(|s: &mut State| s.filters.quality_open = !s.filters.quality_open)
        .on_close(|s: &mut State| s.filters.quality_open = false)
        .on_choose(|s: &mut State, id, _| {
            s.filters.quality_open = false;
            if let Some((_, filter, _)) = QUALITY.iter().find(|(key, _, _)| *key == id) {
                s.app.set_watch_filter(*filter);
                s.sync();
            }
        })
}

pub(super) fn overlay(s: &State, k: &Kit, root: El) -> El {
    if !s.filters.quality_open || s.modal() {
        return root;
    }
    let mut layer = Vec::new();
    quality(s, true).build_overlay(k, &mut layer);
    root.children(layer)
}

fn apply(s: &mut State) {
    let filter = &s.filters;
    s.app
        .journal
        .filter(filter.source, &filter.client.text, &filter.request.text);
}

pub(super) fn journal(s: &State, k: &Kit) -> El {
    let lang = s.app.lang();
    let mut bar = row().w_full().center_y().gap(space::S1).flex_wrap();
    for (source, label) in [
        (LogSource::All, Tr::FilterAll),
        (LogSource::Control, Tr::FilterControl),
        (LogSource::Cli, Tr::FilterCli),
        (LogSource::Mcp, Tr::FilterMcp),
    ] {
        let active = source == s.filters.source;
        bar = bar.child(
            Button::new(tr(lang, label))
                .control_size(ControlSize::Small)
                .variant(if active {
                    ButtonVariant::Outline
                } else {
                    ButtonVariant::Ghost
                })
                .pressed(active)
                .on_press(move |s: &mut State| {
                    s.filters.source = source;
                    apply(s);
                })
                .build(k)
                .key(format!("journal-{source:?}")),
        );
    }
    let client = tr(lang, Tr::FilterClient);
    let request = tr(lang, Tr::FilterRequest);
    bar.child(
        TextInput::new(&s.filters.client)
            .width(Some(205.))
            .max_len(128)
            .label(client)
            .placeholder(client)
            .on_edit(|s: &mut State| &mut s.filters.client)
            .on_change(|s: &mut State, _| apply(s))
            .build(k)
            .key("journal-client"),
    )
    .child(
        TextInput::new(&s.filters.request)
            .width(Some(134.))
            .max_len(20)
            .label(request)
            .placeholder(request)
            .on_edit(|s: &mut State| &mut s.filters.request)
            .on_change(|s: &mut State, _| apply(s))
            .build(k)
            .key("journal-request"),
    )
    .child(
        Button::new(tr(lang, Tr::Reset))
            .control_size(ControlSize::Small)
            .variant(ButtonVariant::Ghost)
            .on_press(|s: &mut State| {
                s.filters = Filters::default();
                apply(s);
            })
            .build(k)
            .key("journal-reset"),
    )
}

#[cfg(all(test, feature = "test-support"))]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::bff::model::{EndpointSpec, SessionId, Value};
    use crate::rune_ui::{WINDOW, view};
    use rune::{Env, Runtime};

    #[test]
    fn quality_picker_filters_watch_without_dispatch_and_journal_filter_can_reset() {
        let mut app = App::new_test();
        app.settings.view.options.show_log = true;
        app.settings.view.options.show_script = false;
        app.seed_session(SessionId::FIRST, EndpointSpec::da("", "Filters.Test"));
        app.seed_row(SessionId::FIRST, "A", "A", Value::I64(4));
        app.journal.info("MCP");
        app.record_dispatches_for_test();
        let mut rt = Runtime::new(State::new(app), view, WINDOW, Env::new(false, 1.));
        let settle = |rt: &mut Runtime<State>| {
            for _ in 0..15 {
                rt.frame(1. / 60.);
            }
        };
        settle(&mut rt);
        rt.click("watch-quality-trigger");
        settle(&mut rt);
        let issues = tr(rt.state.app.lang(), Tr::FilterIssues);
        rt.click_by_role("option", issues);
        settle(&mut rt);
        assert_eq!(rt.state.app.watch_filter(), WatchFilter::Issues);
        assert_eq!(rt.state.app.visible_row_count(), 0);
        assert_eq!(rt.state.app.rows().len(), 1);
        rt.click("journal-Mcp");
        assert_eq!(rt.state.app.journal.visible_len(), 0);
        rt.click("journal-reset");
        assert!(rt.state.app.journal.visible_len() > 0);
        assert!(rt.state.app.dispatched_for_test().is_empty());
    }
}
