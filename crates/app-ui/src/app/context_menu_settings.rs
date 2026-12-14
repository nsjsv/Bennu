use iced::Task;

use super::FileBrowser;
use crate::model::{ContextMenuSettingsPage, FileAreaMenuItem, Message};

impl FileBrowser {
    pub(super) fn select_context_menu_settings_page(
        &mut self,
        page: ContextMenuSettingsPage,
    ) -> Task<Message> {
        self.context_menu_settings_page = page;
        self.context_menu_reset_confirmation = None;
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

    /// 设置里拖完松手：第 `from` 行挪到第 `to` 个位置，存起来。改了顺序就不再等着确认恢复默认。
    pub(super) fn move_context_menu_settings_item(
        &mut self,
        page: ContextMenuSettingsPage,
        from: usize,
        to: usize,
    ) -> Task<Message> {
        self.context_menu_reset_confirmation = None;
        self.user_config
            .context_menus
            .reorder_settings_row(page, from, to);
        self.persist_user_preferences_command()
    }

    /// 恢复默认需要行内确认:先记录待确认的页,确认后才真正重置当前页。
    pub(super) fn request_context_menu_settings_reset(
        &mut self,
        page: ContextMenuSettingsPage,
    ) -> Task<Message> {
        self.context_menu_reset_confirmation = Some(page);
        Task::none()
    }

    pub(super) fn confirm_context_menu_settings_reset(
        &mut self,
        page: ContextMenuSettingsPage,
    ) -> Task<Message> {
        self.context_menu_reset_confirmation = None;
        self.user_config.context_menus.reset_settings_page(page);
        self.persist_user_preferences_command()
    }
}
