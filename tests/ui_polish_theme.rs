//! Settings and localized labels shared by desktop themes.
use opclook::i18n::{Lang, Tr, tr};
use opclook::settings::{Options, Settings, Theme};

#[test]
fn ui7_script_tab_hint_says_not_implemented_in_every_language() {
    for lang in [Lang::Ru, Lang::En, Lang::Zh] {
        let hint = tr(lang, Tr::HintScriptTabNotImpl);
        assert!(!hint.is_empty());
        assert_ne!(hint, tr(lang, Tr::HintScriptTab));
    }
    assert!(tr(Lang::Ru, Tr::HintScriptTabNotImpl).contains("не реализовано"));
    assert!(tr(Lang::En, Tr::HintScriptTabNotImpl).contains("not implemented"));
}

#[test]
fn ui9_theme_defaults_to_system_and_old_settings_files_load() {
    assert_eq!(Options::default().theme, Theme::System);
    let mut value = serde_json::to_value(Options::default()).expect("serialize");
    value
        .as_object_mut()
        .expect("options object")
        .remove("theme");
    let old: Options = serde_json::from_value(value).expect("old file loads");
    assert_eq!(old.theme, Theme::System);
}

#[test]
fn ui9_theme_setting_roundtrips_through_the_settings_file() {
    let dir = std::env::temp_dir().join(format!("opclook-ui9-theme-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create dir");
    {
        let _redirect = opclook::settings::thread_dir::redirect(&dir);
        for theme in [Theme::Light, Theme::Dark, Theme::System] {
            let mut s = Settings::default();
            s.view.options.theme = theme;
            s.save().unwrap();
            assert_eq!(Settings::load().settings.view.options.theme, theme);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ui9_theme_labels_exist_in_every_language() {
    for lang in [Lang::Ru, Lang::En, Lang::Zh] {
        for key in [
            Tr::ThemeTitle,
            Tr::ThemeSystem,
            Tr::ThemeLight,
            Tr::ThemeDark,
            Tr::ThemeHint,
        ] {
            assert!(!tr(lang, key).is_empty());
        }
    }
}
