use crate::task::Task;

use super::FileBrowser;
use crate::model::{ListColumnKind, Message};

impl FileBrowser {
    pub(super) fn toggle_list_column_visibility(
        &mut self,
        column: ListColumnKind,
    ) -> Task<Message> {
        let visible = self
            .user_config
            .list_view_preferences
            .columns()
            .iter()
            .find(|config| config.kind == column)
            .map_or(true, |config| !config.visible);
        self.user_config
            .list_view_preferences
            .set_column_visible(column, visible);
        // 多出来的那一列写的可能还没读过（所有者、权限）。
        let panes = self.pane_layout.visible_pane_ids().into_iter();
        let read: Vec<_> = panes
            .map(|pane| self.schedule_shown_entry_metadata(pane, None))
            .collect();
        Task::batch(read).chain(self.persist_user_preferences_command())
    }

    /// 拖列头换先后：`column` 挪到 `next` 前面，后面没有显示着的列了就挪到最后。
    pub(super) fn move_list_column(
        &mut self,
        column: ListColumnKind,
        next: Option<ListColumnKind>,
    ) -> Task<Message> {
        self.user_config
            .list_view_preferences
            .move_column_before(column, next);
        self.persist_user_preferences_command()
    }
}
