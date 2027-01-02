//! Tondo 画的窗口跟着用户选的配色。默认配色就是 Tondo 自己的深浅两套。别的配色只给了底色、文字色、强调色
//! 三样：照 Tondo 那套的明暗层次铺开——内容区就是配色的底色，窗口底、浮起来的照 Tondo 两层之间差多少明度往上下推
//! （色相、彩度跟着底色），按钮、卡片、边线是文字色淡淡的一层，和 Tondo 那套一样淡。这样每套配色都有同样的层次，
//! 又一眼认得出是那套配色。
//!
//! 窗口是半透明的（透多少在设置里调），后面可能是一片白也可能是一片黑，窗口底跟着变亮变暗。字、强调色在最难看清的那种底上不够清楚时，
//! 只动明度、不动色相，推到够清楚为止；配色给的够清楚就原样用。

use bennu_theme::window_controls::{CornerRoundness, SidebarStyle, WindowTransparency};
use bennu_theme::{label_on, AccentColor, AppearanceMode, ColorSchemePreset, UiColorRoles};
use file_core::TagColor;
use tondo::{Backdrop, Color, PointerShape};
use tondo_ui::{Dot, Grounds, Palette, Theme, Tint, HOVER_LAYER};

use crate::rail::{rail_margin, RAIL_CORNER};

/// 几种字和底的对比度至少多少：正文、次要的字、占位的字；警示、强调色当大字和图形看。
const TEXT_CONTRAST: f32 = 5.5;
const MUTED_CONTRAST: f32 = 3.2;
const FAINT_CONTRAST: f32 = 1.9;
const MARK_CONTRAST: f32 = 3.0;
/// 浮在内容上的条（毛玻璃）底下是一片白、一片黑时，上面的字。
const BAR_TEXT_CONTRAST: f32 = 4.5;
/// 选中的那一项上的字。
const SELECTED_TEXT_CONTRAST: f32 = 4.5;
/// 选中的和悬停的至少差多少：一眼分得出。
const SELECTED_FROM_HOVERED: f32 = 1.25;

/// 用户现在的配色：`roles` 是这套配色按现在的深浅铺开的颜色，`preset` 是选的哪一套，`accent` 是挑的强调色。
pub fn of(
    roles: &UiColorRoles,
    preset: ColorSchemePreset,
    accent: AccentColor,
    sidebar: SidebarStyle,
    transparency: WindowTransparency,
    roundness: CornerRoundness,
    clickable_pointer: PointerShape,
) -> Theme {
    let mut theme = match roles.mode {
        AppearanceMode::Dark => Theme::dark(),
        AppearanceMode::Light => Theme::light(),
    };
    theme.clickable_pointer = clickable_pointer;
    theme.palette.see_through = transparency.amount();
    theme.palette = match (preset, accent) {
        (ColorSchemePreset::Default, AccentColor::Scheme) => legible(&theme.palette),
        (ColorSchemePreset::Default | ColorSchemePreset::System, _) => {
            accented(&theme.palette, roles.primary)
        }
        (
            ColorSchemePreset::Claude
            | ColorSchemePreset::Catppuccin
            | ColorSchemePreset::Everforest
            | ColorSchemePreset::Gruvbox
            | ColorSchemePreset::Nord
            | ColorSchemePreset::TokyoNight
            | ColorSchemePreset::Matugen,
            _,
        ) => tinted(&theme.palette, roles),
    };
    match sidebar {
        // 贴着边的就是窗口底。
        SidebarStyle::Embedded => theme.palette.rail = theme.palette.window,
        // 和窗口的圆角同心：窗口的大出侧栏四周空的那一圈。
        SidebarStyle::Floating => {
            theme.radius.window = theme.radius.of(RAIL_CORNER) + rail_margin(sidebar);
        }
    }
    theme.radius = theme.radius.scaled(roundness.amount());
    theme
}

