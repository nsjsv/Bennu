//! 「外观」：深浅、配色、透明度、文件图标、字体、窗口按钮、工具栏、侧栏、指针、动画。

use bennu_theme::file_icons::FileIconStyle;
use bennu_theme::typography::{DEFAULT_TEXT_SIZE, TEXT_SIZE_CHOICES};
use bennu_theme::window_controls::{CornerRoundness, SidebarStyle, WindowTransparency};
use bennu_theme::{AccentColor, ColorSchemePreset, ThemeMode, UiColorRoles};
use tondo::Color;
use tondo_ui::{
    button, card_grid, column, container, icon, option_card, reorder_bar, row, slider, switch,
    text, Align, BarEnd, BarSlot, Corner, Edges, Element, Icon, TextSize, Tone,
};

use super::chrome::page;
use super::snapshot::Page;
use crate::app::font_settings::{FontRole, InstalledFontList};
use crate::app::FileBrowser;
use crate::model::{Message, WindowControlKind, WindowControlSide, WindowControlsConfig};
use crate::tondo_windows::app::WindowsApp;
use crate::tondo_windows::page::{
    field_line, group, inset, named_row, setting, trailing_setting, Choices, Note,
};

/// 配色缩略图多大（逻辑像素）：一个迷你窗口。
const THUMBNAIL: (f32, f32) = (96.0, 64.0);
/// 配色卡片的内边距，和行的缩进一样：缩略图和上下的字对齐，选中的底和悬停的底一样宽。
const CARD_PADDING: f32 = 12.0;
/// 配色一排最多几张：八套正好两排。
const SCHEMES_PER_LINE: usize = 4;
/// 标题栏预览上的窗口按钮和主窗口的一样（逻辑像素）：24 的圆、12 的图标。挨着的两个隔 12，比主窗口宽 4：悬停时
/// 那一圈外沿离圆 7，隔 8 就贴着旁边的圆了。预览条和主窗口顶栏一样高，两头的圆离边一样远。
const CONTROL: f32 = 24.0;
const CONTROL_ICON: f32 = 12.0;
const CONTROL_GAP: f32 = 12.0;
const TITLE_BAR_HEIGHT: f32 = 48.0;
const TITLE_BAR_INSET: f32 = 8.0;
/// 滑杆后面的百分数占多宽（逻辑像素）：最长的「100%」也放得下，拖着时滑杆不变长变短。
const PERCENT_WIDTH: f32 = 42.0;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AppearancePage {
    mode: Choices<ThemeMode>,
    schemes: Vec<SchemeCard>,
    /// 各个强调色换上以后真正的颜色，和它们一样的先后。
    accents: Choices<(AccentColor, Color)>,
    transparency: WindowTransparency,
    roundness: CornerRoundness,
    icons: Choices<FileIconStyle>,
    icons_note: Option<Note>,
    interface_font: Choices<String>,
    monospace_font: Choices<String>,
    text_size: Choices<u16>,
    title_bar: TitleBar,
    sidebar: Choices<SidebarStyle>,
    hand_pointer: bool,
    animations: bool,
}

/// 一套配色：缩略图是这套配色换上后真正的颜色画的迷你窗口（SVG 原文，设置窗口那边解析一次存着）。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SchemeCard {
    preset: ColorSchemePreset,
    name: String,
    pub(super) thumbnail: String,
    selected: bool,
    /// 还用不了时说一句（壁纸取色还没生成）。
    note: Option<String>,
}

/// 标题栏预览：两边看得见的窗口按钮（都从左往右），最小化、最大化开没开，是不是改过。
#[derive(Clone, Debug, PartialEq)]
struct TitleBar {
    left: Vec<WindowControlKind>,
    right: Vec<WindowControlKind>,
    minimize: bool,
    maximize: bool,
    customized: bool,
}

impl TitleBar {
    fn of(config: &WindowControlsConfig) -> Self {
        let shown = |side| config.shown_on(side).collect();
        let visible = |kind| config.placement(kind).visibility().is_visible();
        Self {
            left: shown(WindowControlSide::Left),
            right: shown(WindowControlSide::Right),
            minimize: visible(WindowControlKind::Minimize),
            maximize: visible(WindowControlKind::MaximizeRestore),
            customized: *config != WindowControlsConfig::default(),
        }
    }

