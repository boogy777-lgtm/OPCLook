//! Rune owns only editing mechanics (selection, IME, undo and popup state).
//! The commands, validation and request correlation stay in the application.
mod connect;
mod operations;
mod settings;

use rune::{Cx, El, TextEdit, Tx, col, row, text};
use rune_kit_core::{
    Button, ButtonVariant, Checkbox, Dialog, Kit, NumberField, NumberFieldState, Select,
    SelectAppearance, SelectOption, TextInput,
};
use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::rc::Rc;

use super::State;
use crate::app::{App, ConnectDialog, UaIdentity};
use crate::constants::{
    DEFAULT_UA_PORT, ITEM_SPACING, OPERATION_TIMEOUT_DEFAULT_SECS, TEST_INTERVAL_DEFAULT_SECS,
    WINDOW_MARGIN,
};
use crate::i18n::{Lang, Tr, fmt, tr};

struct EditBuffer {
    editor: TextEdit,
    value: fn(&App) -> &str,
}

#[derive(Default)]
pub(super) struct DialogState {
    pub(super) connect_lds: bool,
    pub(super) connect_options: bool,
    edits: HashMap<&'static str, EditBuffer>,
    numbers: HashMap<&'static str, NumberFieldState>,
    language: Option<Lang>,
    popup: Option<&'static str>,
}

const PASSWORD: &str = "ua-password";
const DA_PASSWORD: &str = "da-password";

pub(super) fn sync(s: &mut State) {
    let d = &mut s.app.dialogs;
    if !d.connect.open {
        s.dialogs.connect_lds = false;
        s.dialogs.connect_options = false;
    }
    if !d.options.open {
        s.dialogs.language = None;
    }
    if !d.connect.open || d.connect.ua_identity != UaIdentity::UserName {
        d.connect.ua_password.clear();
    }
    if !d.connect.open
        && !d.add_signal.open
        && !d.write.open
        && !d.options.open
        && !d.acquisition.open
    {
        s.dialogs = DialogState::default();
    } else {
        // Discovery and history can replace a field. Invalidate its undo
        // buffer only between commands. Rune may access the edit lens several
        // times between applying text and running the change callback.
        s.dialogs
            .edits
            .retain(|_, b| b.editor.text == (b.value)(&s.app));
    }
}

pub(super) fn view(s: &State, _: &mut Cx<State>, k: &Kit) -> Option<El> {
    let mut form = Form {
        s,
        k,
        lang: s.app.lang(),
        popups: Vec::new(),
    };
    let d = &s.app.dialogs;
    // Render just the top modal. In particular a pending confirmation must
    // own the entire focus scope even when a value editor remains open.
    let dialog = if let Some(message) = &d.message {
        form.message(message)
    } else if let Some(confirm) = &d.confirm {
        form.confirm(confirm)
    } else if d.write.open {
        form.write()
    } else if d.add_signal.open {
        form.add_signal()
    } else if d.acquisition.open {
        form.acquisition()
    } else if d.options.open {
        form.options()
    } else if d.connect.open {
        form.connect()
    } else {
        return None;
    };
    let mut layers = Vec::new();
    dialog.build(k, &mut layers);
    Some(
        col()
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .children(layers)
            .children(form.popups),
    )
}

struct Form<'a> {
    s: &'a State,
    k: &'a Kit,
    lang: Lang,
    popups: Vec<El>,
}

fn stack() -> El {
    col().w_full().gap(ITEM_SPACING.0)
}

fn line() -> El {
    row().w_full().center_y().gap(ITEM_SPACING.0)
}

fn footer() -> El {
    line()
        .flex_wrap()
        .padding(f32::from(WINDOW_MARGIN))
        .justify_end()
}

fn number_caption(lang: Lang, label: Tr, range: &RangeInclusive<f64>) -> String {
    let recommended = match label {
        Tr::OpTimeoutLabel => OPERATION_TIMEOUT_DEFAULT_SECS,
        Tr::TestIntervalLabel => TEST_INTERVAL_DEFAULT_SECS,
        _ => return tr(lang, label).to_owned(),
    };
    fmt(lang, label, &[range.start(), range.end(), &recommended])
}

