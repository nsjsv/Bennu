use std::path::PathBuf;
use std::time::Instant;

use super::{BrowserPaneId, FileDropHitTestBounds, SidebarBookmarkDropSlot};
use bennu_ui_types::Point;
use tondo::{DragOrigin, TransferKinds};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct FileDragGestureId(pub(crate) u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum FileDropSessionIdentity {
    Iced(FileDragGestureId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InternalFileDragSnapshot {
    pub(crate) sources: Vec<PathBuf>,
    /// 源从哪儿读：从以管理员身份看着的文件夹里拖出来的要经 admin 后端读。
    pub(crate) access: desktop_linux::FileAccess,
    pub(crate) bookmark_source: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FileDropOrigin {
    Internal(InternalFileDragSnapshot),
    External,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TabDropDestination {
    Directory(PathBuf),
    Trash,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TabFileDropTarget {
    pub(crate) pane_id: BrowserPaneId,
    pub(crate) tab_id: usize,
    pub(crate) destination: TabDropDestination,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FileDropTarget {
    Directory(PathBuf),
    /// 以管理员身份看着的文件夹：以管理员身份往里放。
    AdministratorDirectory(PathBuf),
    Trash,
    /// 侧栏 LocalSend 入口：放进 LocalSend 待发列表。
    LocalSend,
    /// 侧栏 LocalSend 下面的收藏设备（证书指纹）：直接发给它。
    LocalSendDevice(String),
    SidebarBookmarkSlot(SidebarBookmarkDropSlot),
    Tab(TabFileDropTarget),
    /// 终端网格：往这个标签（会话号）打带引号的路径。不是复制也不是移动，按什么键都一样。
    Terminal(crate::terminal_panel::session::SessionId),
    /// 工具栏上能接文件的按钮：当作选中这些文件再按它。按什么键都一样。
    ToolbarButton(crate::shortcuts::ShortcutTarget),
}

impl FileDropTarget {
    /// 收 `origin` 拖来的哪几种：别的程序拖来的，文件夹里能存成新文件，什么都收，别的地方只对着现成的文件做事；
    /// 自己窗口里拖出来的只收文件（编辑器里拖着挪的字碰到文件区不该变成文件）。
    pub(crate) fn takes(&self, origin: DragOrigin) -> TransferKinds {
        if origin == DragOrigin::ThisApp {
            return TransferKinds::FILES;
        }
        match self {
            Self::Directory(_)
            | Self::Tab(TabFileDropTarget {
                destination: TabDropDestination::Directory(_),
                ..
            }) => TransferKinds::ANYTHING,
            Self::AdministratorDirectory(_)
            | Self::Trash
            | Self::LocalSend
            | Self::LocalSendDevice(_)
            | Self::SidebarBookmarkSlot(_)
            | Self::Tab(TabFileDropTarget {
                destination: TabDropDestination::Trash,
                ..
            })
            | Self::Terminal(_)
            | Self::ToolbarButton(_) => TransferKinds::FILES,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TabFileDropTargetBounds {
    pub(crate) target: TabFileDropTarget,
    pub(crate) bounds: bennu_ui_types::Rectangle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FileDropLayoutRequest {
    pub(crate) identity: FileDropSessionIdentity,
    pub(crate) pane_id: BrowserPaneId,
    pub(crate) tab_id: usize,
    pub(crate) generation: u64,
}

#[derive(Debug, Clone)]
pub(crate) enum FileDropLayoutState {
    Pending(FileDropLayoutRequest),
    Ready {
        request: FileDropLayoutRequest,
        /// 装箱：各种落点的列表加起来比 `Pending` 大得多，会话状态里不白占那么多。
        hit_test_bounds: Box<FileDropHitTestBounds>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TabDropHover {
    pub(crate) identity: FileDropSessionIdentity,
    pub(crate) target: TabFileDropTarget,
    pub(crate) layout_generation: u64,
    pub(crate) hover_generation: u64,
    pub(crate) started_at: Instant,
}

#[derive(Debug, Clone)]
pub(crate) struct FileDropSessionState {
    pub(crate) identity: FileDropSessionIdentity,
    pub(crate) origin: FileDropOrigin,
    pub(crate) layout: FileDropLayoutState,
    pub(crate) position: Option<Point>,
    pub(crate) hovered_target: Option<FileDropTarget>,
    pub(crate) tab_hover: Option<TabDropHover>,
    pub(crate) hover_generation: u64,
}
