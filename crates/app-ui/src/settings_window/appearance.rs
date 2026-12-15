//! 「外观」：深浅、配色、文件图标、字体、窗口按钮、工具栏、侧栏、指针。

use bennu_theme::file_icons::FileIconStyle;
use bennu_theme::icons::IconSymbol;
use bennu_theme::typography::{DEFAULT_TEXT_SIZE, TEXT_SIZE_CHOICES};
use bennu_theme::window_controls::SidebarStyle;
use bennu_theme::{ColorSchemePreset, ThemeMode, UiColorRoles};
use tondo_ui::{
    button, column, icon_button, item, row, switch, text, wrap, Align, Corner, Element, TextSize,
    Tone,
};

use super::app::SettingsApp;
use super::page::{group, inset, page, setting, Choices, Note};
use crate::app::font_settings::{FontRole, InstalledFontList};
use crate::app::FileBrowser;
use crate::model::{Message, WindowControlKind, WindowControlMoveDirection, WindowControlSide};

/// 配色缩略图多大（逻辑像素）：一个迷你窗口。
const THUMBNAIL: (f32, f32) = (96.0, 64.0);

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AppearancePage {
    mode: Choices<ThemeMode>,
    schemes: Vec<SchemeCard>,
    icons: Choices<FileIconStyle>,
    interface_font: Choices<String>,
    monospace_font: Choices<String>,
    text_size: Choices<u16>,
    controls: Vec<ControlRow>,
    sidebar: Choices<SidebarStyle>,
    hand_pointer: bool,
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

/// 一个窗口按钮：放哪边、显不显示（关闭一直显示）、在同一边里能不能往前后挪。
#[derive(Clone, Debug, PartialEq)]
struct ControlRow {
    kind: WindowControlKind,
    side: Choices<WindowControlSide>,
    visible: Option<bool>,
    earlier: bool,
    later: bool,
}

impl AppearancePage {
    pub(super) fn of(browser: &FileBrowser) -> Self {
        let config = browser.user_config();
        let schemes = ColorSchemePreset::ALL
            .into_iter()
            .map(|preset| SchemeCard {
                preset,
                name: preset.display_label(),
                thumbnail: thumbnail_svg(&browser.color_scheme_roles(preset)),
                selected: preset == config.color_scheme,
                note: (preset == ColorSchemePreset::Matugen && !browser.matugen_colors_available())
                    .then(|| tr!("Not generated yet")),
            })
            .collect();
        let mut controls = Vec::new();
        for side in WindowControlSide::ALL {
            let placements: Vec<_> = config.window_controls.placements_on(side).collect();
            let last = placements.len().saturating_sub(1);
            controls.extend(
                placements
                    .into_iter()
                    .enumerate()
                    .map(|(index, placement)| {
                        let kind = placement.kind();
                        ControlRow {
                            kind,
                            side: Choices::new(
                                WindowControlSide::ALL,
                                |side| side.label(),
                                &placement.side(),
                            ),
                            visible: (kind != WindowControlKind::Close)
                                .then(|| placement.visibility().is_visible()),
                            earlier: index > 0,
                            later: index < last,
                        }
                    }),
            );
        }
        Self {
            mode: Choices::new(ThemeMode::ALL, |mode| mode.label(), &config.theme_mode),
            schemes,
            icons: Choices::new(
                FileIconStyle::ALL,
                |style| style.label(),
                &config.file_icon_style,
            ),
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
            controls,
            sidebar: Choices::new(
                SidebarStyle::ALL,
                |style| style.label(),
                &config.sidebar_style,
            ),
            hand_pointer: config.hand_pointer_on_controls,
        }
    }

    pub(super) fn schemes(&self) -> &[SchemeCard] {
        &self.schemes
    }

    pub(super) fn view(&self, app: &SettingsApp) -> Element<SettingsApp> {
        let schemes = wrap(
            self.schemes
                .iter()
                .map(|scheme| scheme_card(app, scheme))
                .collect(),
        )
        .gap(10.0)
        .line_gap(12.0);
        let mut controls: Vec<Element<SettingsApp>> = self
            .controls
            .iter()
            .map(|control| control_row(app, control))
            .collect();
        controls.push(setting(
            String::new(),
            None,
            button(tr!("Restore defaults"))
                .on_press(|app: &mut SettingsApp| app.send(Message::WindowControlsReset)),
        ));
        let hand_pointer = self.hand_pointer;
        page(vec![
            group(
                Some(tr!("Theme")),
                vec![
                    setting(
                        tr!("Mode"),
                        None,
                        self.mode.segmented(Message::ThemeModeSelected),
                    ),
                    // 卡片的内边距和行的缩进一样：缩略图和上下的字对齐，选中的底和悬停的底一样宽。
                    column![inset(text(tr!("Color scheme"))), schemes]
                        .gap(12.0)
                        .padding(tondo_ui::Edges {
                            top: 12.0,
                            bottom: 12.0,
                            ..tondo_ui::Edges::ZERO
                        })
                        .into(),
                    setting(
                        tr!("File icons"),
                        None,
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
                        self.interface_font
                            .dropdown(|family| Message::FontSelected(FontRole::Interface, family)),
                    ),
                    setting(
                        tr!("Monospace font"),
                        Some(Note::Hint(tr!("Code previews and the terminal"))),
                        self.monospace_font
                            .dropdown(|family| Message::FontSelected(FontRole::Monospace, family)),
                    ),
                    setting(
                        tr!("Text size"),
                        Some(Note::Hint(tr!("Icons and spacing scale with the text"))),
                        self.text_size.dropdown(Message::TextSizeSelected),
                    ),
                ],
            ),
            group(Some(tr!("Window controls")), controls),
            group(
                None,
                vec![
                    setting(
                        tr!("Toolbars"),
                        Some(Note::Hint(tr!(
                            "Drag buttons onto the bars at the top and bottom of the main window"
                        ))),
                        button(tr!("Customize Toolbars")).on_press(|app: &mut SettingsApp| {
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
                    setting(
                        tr!("Hand Pointer Over Clickable Items"),
                        Some(Note::Hint(tr!("When off, only links show the hand"))),
                        switch(String::new(), hand_pointer).on_toggle(
                            |app: &mut SettingsApp, _| {
                                app.send(Message::HandPointerOnControlsToggled);
                            },
                        ),
                    ),
                ],
            ),
        ])
    }
}

/// 一套配色：缩略图和名字，点了换上。
fn scheme_card(app: &SettingsApp, scheme: &SchemeCard) -> Element<SettingsApp> {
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
    // 选中的那一套垫一块亮一档的灰，和分类栏的选中一样。
    let card = tondo_ui::container(
        column![
            app.thumbnail(&scheme.thumbnail, THUMBNAIL),
            column(name).gap(2.0).align(Align::Center)
        ]
        .gap(8.0)
        .align(Align::Center),
    )
    .padding(12)
    .corner(Corner::Panel);
    let card = match scheme.selected {
        true => card.background(Tone::High),
        false => card,
    };
    item(card)
        .on_press(move |app: &mut SettingsApp| {
            app.send(Message::ColorSchemePresetSelected(preset));
        })
        .into()
}

/// 一个窗口按钮一行：名字，右边前后挪的两个箭头、显示开关、放哪边。同一边的头尾那个箭头点不了。
fn control_row(app: &SettingsApp, control: &ControlRow) -> Element<SettingsApp> {
    let kind = control.kind;
    let arrow = |symbol: IconSymbol, direction: WindowControlMoveDirection, enabled: bool| {
        let button = icon_button(app.symbol(symbol));
        let button = match enabled {
            true => button.on_press(move |app: &mut SettingsApp| {
                app.send(Message::WindowControlMoveRequested(kind, direction));
            }),
            false => button,
        };
        Element::from(button)
    };
    let mut parts: Vec<Element<SettingsApp>> = vec![
        arrow(
            IconSymbol::ArrowUp,
            WindowControlMoveDirection::Up,
            control.earlier,
        ),
        arrow(
            IconSymbol::ArrowDown,
            WindowControlMoveDirection::Down,
            control.later,
        ),
    ];
    // 关闭按钮总在：画一个开着、点不了的开关，和上面几行对齐。
    parts.push(
        match control.visible {
            Some(visible) => {
                switch(String::new(), visible).on_toggle(move |app: &mut SettingsApp, _| {
                    app.send(Message::WindowControlVisibilityToggled(kind));
                })
            }
            None => switch(String::new(), true),
        }
        .into(),
    );
    parts.push(
        control
            .side
            .segmented(move |side| Message::WindowControlSideSelected(kind, side)),
    );
    setting(kind.label(), None, row(parts).gap(8.0).align(Align::Center))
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
/// 颜色就是换上这套配色后真正的颜色。
fn thumbnail_svg(roles: &UiColorRoles) -> String {
    let hex = |color| bennu_theme::hex_color(color);
    format!(
        concat!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 96 64\">",
            "<defs><clipPath id=\"window\"><rect width=\"96\" height=\"64\" rx=\"9\"/></clipPath></defs>",
            "<g clip-path=\"url(#window)\">",
            "<rect width=\"96\" height=\"64\" fill=\"{background}\"/>",
            "<rect width=\"30\" height=\"64\" fill=\"{sidebar}\"/>",
            "<rect x=\"4\" y=\"9\" width=\"22\" height=\"8\" rx=\"4\" fill=\"{selection}\"/>",
            "<rect x=\"7\" y=\"12\" width=\"12\" height=\"2\" rx=\"1\" fill=\"{text}\"/>",
            "<rect x=\"7\" y=\"23\" width=\"14\" height=\"2\" rx=\"1\" fill=\"{muted}\"/>",
            "<rect x=\"7\" y=\"31\" width=\"10\" height=\"2\" rx=\"1\" fill=\"{muted}\"/>",
            "<rect x=\"38\" y=\"10\" width=\"34\" height=\"3\" rx=\"1.5\" fill=\"{text}\"/>",
            "<rect x=\"38\" y=\"18\" width=\"24\" height=\"2\" rx=\"1\" fill=\"{muted}\"/>",
            "<rect x=\"38\" y=\"28\" width=\"50\" height=\"26\" rx=\"5\" fill=\"{card}\"/>",
            "<rect x=\"43\" y=\"34\" width=\"22\" height=\"2\" rx=\"1\" fill=\"{text}\"/>",
            "<rect x=\"43\" y=\"40\" width=\"16\" height=\"2\" rx=\"1\" fill=\"{muted}\"/>",
            "<rect x=\"68\" y=\"42\" width=\"16\" height=\"8\" rx=\"4\" fill=\"{accent}\"/>",
            // 浅色的缩略图放在白纸上要一圈细边才看得出边在哪；深色纸上这圈几乎看不见，不碍事。
            "</g><rect x=\".5\" y=\".5\" width=\"95\" height=\"63\" rx=\"8.5\" fill=\"none\" stroke=\"#000\" stroke-opacity=\".12\"/>",
            "</svg>"
        ),
        background = hex(roles.background),
        sidebar = hex(roles.surface_dim),
        selection = hex(roles.surface_container_highest),
        text = hex(roles.on_surface),
        muted = hex(roles.on_surface_variant),
        card = hex(roles.surface_container),
        accent = hex(roles.primary),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config;

    #[test]
    fn thumbnails_are_painted_with_the_colors_the_scheme_really_uses() {
        let (browser, _) = FileBrowser::new(config::default_user_config());
        let roles = browser.color_scheme_roles(ColorSchemePreset::Nord);
        let svg = thumbnail_svg(&roles);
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

    #[test]
    fn default_rows_use_two_toggles_and_an_always_visible_close_control() {
        let (browser, _) = FileBrowser::new(config::default_user_config());
        let page = AppearancePage::of(&browser);
        let visible: Vec<Option<bool>> = page.controls.iter().map(|row| row.visible).collect();
        assert_eq!(visible, [Some(true), Some(true), None]);
    }
}
