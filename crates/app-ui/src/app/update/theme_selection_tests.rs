use bennu_theme::{AccentColor, ColorSchemePreset, ThemeMode};

use super::*;
use crate::config;

#[test]
fn built_in_theme_selection_updates_the_active_theme() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());

    drop(browser.update(Message::ThemeModeSelected(ThemeMode::Dark)));
    drop(browser.update(Message::ColorSchemePresetSelected(ColorSchemePreset::Nord)));

    assert_eq!(browser.user_config.theme_mode, ThemeMode::Dark);
    assert_eq!(browser.user_config.color_scheme, ColorSchemePreset::Nord);
    assert!(
        browser
            .application_theme
            .active(
                browser.user_config.theme_mode,
                browser.user_config.color_scheme,
                browser.user_config.accent_color
            )
            .mode
            == bennu_theme::AppearanceMode::Dark
    );
}

#[test]
fn matugen_follows_the_selected_mode_like_every_other_scheme() {
    let mut user_config = config::default_user_config();
    user_config.theme_mode = ThemeMode::Light;
    user_config.color_scheme = ColorSchemePreset::Matugen;
    let (mut browser, _) = FileBrowser::new(user_config);

    drop(browser.update(Message::ThemeModeSelected(ThemeMode::Dark)));

    assert_eq!(browser.user_config.theme_mode, ThemeMode::Dark);
    assert!(browser.theme(browser.main_window).mode == bennu_theme::AppearanceMode::Dark);
}

#[test]
fn a_system_mode_change_restyles_the_windows_right_away() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    assert_eq!(
        browser.theme(browser.main_window).mode,
        bennu_theme::AppearanceMode::Light
    );

    drop(browser.update(Message::SystemLookChanged(
        bennu_theme::SystemLook::reported(true, None),
    )));

    assert!(browser.theme(browser.main_window).mode == bennu_theme::AppearanceMode::Dark);
}

/// 自己挑的强调色换配色也带着；「系统强调色」那套和它只能有一个说了算：后挑的算数。
#[test]
fn a_chosen_accent_stays_until_the_system_accent_is_asked_for() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    drop(browser.update(Message::AccentColorSelected(AccentColor::Blue)));
    drop(browser.update(Message::ColorSchemePresetSelected(ColorSchemePreset::Nord)));
    assert_eq!(browser.user_config.accent_color, AccentColor::Blue);

    drop(browser.update(Message::ColorSchemePresetSelected(
        ColorSchemePreset::System,
    )));
    assert_eq!(browser.user_config.accent_color, AccentColor::Scheme);

    drop(browser.update(Message::AccentColorSelected(AccentColor::Green)));
    assert_eq!(
        (
            browser.user_config.color_scheme,
            browser.user_config.accent_color
        ),
        (ColorSchemePreset::Default, AccentColor::Green)
    );
}
