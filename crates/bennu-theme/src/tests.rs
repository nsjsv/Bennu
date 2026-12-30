use super::scheme::rgb;
use super::*;

const MODES: [(ThemeMode, AppearanceMode); 2] = [
    (ThemeMode::Light, AppearanceMode::Light),
    (ThemeMode::Dark, AppearanceMode::Dark),
];

fn matugen() -> MatugenColors {
    parse_matugen_colors(include_str!("../test-data/matugen.toml")).expect("matugen fixture")
}

#[test]
fn default_scheme_is_black_white_and_gray_without_any_tint() {
    let theme = ApplicationTheme::new(SystemLook::UNKNOWN);
    let gray =
        |color: Color| (color.r - color.g).abs() < 0.002 && (color.g - color.b).abs() < 0.002;
    for (theme_mode, _) in MODES {
        let roles = theme.scheme_roles(theme_mode, ColorSchemePreset::Default);
        for (role, color) in [
            ("window", roles.background),
            ("sidebar", roles.surface_dim),
            ("card", roles.surface_container),
            ("accent", roles.primary),
            ("switch knob", roles.on_primary),
            ("selected file", roles.primary_container),
        ] {
            assert!(gray(color), "{theme_mode:?} {role}: {color:?}");
        }
    }
    assert_eq!(
        theme
            .scheme_roles(ThemeMode::Light, ColorSchemePreset::Default)
            .background,
        rgb(0xffffff)
    );
    // 出名配色用自己的强调色。
    assert_eq!(
        theme
            .scheme_roles(ThemeMode::Light, ColorSchemePreset::Nord)
            .primary,
        rgb(0x5e81ac)
    );
}

#[test]
fn matugen_follows_the_mode_and_looks_like_the_default_until_generated() {
    let mut theme = ApplicationTheme::new(SystemLook::UNKNOWN);
    for (theme_mode, _) in MODES {
        assert_eq!(
            theme.scheme_roles(theme_mode, ColorSchemePreset::Matugen),
            theme.scheme_roles(theme_mode, ColorSchemePreset::Default)
        );
    }

    theme.replace_matugen(Some(matugen()));
    assert!(theme.matugen_available());
    assert_eq!(
        theme
            .scheme_roles(ThemeMode::Light, ColorSchemePreset::Matugen)
            .background,
        rgb(0xfdf7ff)
    );
    assert_eq!(
        theme
            .scheme_roles(ThemeMode::Dark, ColorSchemePreset::Matugen)
            .background,
        rgb(0x141218)
    );
    // 生成文件只影响 Matugen，默认配色不会被它换色。
    assert_ne!(
        theme
            .scheme_roles(ThemeMode::Light, ColorSchemePreset::Default)
            .background,
        rgb(0xfdf7ff)
    );
}

#[test]
fn only_the_system_scheme_takes_the_accent_chosen_in_the_system() {
    let accent = [0.2, 0.4, 0.8];
    let plain = ApplicationTheme::new(SystemLook::UNKNOWN);
    let accented = ApplicationTheme::new(SystemLook::reported(false, Some(accent)));
    for (theme_mode, _) in MODES {
        for preset in ColorSchemePreset::ALL {
            let (before, after) = (
                plain.scheme_roles(theme_mode, preset),
                accented.scheme_roles(theme_mode, preset),
            );
            assert_eq!(
                before != after,
                preset == ColorSchemePreset::System,
                "{preset:?}"
            );
        }
        // 系统没设时就是默认配色；设了也只换强调色，底色、字不动。
        let default = plain.scheme_roles(theme_mode, ColorSchemePreset::Default);
        assert_eq!(
            plain.scheme_roles(theme_mode, ColorSchemePreset::System),
            default
        );
        let system = accented.scheme_roles(theme_mode, ColorSchemePreset::System);
        assert_eq!(
            (system.background, system.on_background),
            (default.background, default.on_background)
        );
    }
}

#[test]
fn automatic_mode_follows_the_system_and_fixed_modes_ignore_it() {
    let mut theme = ApplicationTheme::new(SystemLook::UNKNOWN);
    for system_mode in [AppearanceMode::Light, AppearanceMode::Dark] {
        theme.replace_system(SystemLook {
            mode: system_mode,
            accent: None,
        });
        assert_eq!(theme.effective_mode(ThemeMode::Automatic), system_mode);
        assert_eq!(
            theme.effective_mode(ThemeMode::Light),
            AppearanceMode::Light
        );
        assert_eq!(theme.effective_mode(ThemeMode::Dark), AppearanceMode::Dark);
        assert_eq!(
            theme
                .active(ThemeMode::Automatic, ColorSchemePreset::Nord)
                .mode
                == AppearanceMode::Dark,
            system_mode == AppearanceMode::Dark
        );
    }
}

#[test]
fn theme_modes_keep_their_stable_config_values() {
    assert_eq!(
        ThemeMode::ALL.map(ThemeMode::config_value),
        ["light", "dark", "automatic"]
    );
}