    fn side(&mut self, end: BarEnd) -> (&mut Vec<WindowControlKind>, WindowControlSide) {
        match end {
            BarEnd::Start => (&mut self.left, WindowControlSide::Left),
            BarEnd::End => (&mut self.right, WindowControlSide::Right),
        }
    }

    /// 预览上拖完：自己这份先挪好（松手的那一帧就是新顺序），返回告诉主窗口放到哪的消息。排在落点后面那个
    /// 看得见的按钮前面；藏着的不在预览里，留在原处。
    fn moved(&mut self, from: BarSlot, to: BarSlot) -> Message {
        let kind = self.side(from.end).0.remove(from.index);
        let (shown, side) = self.side(to.end);
        let before = shown.get(to.index).copied();
        shown.insert(to.index, kind);
        Message::WindowControlPlaced { kind, side, before }
    }

    /// 一条标题栏预览（拖着换顺序、换边）和它下面的说明、恢复默认，再是最小化、最大化两个开关。
    fn view(&self) -> Vec<Element<WindowsApp>> {
        let bar = reorder_bar(
            self.left.iter().map(|kind| window_control(*kind)).collect(),
            self.right
                .iter()
                .map(|kind| window_control(*kind))
                .collect(),
        )
        .gap(CONTROL_GAP)
        .corner(Corner::Round)
        .on_move(|app: &mut WindowsApp, from, to| {
            let mut placed = None;
            app.adjust(|page| {
                if let Page::Appearance(page) = page {
                    placed = Some(page.title_bar.moved(from, to));
                }
            });
            if let Some(message) = placed {
                app.send(message);
            }
        });
        let preview = container(bar)
            .padding(Edges::symmetric(
                (TITLE_BAR_HEIGHT - CONTROL) / 2.0,
                TITLE_BAR_INSET,
            ))
            .background(Tone::Window)
            .corner(Corner::Window)
            .width(tondo_ui::fill());
        let mut reset = button(tr!("Restore defaults"));
        if self.customized {
            reset = reset.on_press(|app: &mut WindowsApp| app.send(Message::WindowControlsReset));
        }
        let explained = row![
            Note::Hint(tr!(
                "Drag a button to reorder it, or past the middle to move it to the other side. With the keyboard: Alt+← and Alt+→"
            ))
            .view(),
            reset
        ]
        .gap(16.0)
        .align(Align::Center);
        let shown = |kind: WindowControlKind, visible: bool| {
            trailing_setting(
                kind.label(),
                None,
                switch(String::new(), visible).on_toggle(move |app: &mut WindowsApp, _| {
                    app.send(Message::WindowControlVisibilityToggled(kind));
                }),
            )
        };
        vec![
            inset(column![preview, explained].gap(12.0).padding(Edges {
                top: 12.0,
                bottom: 12.0,
                ..Edges::ZERO
            })),
            shown(WindowControlKind::Minimize, self.minimize),
            shown(WindowControlKind::MaximizeRestore, self.maximize),
        ]
    }
}

