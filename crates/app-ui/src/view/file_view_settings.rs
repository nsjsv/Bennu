//! 设置「视图」分类页：文件列表显示什么、多栏视图怎么排。

use std::fmt;

use iced::Element;

use crate::app::FileBrowser;
use crate::config::ColumnWidthAdjustMode;
use crate::model::Message;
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
    ]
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
