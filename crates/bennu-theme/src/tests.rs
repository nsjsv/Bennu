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
        let roles = theme.scheme_roles(theme_mode, ColorSchemePreset::Default, AccentColor::Scheme);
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
            .scheme_roles(
                ThemeMode::Light,
                ColorSchemePreset::Default,
                AccentColor::Scheme
            )
            .background,
        rgb(0xffffff)
    );
    // 出名配色用自己的强调色。
    assert_eq!(
        theme
            .scheme_roles(
                ThemeMode::Light,
                ColorSchemePreset::Nord,
                AccentColor::Scheme
            )
            .primary,
        rgb(0x5e81ac)
    );
}

#[test]
fn matugen_follows_the_mode_and_looks_like_the_default_until_generated() {
    let mut theme = ApplicationTheme::new(SystemLook::UNKNOWN);
    for (theme_mode, _) in MODES {
        assert_eq!(
            theme.scheme_roles(theme_mode, ColorSchemePreset::Matugen, AccentColor::Scheme),
            theme.scheme_roles(theme_mode, ColorSchemePreset::Default, AccentColor::Scheme)
        );
    }

    theme.replace_matugen(Some(matugen()));
    assert!(theme.matugen_available());
    assert_eq!(
        theme
            .scheme_roles(
                ThemeMode::Light,
                ColorSchemePreset::Matugen,
                AccentColor::Scheme
            )
            .background,
        rgb(0xfdf7ff)
    );
    assert_eq!(
        theme
            .scheme_roles(
                ThemeMode::Dark,
                ColorSchemePreset::Matugen,
                AccentColor::Scheme
            )
            .background,
        rgb(0x141218)
    );
    // 生成文件只影响 Matugen，默认配色不会被它换色。
    assert_ne!(
        theme
            .scheme_roles(
                ThemeMode::Light,
                ColorSchemePreset::Default,
                AccentColor::Scheme
            )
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
                plain.scheme_roles(theme_mode, preset, AccentColor::Scheme),
                accented.scheme_roles(theme_mode, preset, AccentColor::Scheme),
            );
            assert_eq!(
                before != after,
                preset == ColorSchemePreset::System,
                "{preset:?}"
            );
        }
        // 系统没设时就是默认配色；设了也只换强调色，底色、字不动。
        let default =
            plain.scheme_roles(theme_mode, ColorSchemePreset::Default, AccentColor::Scheme);
        assert_eq!(
            plain.scheme_roles(theme_mode, ColorSchemePreset::System, AccentColor::Scheme),
            default
        );
        let system =
            accented.scheme_roles(theme_mode, ColorSchemePreset::System, AccentColor::Scheme);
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
                .active(
                    ThemeMode::Automatic,
                    ColorSchemePreset::Nord,
                    AccentColor::Scheme
                )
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

/// 自己挑的强调色换哪套配色、深浅都在，只换强调色，底色、字不动；跟着配色的一点不变。
#[test]
fn a_chosen_accent_goes_with_every_scheme_and_changes_nothing_else() {
    let theme = ApplicationTheme::new(SystemLook::reported(false, Some([0.2, 0.4, 0.8])));
    for (theme_mode, _) in MODES {
        for preset in ColorSchemePreset::ALL {
            let with = |accent| theme.scheme_roles(theme_mode, preset, accent);
            let own = with(AccentColor::Scheme);
            for accent in AccentColor::ALL.into_iter().skip(1) {
                let chosen = with(accent);
                assert_eq!(
                    (chosen.background, chosen.on_background),
                    (own.background, own.on_background)
                );
                let (_, chroma, hue) = chosen.primary.to_oklch();
                let wanted = accent.color(chosen.mode).expect("挑的").to_oklch().2;
                let apart = (hue - wanted).abs();
                assert!(
                    chroma > 0.05 && apart.min(360.0 - apart) < 25.0,
                    "{preset:?} {accent:?} {theme_mode:?}：{hue}"
                );
            }
        }
    }
}

#[test]
fn accent_names_in_the_settings_round_trip() {
    for accent in AccentColor::ALL {
        assert_eq!(
            AccentColor::from_config_value(accent.config_value()),
            Some(accent)
        );
    }
    assert_eq!(AccentColor::from_config_value("sepia"), None);
}