impl AppearancePage {
    pub(super) fn of(browser: &FileBrowser) -> Self {
        let config = browser.user_config();
        let accented = |accent: AccentColor| {
            let roles = browser.color_scheme_roles(config.color_scheme, accent);
            (accent, roles.primary)
        };
        // 换上哪套都带着自己挑的强调色，只有跟系统的那套不带。
        let roles_of = |preset| match preset {
            ColorSchemePreset::System => browser.color_scheme_roles(preset, AccentColor::Scheme),
            preset => browser.color_scheme_roles(preset, config.accent_color),
        };
        let schemes = ColorSchemePreset::ALL
            .into_iter()
            .map(|preset| SchemeCard {
                preset,
                name: preset.display_label(),
                thumbnail: thumbnail_svg(&roles_of(preset), config.corner_roundness),
                selected: preset == config.color_scheme,
                note: match preset {
                    ColorSchemePreset::Matugen if !browser.matugen_colors_available() => {
                        Some(tr!("Not generated"))
                    }
                    ColorSchemePreset::System if !browser.system_accent_available() => {
                        Some(tr!("Not set by the system"))
                    }
                    _ => None,
                },
            })
            .collect();
        Self {
            mode: Choices::new(ThemeMode::ALL, |mode| mode.label(), &config.theme_mode),
            schemes,
            accents: Choices::new(
                AccentColor::ALL.map(accented),
                |(accent, _)| accent.label(),
                &accented(config.accent_color),
            ),
            transparency: config.window_transparency,
            roundness: config.corner_roundness,
            icons: Choices::new(
                FileIconStyle::ALL,
                |style| style.label(),
                &config.file_icon_style,
            ),
            icons_note: browser
                .icon_theme_in_use()
                .filter(|_| config.file_icon_style == FileIconStyle::System)
                .map(|theme| match theme.name() {
                    Some(name) => Note::Hint(tr!("Icon theme: %1", name)),
                    None => Note::Hint(tr!(
                        "The system's icon theme was not found, so the colored icons are used"
                    )),
                }),
            interface_font: font_choices(browser, FontRole::Interface, &config.interface_font),
            monospace_font: font_choices(browser, FontRole::Monospace, &config.monospace_font),
            text_size: Choices::new(
                TEXT_SIZE_CHOICES,
                |size| match *size == DEFAULT_TEXT_SIZE {
                    true => tr!("%1 (default)", size),
                    false => size.to_string(),
                },
                &config.interface_text_size,
            ),
            title_bar: TitleBar::of(&config.window_controls),
            sidebar: Choices::new(
                SidebarStyle::ALL,
                |style| style.label(),
                &config.sidebar_style,
            ),
            hand_pointer: config.hand_pointer_on_controls,
            animations: config.animations,
        }
    }

    pub(super) fn schemes(&self) -> &[SchemeCard] {
        &self.schemes
    }

