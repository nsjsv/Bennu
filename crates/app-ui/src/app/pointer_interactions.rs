use super::FileBrowser;
use crate::model::Message;
use crate::task::Task;
use bennu_ui_types::Point;

impl FileBrowser {
    /// 拖着工具栏的项时，指针到了主窗口里的 `position`：落在哪由状态机按位置认。
    pub(super) fn move_pointer(&mut self, position: Point) {
        self.cursor_position = Some(position);
        self.update_toolbar_drag(position);
    }

    /// 拖着的放下了。
    pub(super) fn release_pointer(&mut self) -> Task<Message> {
        self.finish_toolbar_drag()
    }
}