impl Form<'_> {
    fn dialog(&self, key: &'static str, title: impl Into<String>, close: fn(&mut App)) -> Dialog {
        Dialog::new(key, title)
            .open(true)
            .fit()
            .body_padded(true)
            .body_scrollable(true)
            .close_label(tr(self.lang, Tr::Close))
            .on_close(move |s: &mut State| {
                s.dialogs.popup = None;
                close(&mut s.app);
                sync(s);
            })
    }

    fn note(&self, message: impl Into<String>) -> El {
        text(message.into())
            .font(self.k.ty.ui_compact)
            .color(self.k.c.text_base)
            .wrap_anywhere()
    }

    fn heading(&self, label: Tr) -> El {
        text(tr(self.lang, label))
            .font(self.k.ty.ui_medium)
            .color(self.k.c.text_base)
            .wrap()
    }

    fn error(&self, message: &str) -> El {
        self.note(message).color(self.k.c.danger.fg)
    }

    fn action(&self, label: Tr, enabled: bool, action: impl Fn(&mut App) + 'static) -> El {
        let variant = match label {
            Tr::Cancel | Tr::Close => ButtonVariant::Ghost,
            Tr::Connect | Tr::Add | Tr::Save => ButtonVariant::Submit,
            _ => ButtonVariant::Neutral,
        };
        self.action_variant(label, variant, enabled, action)
    }

    fn action_variant(
        &self,
        label: Tr,
        variant: ButtonVariant,
        enabled: bool,
        action: impl Fn(&mut App) + 'static,
    ) -> El {
        let danger = variant == ButtonVariant::Danger;
        Button::new(tr(self.lang, label))
            .disabled(!enabled)
            .variant(variant)
            .press_on_return(!danger)
            .on_press(move |s: &mut State, tx: &mut Tx| {
                if enabled && !tx.key_repeat() && (!danger || tx.mods().is_empty()) {
                    s.dialogs.popup = None;
                    action(&mut s.app);
                    sync(s);
                }
            })
            .build(self.k)
    }

    fn check(
        &self,
        label: Tr,
        checked: bool,
        enabled: bool,
        toggle: impl Fn(&mut App) + 'static,
    ) -> El {
        Checkbox::new(checked)
            .wrap()
            .label(tr(self.lang, label))
            .disabled(!enabled)
            .on_toggle(move |s: &mut State| toggle(&mut s.app))
            .build(self.k)
    }

    fn labeled(&self, label: impl Into<String>, control: El) -> El {
        col()
            .w_full()
            .gap(ITEM_SPACING.1)
            .child(
                text(label.into())
                    .font(self.k.ty.small_medium)
                    .color(self.k.c.text_muted)
                    .wrap(),
            )
            .child(control)
    }

    fn input(
        &self,
        key: &'static str,
        label: Tr,
        hint: Option<Tr>,
        get: fn(&App) -> &str,
        set: fn(&mut App, String),
    ) -> El {
        self.input_with_submit(key, label, hint, get, set, None)
    }

    fn input_with_submit(
        &self,
        key: &'static str,
        label: Tr,
        hint: Option<Tr>,
        get: fn(&App) -> &str,
        set: fn(&mut App, String),
        submit: Option<fn(&mut App)>,
    ) -> El {
        let secret = matches!(key, PASSWORD | DA_PASSWORD);
        let editor = move |value: &str| {
            let edit = TextEdit::new(value);
            if secret { edit.secure() } else { edit }
        };
        let value = get(&self.s.app);
        let initial;
        let edit = match self.s.dialogs.edits.get(key) {
            Some(buffer) => &buffer.editor,
            _ => {
                initial = editor(value);
                &initial
            }
        };
        let mut input = TextInput::new(edit)
            .label(tr(self.lang, label))
            .placeholder(match hint {
                Some(Tr::UaPortHint) => fmt(self.lang, Tr::UaPortHint, &[&DEFAULT_UA_PORT]),
                Some(t) => tr(self.lang, t).to_owned(),
                None => String::new(),
            })
            .width(None)
            .on_edit_opt(move |s: &mut State| {
                let d = &s.app.dialogs;
                if !d.connect.open && !d.write.open && !d.add_signal.open {
                    return None;
                }
                let buffer = s.dialogs.edits.entry(key).or_insert_with(|| EditBuffer {
                    editor: editor(get(&s.app)),
                    value: get,
                });
                Some(&mut buffer.editor)
            })
            .on_change(move |s: &mut State, _| {
                if let Some(buffer) = s.dialogs.edits.get(key) {
                    set(&mut s.app, buffer.editor.text.clone());
                    sync(s);
                }
            });
        if let Some(action) = submit {
            // Rune submits only the focused field, after editing and IME handling.
            input = input.on_submit(move |s: &mut State, tx: &mut Tx| {
                if !tx.key_repeat() && tx.mods().is_empty() && s.dialogs.popup.is_none() {
                    action(&mut s.app);
                    sync(s);
                }
            });
        }
        let d = &self.s.app.dialogs.connect;
        let error = match key {
            "ua-port" if d.invalid_direct_port() => Some(ConnectDialog::port_error(self.lang)),
            "ua-lds" if !d.lds_host_valid() => Some(tr(self.lang, Tr::LdsHostInvalid).to_owned()),
            _ => None,
        };
        if let Some(error) = error {
            input = input.invalid(true).description(error);
        }
        if secret {
            input = input.secure();
        }
        if matches!(label, Tr::SignalName | Tr::ValueLabel) {
            input = input.autofocus().select_all_on_focus(true);
        }
        let mut field = input.build(self.k).key(key);
        if submit.is_some() {
            // Rune scopes key previews to the modal. Its submit callback has
            // no KeyEvent, so inspect the actual modifiers on the input first.
            field = field.on_key_preview(super::ignore_modified_enter);
        }
        self.labeled(tr(self.lang, label), field)
    }

    fn number(
        &self,
        key: &'static str,
        label: Tr,
        value: f64,
        range: RangeInclusive<f64>,
        set: impl Fn(&mut App, f64) + 'static,
    ) -> El {
        let initial;
        let edit = match self.s.dialogs.numbers.get(key) {
            Some(edit) => edit,
            None => {
                initial = NumberFieldState::new(Some(value));
                &initial
            }
        };
        let caption = number_caption(self.lang, label, &range);
        let mut field = NumberField::new(edit)
            .label(caption.clone())
            .locale(self.lang.as_str())
            .range(range)
            .controlled_value(Some(value))
            .on_edit(move |s: &mut State| {
                s.dialogs
                    .numbers
                    .entry(key)
                    .or_insert_with(|| NumberFieldState::new(Some(value)))
            })
            .on_change(move |s: &mut State, v| {
                if let Some(v) = v {
                    set(&mut s.app, v);
                }
            });
        if matches!(label, Tr::SessionTimeoutLabel | Tr::AcquisitionInterval) {
            field = field.width(None);
        }
        if matches!(
            label,
            Tr::UpdateInterval | Tr::OpTimeoutLabel | Tr::TestIntervalLabel
        ) {
            field = field.suffix(tr(self.lang, Tr::SecondsShortSuffix));
        }
        if label == Tr::DeadbandLabel {
            field = field.step(0.1);
        } else {
            field = field.integer();
        }
        self.labeled(caption, field.build(self.k).key(key))
    }

    /// Keep the typed snapshot that produced this menu. An asynchronous
    /// discovery update cannot retarget an option by changing a model index.
    fn select<T: PartialEq + Clone + 'static>(
        &mut self,
        key: &'static str,
        label: Tr,
        current: Option<&T>,
        choices: Vec<(T, String)>,
        choose: impl Fn(&mut App, T) + 'static,
    ) -> El {
        self.select_in(key, label, current, None, choices, move |s, v| {
            choose(&mut s.app, v)
        })
    }

    fn select_in<T: PartialEq + Clone + 'static>(
        &mut self,
        key: &'static str,
        label: Tr,
        current: Option<&T>,
        current_label: Option<&str>,
        choices: Vec<(T, String)>,
        choose: impl Fn(&mut State, T) + 'static,
    ) -> El {
        let control = self.select_control(key, label, current, current_label, choices, choose);
        self.labeled(tr(self.lang, label), control)
    }

    fn select_control<T: PartialEq + Clone + 'static>(
        &mut self,
        key: &'static str,
        label: Tr,
        current: Option<&T>,
        current_label: Option<&str>,
        choices: Vec<(T, String)>,
        choose: impl Fn(&mut State, T) + 'static,
    ) -> El {
        // Rune clones the callback for menu rows. Keep a single copy of
        // discovery data even for a server with many endpoints.
        let choices = Rc::new(choices);
        let choose = Rc::new(choose);
        let selected = choices
            .iter()
            .position(|(v, _)| Some(v) == current)
            .map(|i| i.to_string());
        let placeholder = if label == Tr::FoundServers {
            if choices.is_empty() {
                Tr::ListEmptyManual
            } else {
                Tr::UaChooseServer
            }
        } else {
            Tr::NotSelected
        };
        Select::options(
            key,
            choices
                .iter()
                .enumerate()
                .map(|(i, (_, name))| SelectOption::new(i.to_string(), name.clone())),
        )
        .appearance(SelectAppearance::Field)
        .fill()
        .label(tr(self.lang, label))
        .placeholder(tr(self.lang, placeholder))
        .disabled(choices.is_empty())
        .current(selected.as_deref())
        .current_label(selected.as_ref().and(current_label))
        .open(self.s.dialogs.popup == Some(key))
        .on_toggle(move |s: &mut State| {
            s.dialogs.popup = (s.dialogs.popup != Some(key)).then_some(key)
        })
        .on_close(|s: &mut State| s.dialogs.popup = None)
        .on_choose(move |s: &mut State, id, _| {
            s.dialogs.popup = None;
            if let Some((v, _)) = id.parse::<usize>().ok().and_then(|i| choices.get(i)) {
                choose(s, v.clone());
                sync(s);
            }
        })
        .build(self.k, &mut self.popups)
    }
}

