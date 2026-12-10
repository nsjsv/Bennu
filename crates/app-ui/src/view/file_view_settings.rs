//! 设置「视图」分类页：文件列表显示什么、多栏视图怎么排。

use std::fmt;

use iced::Element;

use crate::app::FileBrowser;
use crate::config::{BlankDoubleClick, ColumnWidthAdjustMode};
use crate::model::Message;
use crate::shortcuts::{ShortcutAction, ShortcutTarget};
use bennu_theme::controls::dropdown;

use super::settings_group::{dropdown_row, settings_group, switch_row, SettingsRow};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct VisibleColumnCountPickOption(usize);

impl fmt::Display for VisibleColumnCountPickOption {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&tr!("%1 columns", self.0))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ColumnWidthAdjustModePickOption(ColumnWidthAdjustMode);

impl fmt::Display for ColumnWidthAdjustModePickOption {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&match self.0 {
            ColumnWidthAdjustMode::Uniform => tr!("All columns together"),
            ColumnWidthAdjustMode::PerColumn => tr!("Per column"),
        })
    }
}

/// 下拉里的一项；名字随动作文件、界面语言变，建选项时取好。
#[derive(Debug, Clone, PartialEq)]
struct BlankDoubleClickPickOption {
    choice: BlankDoubleClick,
    label: String,
}

impl fmt::Display for BlankDoubleClickPickOption {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.label)
    }
}

pub(super) fn file_view_settings_sections(browser: &FileBrowser) -> Vec<Element<'_, Message>> {
    vec![
        settings_group(
            tr!("File display"),
            None,
            vec![
                switch_row(
                    tr!("Show Hidden Files"),
                    None,
                    browser.options.include_hidden,
                    Message::ShowHiddenFilesToggled,
                ),
                switch_row(
                    tr!("Show Recursive Folder Size In List View"),
                    None,
                    browser
                        .user_config()
                        .list_directory_size_display_mode
                        .uses_recursive_total_size(),
                    Message::ListDirectorySizeDisplayModeToggled,
                ),
            ],
        ),
        settings_group(
            tr!("Columns view"),
            None,
            vec![
                column_width_adjust_mode_row(browser),
                visible_column_count_row(browser),
            ],
        ),
        settings_group(tr!("Mouse"), None, vec![blank_double_click_row(browser)]),
    ]
}

/// 不做事、能挑的内置命令（按快捷键设置里的顺序）、动作文件夹里的动作。
fn blank_double_click_row(browser: &FileBrowser) -> SettingsRow<'static> {
    let pick_option = |choice: BlankDoubleClick| {
        let label = match &choice {
            BlankDoubleClick::Nothing => tr!("Do nothing"),
            BlankDoubleClick::Run(target) => browser.shortcut_target_label(target),
        };
        BlankDoubleClickPickOption { choice, label }
    };
    let commands = ShortcutAction::all()
        .iter()
        .copied()
        .filter(|action| BlankDoubleClick::offers(*action))
        .map(|action| BlankDoubleClick::Run(action.into()));
    let actions = browser
        .action_library
        .shortcut_targets()
        .map(|(id, _)| BlankDoubleClick::Run(ShortcutTarget::Action(id)));
    let options = std::iter::once(BlankDoubleClick::Nothing)
        .chain(commands)
        .chain(actions)
        .map(pick_option)
        .collect::<Vec<_>>();
    let selected = pick_option(browser.user_config().blank_double_click.clone());
    dropdown_row(
        tr!("Double-click on blank area"),
        None,
        dropdown(options, Some(selected), |picked| {
            Message::BlankDoubleClickSelected(picked.choice)
        }),
    )
}

fn column_width_adjust_mode_row(browser: &FileBrowser) -> SettingsRow<'static> {
    let options = [
        ColumnWidthAdjustMode::PerColumn,
        ColumnWidthAdjustMode::Uniform,
    ]
    .map(ColumnWidthAdjustModePickOption);
    dropdown_row(
        tr!("Column width"),
        None,
        dropdown(
            options,
            Some(ColumnWidthAdjustModePickOption(
                browser.user_config().column_width_adjust_mode,
            )),
            |selected| Message::ColumnWidthAdjustModeSelected(selected.0),
        ),
    )
}

fn visible_column_count_row(browser: &FileBrowser) -> SettingsRow<'static> {
    let options = [3, 4, 5].map(VisibleColumnCountPickOption);
    dropdown_row(
        tr!("Visible columns"),
        None,
        dropdown(
            options,
            Some(VisibleColumnCountPickOption(
                browser.user_config().visible_column_count,
            )),
            |selected| Message::VisibleColumnCountSelected(selected.0),
        ),
    )
}
