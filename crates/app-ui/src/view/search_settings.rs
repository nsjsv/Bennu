use std::fmt;

use iced::Element;

use crate::app::FileBrowser;
use crate::model::Message;
use crate::shortcuts::ShortcutAction;
use crate::super_box::{BoxMode, FoundInColumns};
use bennu_theme::controls::{dropdown, SegmentedChoice};

use super::settings_group::{choice_row, dropdown_row, settings_group, RowNote, SettingsRow};

pub(super) fn search_settings_sections(browser: &FileBrowser) -> Vec<Element<'_, Message>> {
    vec![settings_group(
        tr!("Super Box"),
        None,
        super_box_rows(browser),
    )]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FoundInColumnsPickOption(FoundInColumns);

impl fmt::Display for FoundInColumnsPickOption {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0.label())
    }
}

/// 超级输入框打开时的模式（打开后 Shift+Tab 照样能切），以及多栏视图里怎么打开找到的文件。
fn super_box_rows(browser: &FileBrowser) -> Vec<SettingsRow<'static>> {
    let selected = browser.user_config().super_box_mode;
    let choices = BoxMode::DEFAULT_CHOICES
        .into_iter()
        .map(|mode| SegmentedChoice {
            label: mode.label(),
            selected: mode == selected,
            message: Some(Message::SuperBoxDefaultModeSelected(mode)),
            tooltip: None,
        })
        .collect();
    let key = browser
        .keymap()
        .keys(ShortcutAction::OpenSuperBox)
        .first()
        .map(|key| key.display_label());
    let hint = match key {
        Some(key) => tr!(
            "%1 opens the super box; Shift+Tab switches the mode while it is open.",
            key
        ),
        None => tr!("Shift+Tab switches the mode while the super box is open."),
    };
    vec![
        choice_row(
            tr!("Super Box Opens In"),
            Some(RowNote::Hint(hint)),
            choices,
        ),
        dropdown_row(
            tr!("Opening a Found File in Columns View"),
            Some(RowNote::Hint(tr!(
                "Other views always open its folder and select it."
            ))),
            dropdown(
                FoundInColumns::ALL.map(FoundInColumnsPickOption),
                Some(FoundInColumnsPickOption(
                    browser.user_config().super_box_found_in_columns,
                )),
                |selected| Message::SuperBoxFoundInColumnsSelected(selected.0),
            ),
        ),
    ]
}