/// 设置里「能点的上面显示手形」开没开。
pub fn clickable_pointer(hand_on_controls: bool) -> PointerShape {
    match hand_on_controls {
        true => PointerShape::Pointer,
        false => PointerShape::Default,
    }
}

fn tinted(base: &Palette, roles: &UiColorRoles) -> Palette {
    let background = roles.background;
    let ink = roles.on_background;
    let (lightness, chroma, hue) = background.to_oklch();
    let card = base.card.to_oklch().0;
    // 这一层比内容区亮（暗）多少，照样推。
    let layer = |of: Color| Color::oklch(lightness + of.to_oklch().0 - card, chroma, hue);
    // 文字色离底色近的配色，灰淡得按那么多加浓，这一层才和 Tondo 那套差得一样多。
    let reach = (base.text.to_oklch().0 - card) / (ink.to_oklch().0 - lightness);
    let veil = |of: Color| ink.with_alpha(of.a * reach);
    // 在内容区和文字之间的哪儿（按明度），就在配色的底色和文字色之间的哪儿。
    let between = |of: Color| {
        let toward = (of.to_oklch().0 - card) / (base.text.to_oklch().0 - card);
        background.mix(ink, toward)
    };
    let scheme = accented(
        &Palette {
            window: layer(base.window),
            card: background,
            rail: veil(base.raised).laid_on(background),
            raised: veil(base.raised),
            high: veil(base.high),
            outline: veil(base.outline),
            knob: match roles.mode {
                AppearanceMode::Dark => veil(base.knob),
                AppearanceMode::Light => layer(base.knob),
            },
            popover: layer(base.popover),
            code: Tint {
                lightness: base.code.lightness + lightness - card,
                ..base.code
            },
            text: ink,
            muted: between(base.muted),
            faint: between(base.faint),
            ..*base
        },
        roles.primary,
    );
    Palette {
        inverse: scheme.text,
        on_inverse: background,
        ..scheme
    }
}

/// `ground` 换上强调色 `accent`，看不清的推清楚。
fn accented(ground: &Palette, accent: Color) -> Palette {
    let scheme = legible(&Palette {
        accent,
        accent_soft: accent.mix(ground.text, 0.5).with_alpha(0.0),
        on_accent_soft: ground.text,
        ..*ground
    });
    Palette {
        on_accent: label_on(scheme.accent),
        selection: scheme.accent.with_alpha(ground.selection.a),
        ..scheme
    }
}

/// 把 `palette` 里看不清的推清楚：窗口后面是一片白、一片黑都得看得清。
fn legible(palette: &Palette) -> Palette {
    let Grounds {
        window,
        sheet,
        rail,
        menu,
    } = palette.grounds(Backdrop::Blurred);
    let behind = [Color::hex(0xffffff), Color::hex(0x000000)];
    let shown = |ground: Color| behind.map(|behind| behind.over(ground));
    let [[a, b], [c, d], [e, f], [g, h]] = [window, rail, sheet, menu].map(shown);
    let everywhere = [a, b, c, d, e, f, g, h];

    let text = readable(palette.text, &everywhere, TEXT_CONTRAST);
    let accent = readable(palette.accent, &[e, f], MARK_CONTRAST);
    // 警示的字也垫在它自己的淡底上（按钮、出错的卡片）。
    let warned = everywhere.map(|ground| ground.over(palette.danger_soft));
    let accent_soft = selection_layer(palette.accent_soft, text, &everywhere);
    let selected = everywhere.map(|ground| ground.over(accent_soft));
    Palette {
        text,
        muted: readable(palette.muted, &everywhere, MUTED_CONTRAST),
        faint: readable(palette.faint, &everywhere, FAINT_CONTRAST),
        accent,
        accent_ink: readable(accent, &selected, MARK_CONTRAST),
        accent_soft,
        on_accent_soft: readable(palette.on_accent_soft, &selected, SELECTED_TEXT_CONTRAST),
        danger: readable(palette.danger, &warned, MARK_CONTRAST),
        bar_tint: bar_tint(palette, text, behind),
        ..*palette
    }
}

