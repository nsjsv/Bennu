use std::path::PathBuf;

use desktop_linux::FileAccess;

use super::super::FileBrowser;
use super::OwnDrag;
use crate::model::{
    BrowserPaneId, BrowserViewMode, LandingFolder, Message, PendingOperation, TransferSources,
};
use crate::task::Task;

impl FileBrowser {
    /// 拖着文件在 `pane_id` 里的文件夹 `directory` 上停了半秒，打开它接着往里拖：分栏里在右边开出一栏，
    /// 别的走进去。
    pub(crate) fn open_rested_folder(
        &mut self,
        pane_id: BrowserPaneId,
        directory: PathBuf,
    ) -> Task<Message> {
        self.activate_pane(pane_id);
        match self.tab().view_mode() {
            BrowserViewMode::Columns => {
                self.set_deepest_open_column_directory(Some(directory.clone()));
                self.open_column_for_directory(directory)
            }
            BrowserViewMode::List | BrowserViewMode::Icons | BrowserViewMode::Gallery => {
                self.activate_path(directory)
            }
        }
    }

    /// 自己拖着的放进 `target`：和粘贴同一个落地入口。
    pub(super) fn land_own_drag(&mut self, drag: OwnDrag, target: LandingFolder) -> Task<Message> {
        if !drag.fits_into(&target.directory) {
            return Task::none();
        }
        let directory = target.directory.clone();
        let operation = self.dropped_operation(&drag, &target);
        let moves = matches!(operation, PendingOperation::Move(_));
        let Some(landing) = self.land_operation_in(target, operation) else {
            return Task::none();
        };
        let went_deeper = drag
            .came_from()
            .is_some_and(|from| directory != from && directory.starts_with(from));
        // 拖着停住走进了那个文件夹时，它自己不在列表里了：选不得。
        let opened = if moves && went_deeper && self.followed_entry_kind(&directory).is_some() {
            self.select_path(directory.clone());
            self.open_column_for_directory(directory)
        } else {
            Task::none()
        };
        Task::batch([opened, landing])
    }

    /// 放下那一刻按着的修饰键说做什么：Ctrl 复制（同时按着 Alt 也是）；Alt 在落点建指向它们的链接，建不了的按移动；
    /// Shift 和什么都没按是移动，跨盘的由传输引擎定要不要变成复制。
    pub(super) fn dropped_operation(
        &self,
        drag: &OwnDrag,
        target: &LandingFolder,
    ) -> PendingOperation {
        let sources = TransferSources {
            paths: drag.paths.clone(),
            access: drag.access(),
        };
        let modifiers = self.keyboard_modifiers;
        if modifiers.shift() {
            PendingOperation::Move(sources)
        } else if modifiers.control() {
            PendingOperation::Copy(sources)
        } else if modifiers.alt() && self.can_link(drag, target) {
            PendingOperation::Link(sources)
        } else {
            PendingOperation::Move(sources)
        }
    }

    /// 两头都在本机、都是自己的身份才建得了链接：网络上的链接不可靠。
    fn can_link(&self, drag: &OwnDrag, target: &LandingFolder) -> bool {
        let own = drag.access() == FileAccess::Own && target.access == FileAccess::Own;
        own && !self
            .network_mounts()
            .iter()
            .any(|mount| target.directory.starts_with(mount) || drag.takes_from(mount))
    }
}
