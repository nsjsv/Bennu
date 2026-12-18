use crate::task::Task;

use super::FileBrowser;
use crate::model::{ContextMenuSettingsPage, FileAreaMenuItem, Message, SettingsReset};

impl FileBrowser {
    pub(super) fn select_context_menu_settings_page(
        &mut self,
        page: ContextMenuSettingsPage,
    ) -> Task<Message> {
        self.context_menu_settings_page = page;
        self.context_menu_preview_expansion = None;
        Task::none()
    }

    /// 文件条目页点开、收起一个组的成员。
    pub(super) fn update_context_menu_preview_expansion(
        &mut self,
        expansion: Option<FileAreaMenuItem>,
    ) -> Task<Message> {
        self.context_menu_preview_expansion = expansion;
        Task::none()
    }

    pub(super) fn toggle_context_menu_settings_item(
        &mut self,
        page: ContextMenuSettingsPage,
        index: usize,
    ) -> Task<Message> {
        self.user_config
            .context_menus
            .toggle_settings_row(page, index);
        self.persist_user_preferences_command()
    }

    /// 设置里拖完松手：第 `from` 行挪到第 `to` 个位置，存起来。
    pub(super) fn move_context_menu_settings_item(
        &mut self,
        page: ContextMenuSettingsPage,
        from: usize,
        to: usize,
    ) -> Task<Message> {
        self.user_config
            .context_menus
            .reorder_settings_row(page, from, to);
        self.persist_user_preferences_command()
    }

    /// 确认框里确认了恢复默认：做开着的那一个。
    pub(super) fn confirm_settings_reset(&mut self) -> Task<Message> {
        match self.settings_reset.take() {
            Some(SettingsReset::PreviewExtensions(kind_index)) => {
                self.reset_preview_extension_list(kind_index)
            }
            Some(SettingsReset::ContextMenu(page)) => {
                self.user_config.context_menus.reset_settings_page(page);
                self.persist_user_preferences_command()
            }
            None => Task::none(),
        }
    }
}