/// 在每一种 `grounds` 上都有 `contrast` 那么清楚的 `ink`：不够时只推明度，比底亮的往亮推、比底暗的往暗推。
fn readable(ink: Color, grounds: &[Color], contrast: f32) -> Color {
    let reads = |ink: Color| {
        grounds
            .iter()
            .all(|ground| ink.contrast(*ground) >= contrast)
    };
    if reads(ink) {
        return ink;
    }
    let (lightness, chroma, hue) = ink.to_oklch();
    let brightest = grounds
        .iter()
        .map(|ground| ground.luminance())
        .fold(0.0, f32::max);
    let end = match ink.luminance() > brightest {
        true => 1.0,
        false => 0.0,
    };
    let pushed = |amount: f32| Color::oklch(lightness + (end - lightness) * amount, chroma, hue);
    pushed(least(|amount| reads(pushed(amount))))
}

/// 浮在内容上的条盖多浓：配色给的盖上去、底下是 `behind` 里哪一种时字都看得清就用它，不够时加到刚好够。
fn bar_tint(palette: &Palette, text: Color, behind: [Color; 2]) -> f32 {
    let reads = |tint: f32| {
        behind.iter().all(|under| {
            let bar = under.mix(palette.popover, tint);
            text.contrast(bar) >= BAR_TEXT_CONTRAST
        })
    };
    match reads(palette.bar_tint) {
        true => palette.bar_tint,
        false => least(reads),
    }
}

/// 选中的那一项垫的一层：`tint` 不够浓时加到刚好在每一种 `grounds` 上都和悬停的分得出，再浓字就看不清了。
fn selection_layer(tint: Color, text: Color, grounds: &[Color]) -> Color {
    let hover = text.with_alpha(HOVER_LAYER);
    let stands_out = |alpha: f32| {
        grounds.iter().all(|ground| {
            let selected = ground.over(tint.with_alpha(alpha));
            selected.contrast(ground.over(hover)) >= SELECTED_FROM_HOVERED
        })
    };
    match stands_out(tint.a) {
        true => tint,
        false => tint.with_alpha(least(stands_out)),
    }
}