    pub(super) fn view(&self, app: &WindowsApp) -> Element<WindowsApp> {
        // 几列平分整行：卡片两头和上下各行的悬停底对齐，窗口多宽左右都空得一样。
        let schemes = card_grid(
            self.schemes
                .iter()
                .map(|scheme| scheme_card(app, scheme))
                .collect(),
        )
        .min_column(THUMBNAIL.0 + 2.0 * CARD_PADDING)
        .max_columns(SCHEMES_PER_LINE)
        // 侧栏悬浮时四周空着、内容区窄一些：默认大小的窗口里照样排得下四张，换样子时底下的不跳。
        .gap(4.0);
        let hand_pointer = self.hand_pointer;
        page(
            app,
            vec![
                group(
                    Some(tr!("Theme")),
                    vec![
                        setting(
                            tr!("Mode"),
                            None,
                            self.mode.segmented(Message::ThemeModeSelected),
                        ),
                        named_row(
                            tr!("Color scheme"),
                            column![inset(text(tr!("Color scheme"))), schemes]
                                .gap(12.0)
                                .padding(Edges {
                                    top: 12.0,
                                    bottom: 12.0,
                                    ..Edges::ZERO
                                }),
                        ),
                        setting(
                            tr!("Accent color"),
                            None,
                            self.accents.colors(
                                |(_, color)| *color,
                                |(accent, _)| Message::AccentColorSelected(accent),
                            ),
                        ),
                        setting(
                            tr!("Window transparency"),
                            Some(Note::Hint(tr!(
                                "Shows only when the desktop blurs what is behind windows"
                            ))),
                            window_style_slider(
                                self.transparency.percent(),
                                WindowTransparency::MAX_PERCENT,
                                |page, percent| {
                                    let dragged = WindowTransparency::from_percent(percent)?;
                                    (std::mem::replace(&mut page.transparency, dragged) != dragged)
                                        .then_some(Message::WindowTransparencyChanged(dragged))
                                },
                            ),
                        ),
                        setting(
                            tr!("Rounded corners"),
                            None,
                            window_style_slider(
                                self.roundness.percent(),
                                CornerRoundness::MAX_PERCENT,
                                |page, percent| {
                                    let dragged = CornerRoundness::from_percent(percent)?;
                                    (std::mem::replace(&mut page.roundness, dragged) != dragged)
                                        .then_some(Message::CornerRoundnessChanged(dragged))
                                },
                            ),
                        ),
                        setting(
                            tr!("File icons"),
                            self.icons_note.clone(),
                            self.icons.segmented(Message::FileIconStyleSelected),
                        ),
                    ],
                ),
                group(
                    Some(tr!("Fonts")),
                    vec![
                        setting(
                            tr!("Interface font"),
                            None,
                            self.interface_font.dropdown(|family| {
                                Message::FontSelected(FontRole::Interface, family)
                            }),
                        ),
                        setting(
                            tr!("Monospace font"),
                            Some(Note::Hint(tr!("Code previews and the terminal"))),
                            self.monospace_font.dropdown(|family| {
                                Message::FontSelected(FontRole::Monospace, family)
                            }),
                        ),
                        setting(
                            tr!("Text size"),
                            Some(Note::Hint(tr!("Icons and spacing scale with the text"))),
                            self.text_size.dropdown(Message::TextSizeSelected),
                        ),
                    ],
                ),
                group(Some(tr!("Window controls")), self.title_bar.view()),
                group(
                    None,
                    vec![
                        setting(
                            tr!("Toolbars"),
                            Some(Note::Hint(tr!(
                            "Drag buttons onto the bars at the top and bottom of the main window"
                        ))),
                            button(tr!("Customize Toolbars")).on_press(|app: &mut WindowsApp| {
                                app.send(Message::Toolbar(
                                    crate::app::toolbar::ToolbarMessage::CustomizeRequested,
                                ));
                            }),
                        ),
                        setting(
                            tr!("Sidebar"),
                            None,
                            self.sidebar.segmented(Message::SidebarStyleSelected),
                        ),
                        trailing_setting(
                            tr!("Hand Pointer Over Clickable Items"),
                            Some(Note::Hint(tr!("When off, only links show the hand"))),
                            switch(String::new(), hand_pointer).on_toggle(
                                |app: &mut WindowsApp, _| {
                                    app.send(Message::HandPointerOnControlsToggled);
                                },
                            ),
                        ),
                        trailing_setting(
                            tr!("Animations"),
                            Some(Note::Hint(tr!(
                                "Always off when the system turns animations off"
                            ))),
                            switch(String::new(), self.animations).on_toggle(
                                |app: &mut WindowsApp, _| app.send(Message::AnimationsToggled),
                            ),
                        ),
                    ],
                ),
            ],
        )
    }
}

/// 拖着时所有窗口跟着变，松手才存。`drag` 把拖到的百分之几记在页面上，变了才交出要发的消息。
fn window_style_slider(
    percent: u8,
    max: u8,
    drag: fn(&mut AppearancePage, u8) -> Option<Message>,
) -> Element<WindowsApp> {
    let slider = slider(0.0..=f64::from(max), f64::from(percent))
        .on_change(move |app: &mut WindowsApp, dragged| {
            let mut changed = None;
            app.adjust(|page| {
                if let Page::Appearance(page) = page {
                    changed = drag(page, dragged.round() as u8);
                }
            });
            if let Some(changed) = changed {
                app.send(changed);
            }
        })
        .on_release(|app: &mut WindowsApp| app.send(Message::WindowStyleSettled));
    let percent = container(text(format!("{percent}%")).tone(Tone::Muted))
        .align_x(Align::End)
        .width(PERCENT_WIDTH);
    field_line(slider.into(), vec![percent.into()])
}

