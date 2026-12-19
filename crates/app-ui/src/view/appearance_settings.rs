//! 设置「外观」分类页：主题、字体、窗口按钮、侧栏和指针。

use iced::Element;

use crate::app::FileBrowser;
use crate::model::Message;
use bennu_theme::controls::SegmentedChoice;
use bennu_theme::file_icons::FileIconStyle;
use bennu_theme::window_controls::SidebarStyle;
use bennu_theme::ThemeMode;

use super::color_scheme_picker::color_scheme_row;
use super::font_settings::font_settings_group;
use super::settings_group::{
    choice_row, navigation_row, settings_card, settings_group, switch_row, RowNote, SettingsRow,
};
use super::window_control_settings::window_control_rows;

pub(super) fn appearance_settings_sections(browser: &FileBrowser) -> Vec<Element<'_, Message>> {
    vec![
        settings_group(
            tr!("Theme"),
            None,
            vec![
                theme_mode_row(browser),
                color_scheme_row(browser),
                file_icon_style_row(browser),
            ],
        ),
        font_settings_group(browser),
        settings_group(tr!("Window controls"), None, window_control_rows(browser)),
        settings_card(vec![
            // 怎么摆在主窗口里直接拖着改，这里只是个入口。
            navigation_row(
                tr!("Toolbars"),
                Some(RowNote::Hint(tr!(
                    "Drag buttons onto the bars at the top and bottom of the main window"
                ))),
                Message::Toolbar(crate::app::toolbar::ToolbarMessage::CustomizeRequested),
            ),
            sidebar_style_row(browser),
            switch_row(
                tr!("Hand Pointer Over Clickable Items"),
                Some(RowNote::Hint(tr!("When off, only links show the hand"))),
                browser.user_config().hand_pointer_on_controls,
                Message::HandPointerOnControlsToggled,
            ),
        ]),
    ]
}

fn theme_mode_row(browser: &FileBrowser) -> SettingsRow<'static> {
    let selected = browser.user_config().theme_mode;
    let choices = ThemeMode::ALL
        .into_iter()
        .map(|mode| SegmentedChoice {
            label: mode.label(),
            selected: mode == selected,
            message: Some(Message::ThemeModeSelected(mode)),
            tooltip: None,
        })
        .collect();
    choice_row(tr!("Mode"), None, choices)
}

/// 文件、文件夹图标：彩色的，或者原来跟文字同色的线条图标（不喜欢花哨的可以换回去）。
fn file_icon_style_row(browser: &FileBrowser) -> SettingsRow<'static> {
    let selected = browser.user_config().file_icon_style;
    let choices = FileIconStyle::ALL
        .into_iter()
        .map(|style| SegmentedChoice {
            label: style.label(),
            selected: style == selected,
            message: Some(Message::FileIconStyleSelected(style)),
            tooltip: None,
        })
        .collect();
    choice_row(tr!("File icons"), None, choices)
}

fn sidebar_style_row(browser: &FileBrowser) -> SettingsRow<'static> {
    let selected = browser.user_config().sidebar_style;
    let choices = SidebarStyle::ALL
        .into_iter()
        .map(|style| SegmentedChoice {
            label: style.label(),
            selected: style == selected,
            message: Some(Message::SidebarStyleSelected(style)),
            tooltip: None,
        })
        .collect();
    choice_row(tr!("Sidebar"), None, choices)
}