/// 0..=1 里最小的够用的那个数（越大越够，1 一定够）。
fn least(enough: impl Fn(f32) -> bool) -> f32 {
    let (mut short, mut wide) = (0.0, 1.0);
    // 十次以后差不到千分之一，颜色上看不出。
    for _ in 0..10 {
        let middle = (short + wide) / 2.0;
        match enough(middle) {
            true => wide = middle,
            false => short = middle,
        }
    }
    wide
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
    use bennu_theme::window_controls::{CornerRoundness, SidebarStyle, WindowTransparency};
    use bennu_theme::{
        parse_matugen_colors, AccentColor, ApplicationTheme, ColorSchemePreset, SystemLook,
        ThemeMode,
    };
    use tondo::{Backdrop, Color, PointerShape};
    use tondo_ui::{Grounds, Palette, Theme, Tone, HOVER_LAYER};

    use super::of;
    use crate::rail::{rail_margin, RAIL_CORNER};

    /// 每套配色（自动生成的用样例文件）、深浅两样，各配一遍能挑的强调色；跟系统的多配几种难看清的强调色。
    fn every_scheme(transparency: WindowTransparency) -> Vec<(String, Palette, Color)> {
        let mut schemes = ApplicationTheme::new(SystemLook::UNKNOWN);
        let generated = include_str!("../../bennu-theme/test-data/matugen.toml");
        schemes.replace_matugen(Some(parse_matugen_colors(generated).expect("样例文件")));
        let accents = [
            None,
            Some([1.0; 3]),
            Some([0.0; 3]),
            Some([0.78, 0.53, 0.0]),
        ];
        let followed = accents.map(|accent| (ColorSchemePreset::System, accent));
        ColorSchemePreset::ALL
            .into_iter()
            .filter(|preset| *preset != ColorSchemePreset::System)
            .map(|preset| (preset, None))
            .chain(followed)
            .flat_map(|scheme| [(scheme, ThemeMode::Dark), (scheme, ThemeMode::Light)])
            .flat_map(|scheme| AccentColor::ALL.map(|chosen| (scheme, chosen)))
            .map(|(((preset, accent), mode), chosen)| {
                schemes.replace_system(SystemLook::reported(false, accent));
                let roles = schemes.scheme_roles(mode, preset, chosen);
                let theme = of(
                    &roles,
                    preset,
                    chosen,
                    SidebarStyle::Floating,
                    transparency,
                    CornerRoundness::default(),
                    PointerShape::Default,
                );
                let name = format!("{preset:?} {accent:?} {mode:?} {chosen:?}");
                (name, theme.palette, roles.background)
            })
            .collect()
    }

    /// 透明窗口的窗口底、悬浮的侧栏、内容那张纸、菜单，后面分别是一片白、一片黑时露出来的样子。
    fn every_ground(palette: &Palette) -> [Color; 8] {
        let Grounds {
            window,
            sheet,
            rail,
            menu,
        } = palette.grounds(Backdrop::Blurred);
        let (white, black) = (Color::hex(0xffffff), Color::hex(0x000000));
        [
            white.over(window),
            white.over(rail),
            white.over(sheet),
            white.over(menu),
            black.over(window),
            black.over(rail),
            black.over(sheet),
            black.over(menu),
        ]
    }

    /// 不管后面是什么、透明度调到哪，每套配色的字都看得清，选中的和悬停的分得出，按钮、边线不和底混在一起。
    /// 比默认的更透时字已经推到头，正文、选中的字和几层灰淡一些，也还认得出。
    #[test]
    fn every_scheme_reads_well_whatever_is_behind_the_window() {
        let at = |percent| WindowTransparency::from_percent(percent).expect("在范围里");
        for (transparency, text, selected_text, button, outline) in [
            (at(0), 5.45, 4.45, 1.12, 1.5),
            (WindowTransparency::default(), 5.45, 4.45, 1.12, 1.5),
            (at(WindowTransparency::MAX_PERCENT), 4.5, 3.25, 1.09, 1.35),
        ] {
            for (name, palette, _) in every_scheme(transparency) {
                for ground in every_ground(&palette) {
                    let on_ground = |ink: Color| ink.contrast(ground);
                    let selected = ground.over(palette.accent_soft);
                    let hovered = ground.over(palette.state_layer(HOVER_LAYER));
                    let warned = ground.over(palette.danger_soft);
                    for (what, got, least) in [
                        ("正文", on_ground(palette.text), text),
                        ("次要的字", on_ground(palette.muted), 3.15),
                        ("占位的字", on_ground(palette.faint), 1.85),
                        ("警示的字", palette.danger.contrast(warned), 2.95),
                        ("选中的和悬停的", selected.contrast(hovered), 1.24),
                        (
                            "选中的字",
                            palette.on_accent_soft.contrast(selected),
                            selected_text,
                        ),
                        ("选中的图标", palette.accent_ink.contrast(selected), 2.95),
                        ("按钮", on_ground(ground.over(palette.high)), button),
                        ("边线", on_ground(ground.over(palette.outline)), outline),
                    ] {
                        assert!(
                            got >= least,
                            "{name} {transparency:?} {ground:?}：{what}只有 {got:.2}"
                        );
                    }
                }
                for under in [0xffffff, 0x000000].map(Color::hex) {
                    let bar = under.mix(palette.popover, palette.bar_tint);
                    let got = palette.text.contrast(bar);
                    assert!(got >= 4.45, "{name} {under:?}：浮着的条上的字只有 {got:.2}");
                }
                let label = palette.on_accent.contrast(palette.accent);
                assert!(label >= 3.0, "{name}：强调色上的字只有 {label:.2}");
            }
        }
    }

    /// 内容区就是配色的底色；窗口底、灰的几层和内容区差多少跟 Tondo 那套一样，层次不乱。没调过透明度的默认配色就是
    /// Tondo 那两套，一个颜色都不动。
    #[test]
    fn every_scheme_keeps_the_layers_of_the_default_look() {
        for (name, palette, background) in every_scheme(WindowTransparency::default()) {
            let dark = palette.text.luminance() > palette.card.luminance();
            let base = match dark {
                true => Theme::dark().palette,
                false => Theme::light().palette,
            };
            if name.starts_with("Default") && name.ends_with("Scheme") {
                assert_eq!(palette, base);
                continue;
            }
            // 跟系统的、自己挑的只在默认配色上换强调色，底也是 Tondo 那两套的。
            let sheet = match name.starts_with("System") || name.starts_with("Default") {
                true => base.card,
                false => background,
            };
            assert_eq!(palette.card, sheet, "{name}");
            for layer in [Tone::Window, Tone::Raised, Tone::High] {
                let step = |of: &Palette| {
                    let laid = of.card.over(of.tone(layer));
                    laid.to_oklch().0 - of.card.to_oklch().0
                };
                let (ours, theirs) = (step(&palette), step(&base));
                assert!(
                    (ours - theirs).abs() < 0.015,
                    "{name} {layer:?}：{ours} {theirs}"
                );
            }
        }
    }

    /// 悬浮的侧栏和窗口的圆角同心：窗口的圆角正好大出侧栏四周空的那一圈；嵌入的窗口圆角不变。
    #[test]
    fn a_floating_rail_shares_its_corner_centre_with_the_window() {
        let roles = ApplicationTheme::new(SystemLook::UNKNOWN).scheme_roles(
            ThemeMode::Light,
            ColorSchemePreset::Default,
            AccentColor::Scheme,
        );
        let radius = |sidebar, roundness| {
            of(
                &roles,
                ColorSchemePreset::Default,
                AccentColor::Scheme,
                sidebar,
                WindowTransparency::default(),
                roundness,
                PointerShape::Default,
            )
            .radius
        };
        let floating = SidebarStyle::Floating;
        let full = CornerRoundness::default();
        let panel = Theme::light().radius.of(RAIL_CORNER);
        assert_eq!(radius(floating, full).window, panel + rail_margin(floating));
        assert_eq!(
            radius(SidebarStyle::Embedded, full).window,
            Theme::light().radius.window
        );
        // 调到头，悬浮时侧栏四周还空着，窗口也得是直角。
        let square = CornerRoundness::from_percent(0).unwrap();
        for sidebar in SidebarStyle::ALL {
            assert_eq!(
                radius(sidebar, square),
                Theme::light().radius.scaled(0.0),
                "{sidebar:?}"
            );
        }
    }

    /// 贴着边的侧栏就是窗口底：浮起来、收回去时颜色从这里变起、变到这里，头尾都不跳。
    #[test]
    fn an_embedded_rail_is_the_window_ground_in_every_scheme() {
        let schemes = ApplicationTheme::new(SystemLook::reported(true, None));
        for preset in ColorSchemePreset::ALL {
            let roles = schemes.scheme_roles(ThemeMode::Dark, preset, AccentColor::Scheme);
            let theme = of(
                &roles,
                preset,
                AccentColor::Scheme,
                SidebarStyle::Embedded,
                WindowTransparency::default(),
                CornerRoundness::default(),
                PointerShape::Default,
            );
            let grounds = theme.palette.grounds(Backdrop::Blurred);
            assert_eq!(grounds.rail, grounds.window, "{preset:?}");
        }
    }
}