/// 一套配色：缩略图和名字，点了换上。
/// 一张配色：缩略图、名字（选着的名字亮一档，右上角有勾）。
fn scheme_card(app: &WindowsApp, scheme: &SchemeCard) -> Element<WindowsApp> {
    let mut name = vec![text(scheme.name.clone())
        .size(TextSize::Caption)
        .tone(match scheme.selected {
            true => Tone::Text,
            false => Tone::Muted,
        })
        .into()];
    if let Some(note) = &scheme.note {
        name.push(
            text(note.clone())
                .size(TextSize::Caption)
                .tone(Tone::Faint)
                .into(),
        );
    }
    let preset = scheme.preset;
    let content = column![
        app.thumbnail(&scheme.thumbnail, THUMBNAIL),
        column(name).gap(2.0).align(Align::Center)
    ]
    .gap(8.0)
    .align(Align::Center);
    option_card(content, scheme.selected)
        .padding(CARD_PADDING)
        .on_press(move |app: &mut WindowsApp| {
            app.send(Message::ColorSchemePresetSelected(preset));
        })
        .into()
}

fn window_control(kind: WindowControlKind) -> Element<WindowsApp> {
    let symbol = match kind {
        WindowControlKind::Minimize => Icon::Minimize,
        WindowControlKind::MaximizeRestore => Icon::Maximize,
        WindowControlKind::Close => Icon::Close,
    };
    let dot = container(icon(symbol).size(CONTROL_ICON))
        .align_x(Align::Center)
        .align_y(Align::Center)
        .width(CONTROL)
        .height(CONTROL)
        .background(Tone::AccentSoft)
        .corner(Corner::Round);
    Element::from(dot).key(kind.config_value())
}

/// 字体：系统默认，加上装了的（等宽只列等宽的）。
fn font_choices(browser: &FileBrowser, role: FontRole, chosen: &str) -> Choices<String> {
    let mut families = vec![String::new()];
    if let InstalledFontList::Read(fonts) = &browser.installed_fonts {
        let installed = match role {
            FontRole::Interface => &fonts.families,
            FontRole::Monospace => &fonts.monospace,
        };
        families.extend(installed.iter().cloned());
    }
    Choices::new(
        families,
        |family| match family.is_empty() {
            true => tr!("System default"),
            false => family.clone(),
        },
        &chosen.to_owned(),
    )
}