#[cfg(test)]
#[cfg(feature = "test-support")]
mod tests {
    use super::*;
    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    fn dialog_view(s: &State, cx: &mut Cx<State>) -> El {
        col()
            .w_full()
            .h_full()
            .children(view(s, cx, &Kit::neutral(false)))
    }

    #[test]
    fn settings_captions_follow_the_field_bounds_in_every_language() {
        for lang in Lang::ALL {
            for (key, recommended) in [
                (Tr::OpTimeoutLabel, OPERATION_TIMEOUT_DEFAULT_SECS),
                (Tr::TestIntervalLabel, TEST_INTERVAL_DEFAULT_SECS),
            ] {
                let caption = number_caption(lang, key, &(17.0..=217.0));
                assert!(caption.contains("17–217"), "{caption}");
                assert!(caption.contains(&recommended.to_string()), "{caption}");
            }
        }
    }

    #[test]
    fn rune_edits_signal_name_and_cancels_without_dispatch() {
        let mut app = App::new_test();
        app.dialogs.add_signal.open = true;
        let mut rt = Runtime::new(
            State::new(app),
            dialog_view,
            crate::rune_ui::MIN_WINDOW,
            Env::new(false, 1.0),
        );
        rt.frame(0.0);
        assert!(rt.try_click("signal-name").is_ok());
        for part in ["Tank.", "Уровень"] {
            rt.key(KeyEvent {
                key: Key::Text(part.into()),
                mods: Mods::NONE,
            });
            rt.frame(0.0);
        }
        assert_eq!(rt.state.app.dialogs.add_signal.item_id, "Tank.Уровень");
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::NONE,
        });
        rt.frame(0.0);
        assert!(!rt.state.app.dialogs.add_signal.open);
        assert!(rt.state.dialogs.edits.is_empty());
    }
}
