//! 「搜索」：超级输入框打开时的模式，多栏视图里怎么打开找到的文件。

use tondo_ui::Element;

use super::chrome::page;
use crate::app::FileBrowser;
use crate::model::Message;
use crate::shortcuts::ShortcutAction;
use crate::super_box::{BoxMode, FoundInColumns};
use crate::tondo_windows::app::WindowsApp;
use crate::tondo_windows::page::{group, setting, Choices, Note};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SearchPage {
    mode: Choices<BoxMode>,
    /// 打开超级输入框的键（没绑键时没有）。
    key: Option<String>,
    found_in_columns: Choices<FoundInColumns>,
}

impl SearchPage {
    pub(super) fn of(browser: &FileBrowser) -> Self {
        let config = browser.user_config();
        Self {
            mode: Choices::new(
                BoxMode::DEFAULT_CHOICES,
                |mode| mode.label(),
                &config.super_box_mode,
            ),
            key: browser
                .keymap()
                .keys(ShortcutAction::OpenSuperBox)
                .first()
                .map(|key| key.display_label()),
            found_in_columns: Choices::new(
                FoundInColumns::ALL,
                |found| found.label(),
                &config.super_box_found_in_columns,
            ),
        }
    }

    pub(super) fn view(&self, app: &WindowsApp) -> Element<WindowsApp> {
        let hint = match &self.key {
            Some(key) => tr!(
                "%1 opens the super box; Shift+Tab switches the mode while it is open.",
                key
            ),
            None => tr!("Shift+Tab switches the mode while the super box is open."),
        };
        page(
            app,
            vec![group(
                Some(tr!("Super Box")),
                vec![
                    setting(
                        tr!("Super Box Opens In"),
                        Some(Note::Hint(hint)),
                        self.mode.dropdown(Message::SuperBoxDefaultModeSelected),
                    ),
                    setting(
                        tr!("Opening a Found File in Columns View"),
                        Some(Note::Hint(tr!(
                            "Other views always open its folder and select it."
                        ))),
                        self.found_in_columns
                            .dropdown(Message::SuperBoxFoundInColumnsSelected),
                    ),
                ],
            )],
        )
    }
}