/// 96×64 的迷你窗口：左边侧栏（选中条 + 两行字），右边内容（标题、一行次要文字、一张卡片和强调色按钮）。
/// 颜色、圆角就是换上这套配色后真正的样子。
fn thumbnail_svg(roles: &UiColorRoles, roundness: CornerRoundness) -> String {
    let corner = |radius: f32| radius * roundness.amount();
    let hex = |color| bennu_theme::hex_color(color);
    format!(
        concat!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 96 64\">",
            "<defs><clipPath id=\"window\"><rect width=\"96\" height=\"64\" rx=\"{window}\"/></clipPath></defs>",
            "<g clip-path=\"url(#window)\">",
            "<rect width=\"96\" height=\"64\" fill=\"{background}\"/>",
            "<rect width=\"30\" height=\"64\" fill=\"{sidebar}\"/>",
            "<rect x=\"4\" y=\"9\" width=\"22\" height=\"8\" rx=\"{control}\" fill=\"{selection}\"/>",
            "<rect x=\"7\" y=\"12\" width=\"12\" height=\"2\" rx=\"1\" fill=\"{text}\"/>",
            "<rect x=\"7\" y=\"23\" width=\"14\" height=\"2\" rx=\"1\" fill=\"{muted}\"/>",
            "<rect x=\"7\" y=\"31\" width=\"10\" height=\"2\" rx=\"1\" fill=\"{muted}\"/>",
            "<rect x=\"38\" y=\"10\" width=\"34\" height=\"3\" rx=\"1.5\" fill=\"{text}\"/>",
            "<rect x=\"38\" y=\"18\" width=\"24\" height=\"2\" rx=\"1\" fill=\"{muted}\"/>",
            "<rect x=\"38\" y=\"28\" width=\"50\" height=\"26\" rx=\"{panel}\" fill=\"{card}\"/>",
            "<rect x=\"43\" y=\"34\" width=\"22\" height=\"2\" rx=\"1\" fill=\"{text}\"/>",
            "<rect x=\"43\" y=\"40\" width=\"16\" height=\"2\" rx=\"1\" fill=\"{muted}\"/>",
            "<rect x=\"68\" y=\"42\" width=\"16\" height=\"8\" rx=\"{control}\" fill=\"{accent}\"/>",
            // 浅色的缩略图放在白纸上要一圈细边才看得出边在哪；深色纸上这圈几乎看不见，不碍事。
            "</g><rect x=\".5\" y=\".5\" width=\"95\" height=\"63\" rx=\"{edge}\" fill=\"none\" stroke=\"#000\" stroke-opacity=\".12\"/>",
            "</svg>"
        ),
        background = hex(roles.background),
        sidebar = hex(roles.surface_dim),
        selection = hex(roles.surface_container_highest),
        text = hex(roles.on_surface),
        muted = hex(roles.on_surface_variant),
        card = hex(roles.surface_container),
        accent = hex(roles.primary),
        window = corner(9.0),
        edge = corner(8.5),
        panel = corner(5.0),
        control = corner(4.0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config;

    #[test]
    fn thumbnails_are_painted_with_the_colors_the_scheme_really_uses() {
        let (browser, _) = FileBrowser::new(config::default_user_config());
        let roles = browser.color_scheme_roles(ColorSchemePreset::Nord, AccentColor::Scheme);
        let svg = thumbnail_svg(&roles, CornerRoundness::default());
        for role in [
            roles.background,
            roles.surface_dim,
            roles.surface_container,
            roles.primary,
            roles.on_surface,
        ] {
            assert!(svg.contains(&format!("fill=\"{}\"", bennu_theme::hex_color(role))));
        }
    }

    /// 拖完发给主窗口的「放到哪」。
    fn placed(
        message: Message,
    ) -> (
        WindowControlKind,
        WindowControlSide,
        Option<WindowControlKind>,
    ) {
        match message {
            Message::WindowControlPlaced { kind, side, before } => (kind, side, before),
            other => panic!("拖完只发放到哪，发了 {other:?}"),
        }
    }

    #[test]
    fn dragging_a_button_tells_the_main_window_where_it_lands_among_the_shown_ones() {
        let mut config = WindowControlsConfig::default();
        config.set_visibility(
            WindowControlKind::Minimize,
            crate::model::WindowControlVisibility::Hidden,
        );
        let mut bar = TitleBar::of(&config);
        assert_eq!(
            bar.right,
            [WindowControlKind::MaximizeRestore, WindowControlKind::Close],
            "藏着的最小化不在预览里"
        );
        // 关闭拖到最大化前面：排在落点后面那个看得见的（最大化）前面。
        let slot = |end, index| BarSlot { end, index };
        assert_eq!(
            placed(bar.moved(slot(BarEnd::End, 1), slot(BarEnd::End, 0))),
            (
                WindowControlKind::Close,
                WindowControlSide::Right,
                Some(WindowControlKind::MaximizeRestore)
            )
        );
        // 再拖过中间到左边：左边空着，排最后。
        assert_eq!(
            placed(bar.moved(slot(BarEnd::End, 0), slot(BarEnd::Start, 0))),
            (WindowControlKind::Close, WindowControlSide::Left, None)
        );
        assert_eq!(bar.left, [WindowControlKind::Close]);
        assert_eq!(bar.right, [WindowControlKind::MaximizeRestore]);
    }

    #[test]
    fn what_the_preview_sends_lands_the_config_where_the_preview_shows_it() {
        let mut config = WindowControlsConfig::default();
        let mut bar = TitleBar::of(&config);
        let slot = |end, index| BarSlot { end, index };
        for (from, to) in [
            (slot(BarEnd::End, 2), slot(BarEnd::Start, 0)),
            (slot(BarEnd::End, 1), slot(BarEnd::Start, 0)),
            (slot(BarEnd::End, 0), slot(BarEnd::Start, 1)),
        ] {
            let (kind, side, before) = placed(bar.moved(from, to));
            assert!(config.place(kind, side, before));
            let shown = TitleBar::of(&config);
            assert_eq!(
                (shown.left, shown.right),
                (bar.left.clone(), bar.right.clone())
            );
        }
        assert_eq!(
            bar.left,
            [
                WindowControlKind::MaximizeRestore,
                WindowControlKind::Minimize,
                WindowControlKind::Close,
            ]
        );
    }
}
