use iced::widget::Button;
use iced::{window, Element};

use crate::app::FileBrowser;
use crate::floating_surface::{
    modal_floating_surface, FloatingArea, FloatingContent, FloatingPlacement,
};
use crate::model::{IndexPower, Message, SettingsCategory, SettingsSubpage};
use bennu_theme::icons::IconSymbol;

use super::about_settings::about_settings_sections;
use super::appearance_settings::appearance_settings_sections;
use super::application_logs::application_logs_sections;
use super::auxiliary_window_layout::{
    auxiliary_sidebar_button, auxiliary_sidebar_list, AUXILIARY_SIDEBAR_WIDTH,
};
use super::context_menu_settings::context_menu_settings_section;
use super::file_view_settings::file_view_settings_sections;
use super::general_settings::general_settings_sections;
use super::index_settings::{index_settings_sections, turn_off_index_dialog};
use super::preview_settings::preview_settings_sections;
use super::search_settings::search_settings_sections;
use super::settings_group::{custom_row, settings_card, settings_group, settings_page};
use super::shortcut_settings::shortcut_settings_sections;
use super::transfer_settings::{favorite_devices_group, transfer_receive_rows};
use super::window_chrome::window_shell;
use super::IconTone;
use bennu_preview::window_shell::{split_window, HeaderBar, SplitPane};
use bennu_theme::controls::icon_button;

/// 顶栏里图标按钮的图标尺寸。
const HEADER_ICON_SIZE: f32 = 14.0;

pub(crate) fn view_settings_window(
    browser: &FileBrowser,
    window: window::Id,
) -> Element<'_, Message> {
    let shell = window_shell(browser, window);
    let selected = browser.selected_settings_category;
    let sidebar = SplitPane {
        header: HeaderBar::new().title(tr!("Settings")),
        body: auxiliary_sidebar_list(
            SettingsCategory::ALL
                .into_iter()
                .map(|category| settings_category_button(category, selected).into())
                .collect(),
        ),
    };
    let content = SplitPane {
        header: settings_content_header(browser),
        body: settings_category_detail(browser),
    };
    let window = split_window(sidebar, content, AUXILIARY_SIDEBAR_WIDTH, &shell);
    if browser.search_service.power != IndexPower::ConfirmingTurnOff {
        return window;
    }
    modal_floating_surface(
        window,
        vec![FloatingContent {
            element: turn_off_index_dialog(),
            placement: FloatingPlacement::Center,
            captures_pointer: true,
        }],
        FloatingArea {
            top: 0.0,
            bottom: 0.0,
        },
    )
}

/// 内容顶栏：标题是当前分类；二级页左边放后退，回上一级的入口和标题在同一条上。
fn settings_content_header(browser: &FileBrowser) -> HeaderBar<'static, Message> {
    match &browser.settings_subpage {
        Some(SettingsSubpage::Logs) => HeaderBar::new().title(tr!("Logs")).start(
            icon_button(super::themed_icon(
                IconSymbol::ArrowLeft,
                IconTone::Normal,
                HEADER_ICON_SIZE,
            ))
            .on_press(Message::SettingsSubpageClosed),
        ),
        Some(SettingsSubpage::ActionEditor(editor)) => {
            super::action_editor::action_editor_header(editor)
        }
        None => HeaderBar::new().title(browser.selected_settings_category.label()),
    }
}

fn settings_category_button(
    category: SettingsCategory,
    selected: SettingsCategory,
) -> Button<'static, Message> {
    auxiliary_sidebar_button(
        category.icon(),
        category.label(),
        category == selected,
        Message::SettingsCategorySelected(category),
    )
}

fn settings_category_detail(browser: &FileBrowser) -> Element<'_, Message> {
    match (
        browser.selected_settings_category,
        &browser.settings_subpage,
    ) {
        (SettingsCategory::About, Some(SettingsSubpage::Logs)) => {
            settings_page(application_logs_sections(browser))
        }
        (SettingsCategory::Actions, Some(SettingsSubpage::ActionEditor(editor))) => {
            super::action_editor::action_editor_page(browser, editor)
        }
        (SettingsCategory::General, _) => settings_page(general_settings_sections(browser)),
        (SettingsCategory::Appearance, _) => settings_page(appearance_settings_sections(browser)),
        (SettingsCategory::View, _) => settings_page(file_view_settings_sections(browser)),
        (SettingsCategory::Preview, _) => settings_page(preview_settings_sections(browser)),
        (SettingsCategory::ContextMenu, _) => settings_page(vec![settings_card(vec![custom_row(
            context_menu_settings_section(browser),
        )])]),
        (SettingsCategory::Actions, _) => {
            settings_page(super::action_settings::action_settings_sections(browser))
        }
        (SettingsCategory::Search, _) => settings_page(search_settings_sections(browser)),
        (SettingsCategory::Index, _) => settings_page(index_settings_sections(browser)),
        (SettingsCategory::Transfer, _) => settings_page(vec![
            settings_group(tr!("Receive"), None, transfer_receive_rows(browser)),
            favorite_devices_group(browser),
        ]),
        (SettingsCategory::Shortcuts, _) => settings_page(shortcut_settings_sections(browser)),
        (SettingsCategory::About, _) => settings_page(about_settings_sections(browser)),
    }
}
