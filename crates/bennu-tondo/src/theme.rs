//! Tondo 画的窗口跟着用户选的配色。默认配色就是 Tondo 自己的深浅两套。别的配色只给了底色、文字色、强调色
//! 三样：照 Tondo 那套的明暗层次铺开——内容区就是配色的底色，侧栏、浮起来的、悬停的照 Tondo 两层之间差多少明度
//! 往上下推（色相、彩度跟着底色），次要文字、细线是底色和文字色按 Tondo 的比例混出来的，选中的淡底是底色里混一点
//! 强调色。这样每套配色都有同样的层次，又一眼认得出是那套配色。

use bennu_theme::{AppearanceMode, ColorSchemePreset, UiColorRoles};
use file_core::TagColor;
use tondo::{Color, PointerShape};
use tondo_ui::{Dot, Palette, Theme};

/// 选中的淡底里混多少强调色：再少就和悬停的那一层分不出。
const ACCENT_SOFT_DARK: f32 = 0.24;
const ACCENT_SOFT_LIGHT: f32 = 0.26;

/// 用户现在的配色：`roles` 是这套配色按现在的深浅铺开的颜色，`preset` 是选的哪一套。
pub fn of(
    roles: &UiColorRoles,
    preset: ColorSchemePreset,
    clickable_pointer: PointerShape,
) -> Theme {
    let dark = roles.mode == AppearanceMode::Dark;
    let base = Theme {
        clickable_pointer,
        ..match dark {
            true => Theme::dark(),
            false => Theme::light(),
        }
    };
    match preset {
        ColorSchemePreset::Default => base,
        ColorSchemePreset::Claude
        | ColorSchemePreset::Catppuccin
        | ColorSchemePreset::Everforest
        | ColorSchemePreset::Gruvbox
        | ColorSchemePreset::Nord
        | ColorSchemePreset::TokyoNight
        | ColorSchemePreset::Matugen => Theme {
            palette: tinted(&base.palette, roles, dark),
            ..base
        },
    }
}

/// 设置里「能点的上面显示手形」开没开。
pub fn clickable_pointer(hand_on_controls: bool) -> PointerShape {
    match hand_on_controls {
        true => PointerShape::Pointer,
        false => PointerShape::Default,
    }
}

fn tinted(base: &Palette, roles: &UiColorRoles, dark: bool) -> Palette {
    let background = roles.background;
    let text = roles.on_background;
    let accent = roles.primary;
    let (lightness, chroma, hue) = background.to_oklch();
    let card = base.card.to_oklch().0;
    // 这一层比内容区亮（暗）多少，照样推。
    let layer = |of: Color| Color::oklch(lightness + of.to_oklch().0 - card, chroma, hue);
    // 在内容区和文字之间的哪儿（按明度），就在配色的底色和文字色之间的哪儿。
    let between = |of: Color| {
        let toward = (of.to_oklch().0 - card) / (base.text.to_oklch().0 - card);
        background.mix(text, toward)
    };
    let soft = match dark {
        true => ACCENT_SOFT_DARK,
        false => ACCENT_SOFT_LIGHT,
    };
    Palette {
        window: layer(base.window),
        card: background,
        raised: layer(base.raised),
        high: layer(base.high),
        outline: between(base.outline),
        text,
        muted: between(base.muted),
        faint: between(base.faint),
        accent,
        on_accent: roles.on_primary,
        accent_soft: background.mix(accent, soft),
        on_accent_soft: text,
        selection: accent.with_alpha(0.30),
        knob: layer(base.knob),
        popover: layer(base.popover),
        inverse: text,
        on_inverse: background,
        ..*base
    }
}

/// 标签色的点。
pub fn tag_dot(color: TagColor) -> Dot {
    match color {
        TagColor::Red => Dot::Hue(22.0),
        TagColor::Orange => Dot::Hue(45.0),
        TagColor::Yellow => Dot::Hue(82.0),
        TagColor::Green => Dot::Hue(155.0),
        TagColor::Blue => Dot::Hue(250.0),
        TagColor::Purple => Dot::Hue(305.0),
        TagColor::Gray => Dot::Gray,
    }
}

#[cfg(test)]
mod tests {
    use bennu_theme::{AppearanceMode, ApplicationTheme, ColorSchemePreset, ThemeMode};
    use tondo_ui::Theme;

    use super::tinted;

    /// 每套配色、深浅两样：内容区就是配色的底色；各层比内容区亮（暗）多少和 Tondo 那套一样，层次不乱。
    #[test]
    fn every_scheme_keeps_the_layers_of_the_default_look() {
        let schemes = ColorSchemePreset::ALL.into_iter().filter(|preset| {
            !matches!(
                preset,
                ColorSchemePreset::Default | ColorSchemePreset::Matugen
            )
        });
        for preset in schemes {
            for (mode, base) in [
                (ThemeMode::Dark, Theme::dark()),
                (ThemeMode::Light, Theme::light()),
            ] {
                let roles = ApplicationTheme::new(AppearanceMode::Light).scheme_roles(mode, preset);
                let palette = tinted(&base.palette, &roles, mode == ThemeMode::Dark);
                let background = roles.background;
                assert_eq!(palette.card, background, "{preset:?} {mode:?}");
                let step =
                    |of: tondo::Color, card: tondo::Color| of.to_oklch().0 - card.to_oklch().0;
                for (ours, theirs) in [
                    (palette.window, base.palette.window),
                    (palette.raised, base.palette.raised),
                    (palette.high, base.palette.high),
                ] {
                    let (ours, theirs) =
                        (step(ours, palette.card), step(theirs, base.palette.card));
                    assert!(
                        (ours - theirs).abs() < 0.01,
                        "{preset:?} {mode:?}: {ours} {theirs}"
                    );
                }
            }
        }
    }
}
