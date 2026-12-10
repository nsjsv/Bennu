use std::path::PathBuf;
use std::time::Instant;

use desktop_linux::{WaylandFileDragIcon, WaylandFileDragSessionId};
use iced::{Point, Rectangle};

use super::{SplitRegion, TransferConflictMode};

#[path = "drag/dragged_paths.rs"]
mod dragged_paths;
pub(crate) use dragged_paths::{DraggedPaths, FileDragSources};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TabDragMode {
    Reorder,
    Split,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TabSplitTarget {
    pub(crate) region: SplitRegion,
}

#[derive(Debug, Clone)]
pub(crate) struct TabDragState {
    pub(crate) source_pane_id: super::BrowserPaneId,
    pub(crate) tab_id: usize,
    pub(crate) phase: FileDragPhase,
    pub(crate) mode: TabDragMode,
    pub(crate) split_target: Option<TabSplitTarget>,
}

impl TabDragState {
    pub(crate) fn is_dragging(&self) -> bool {
        matches!(self.phase, FileDragPhase::Dragging)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PaneDropTarget {
    Split(SplitRegion),
    Merge(super::BrowserPaneId),
}

#[derive(Debug, Clone)]
pub(crate) struct PaneDragState {
    pub(crate) source_pane_id: super::BrowserPaneId,
    pub(crate) phase: FileDragPhase,
    pub(crate) target: Option<PaneDropTarget>,
}

impl PaneDragState {
    pub(crate) fn is_dragging(&self) -> bool {
        matches!(self.phase, FileDragPhase::Dragging)
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct PaneDragPointerPress {
    pub(crate) source_pane_id: super::BrowserPaneId,
    pub(crate) origin: Point,
}

/// 拖拽预览中的一个条目:原点相对按下点(提起瞬间的光标位置)的偏移,
/// 拖动期间保持不变——预览组是被"提起"的瞬时快照,不随源视图滚动重排。
#[derive(Debug, Clone)]
pub(crate) struct FileDragPreviewEntry {
    pub(crate) path: PathBuf,
    pub(crate) offset: iced::Vector,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileDragStationaryAction {
    SelectionOnly,
    ActivateColumnEntry,
}

/// 拖放意图:动作胶囊文案与落地传输共用的单一判定结果。创建链接没有
/// 冲突策略(共享命名规则保证唯一),不并入 TransferConflictMode。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileDragDropIntent {
    Move,
    Copy,
    CreateLink,
}

impl FileDragDropIntent {
    /// 传输冲突模式;CreateLink 在入口就分流到链接入队,不走此转换。
    pub(crate) fn conflict_mode(self) -> TransferConflictMode {
        match self {
            Self::Copy => TransferConflictMode::Copy,
            Self::Move | Self::CreateLink => TransferConflictMode::Move,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct FileDragState {
    pub(crate) gesture_id: super::FileDragGestureId,
    pub(crate) source_pane_id: super::BrowserPaneId,
    pub(crate) source_tab_id: usize,
    pub(crate) sources: FileDragSources,
    pub(crate) pressed_path: PathBuf,
    pub(crate) bookmark_source: Option<PathBuf>,
    pub(crate) stationary_action: FileDragStationaryAction,
    pub(crate) phase: FileDragPhase,
    pub(crate) native_dnd: FileDragNativeDndState,
    pub(crate) column_directories_snapshot: Vec<PathBuf>,
    /// 按下瞬间的光标位置(窗口坐标),预览偏移以此为基准。
    pub(crate) press_origin: Point,
    /// 提起时的条目偏移快照;空表示尚未由 bounds 测量填充。
    pub(crate) preview_entries: Vec<FileDragPreviewEntry>,
    /// bounds 快照回填时后台预渲染好的拖出位图;激活交接时 take 消费,
    /// 未就绪(极速甩动)则由激活路径现场生成兜底。字段挂在手势状态
    /// 里,手势取消/更替时随状态一起丢弃,迟到结果无法串手势。
    pub(crate) wayland_drag_icon: Option<WaylandFileDragIcon>,
}

impl FileDragState {
    pub(crate) fn source_column_directories(
        &self,
        pane_id: super::BrowserPaneId,
        tab_id: usize,
    ) -> Option<&[PathBuf]> {
        (self.source_pane_id == pane_id
            && self.source_tab_id == tab_id
            && !self.column_directories_snapshot.is_empty())
        .then_some(self.column_directories_snapshot.as_slice())
    }

    pub(crate) fn is_dragging(&self) -> bool {
        matches!(self.phase, FileDragPhase::Dragging)
    }

    pub(crate) fn can_start_native_dnd(&self) -> bool {
        self.native_dnd == FileDragNativeDndState::NotRequested && self.is_dragging()
    }

    /// iced 自绘预览只在"尚未请求原生拖放"时显示:原生会话一经请求,
    /// 合成器位图就是全程唯一预览,自绘层退场以免与位图短暂叠影。
    /// 原生请求失败的回退路径会复位 NotRequested,自绘预览随之恢复。
    pub(crate) fn displays_iced_drag_preview(&self) -> bool {
        self.is_dragging() && self.native_dnd == FileDragNativeDndState::NotRequested
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct FileDragHitTestBounds {
    pub(crate) tabs: Vec<super::TabFileDropTargetBounds>,
    /// 以管理员身份看着的文件夹（整个窗格）：文件夹 + 窗格。
    pub(crate) administrator_directories: Vec<(PathBuf, Rectangle)>,
    pub(crate) entries: Vec<super::ColumnEntryBounds>,
    pub(crate) breadcrumbs: Vec<BreadcrumbDropTargetBounds>,
    pub(crate) directory_targets: Vec<DirectoryFileDragTargetBounds>,
    pub(crate) blocked_directories: Vec<FileDragBlockedDirectoryBounds>,
    pub(crate) sidebar_directories: Vec<SidebarFileDragTargetBounds>,
    /// 侧栏收藏区整块（「收藏夹」标题和收藏行）。
    pub(crate) sidebar_favorites: Option<Rectangle>,
    /// 整块就是一个落点的地方（LocalSend 入口和收藏设备、工具栏按钮）：落点 + 那一块。
    pub(crate) fixed_targets: Vec<(super::FileDropTarget, Rectangle)>,
    /// 文件夹树面板的行：文件夹 + 那一行。
    pub(crate) folder_tree_directories: Vec<(PathBuf, Rectangle)>,
    /// 终端网格：会话号 + 网格。
    pub(crate) terminals: Vec<(crate::terminal_panel::session::SessionId, Rectangle)>,
}

#[derive(Debug, Clone)]
pub(crate) struct DirectoryFileDragTargetBounds {
    pub(crate) pane_id: super::BrowserPaneId,
    pub(crate) directory: PathBuf,
    pub(crate) bounds: Rectangle,
}

#[derive(Debug, Clone)]
pub(crate) struct FileDragBlockedDirectoryBounds {
    pub(crate) pane_id: super::BrowserPaneId,
    pub(crate) bounds: Rectangle,
}

#[derive(Debug, Clone)]
pub(crate) struct SidebarFileDragTargetBounds {
    pub(crate) directory: PathBuf,
    pub(crate) favorite_index: Option<usize>,
    pub(crate) bounds: Rectangle,
}

#[derive(Debug, Clone)]
pub(crate) struct FileDropEntryTargetBounds {
    pub(crate) pane_id: super::BrowserPaneId,
    pub(crate) directory: PathBuf,
    pub(crate) path: PathBuf,
    pub(crate) bounds: Rectangle,
}

/// spring 候选来源:文件区目录条目(列表/大图/多栏)或面包屑段落
/// (仅列表/大图;多栏祖先栏本就可见,面包屑导航会重置栏链,不触发)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileDragSpringSource {
    Entry,
    Breadcrumb,
}

/// 拖拽悬停目录自动打开(spring-loaded)的当前候选。同一次悬停只触发
/// 一次:fired 后悬停未离开前不重复计时;目录或 pane 变化才重置,
/// 由 spring_open 模块收敛。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileDragSpringHover {
    pub(crate) directory: PathBuf,
    pub(crate) pane_id: super::BrowserPaneId,
    pub(crate) source: FileDragSpringSource,
    pub(crate) since: Instant,
    pub(crate) fired: bool,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct FileDropHitTestBounds {
    pub(crate) tabs: Vec<super::TabFileDropTargetBounds>,
    /// 以管理员身份看着的文件夹（整个窗格）：文件夹 + 窗格。
    pub(crate) administrator_directories: Vec<(PathBuf, Rectangle)>,
    pub(crate) entries: Vec<FileDropEntryTargetBounds>,
    pub(crate) breadcrumbs: Vec<BreadcrumbDropTargetBounds>,
    pub(crate) directory_targets: Vec<DirectoryFileDragTargetBounds>,
    pub(crate) blocked_directories: Vec<FileDragBlockedDirectoryBounds>,
    pub(crate) sidebar_directories: Vec<SidebarFileDragTargetBounds>,
    pub(crate) sidebar_favorites: Option<Rectangle>,
    pub(crate) fixed_targets: Vec<(super::FileDropTarget, Rectangle)>,
    pub(crate) folder_tree_directories: Vec<(PathBuf, Rectangle)>,
    pub(crate) terminals: Vec<(crate::terminal_panel::session::SessionId, Rectangle)>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BreadcrumbDropTargetBounds {
    pub(crate) pane_id: super::BrowserPaneId,
    pub(crate) directory: PathBuf,
    pub(crate) item_bounds: Rectangle,
    pub(crate) viewport_bounds: Rectangle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileDragNativeDndState {
    NotRequested,
    Requested(WaylandFileDragSessionId),
    Started(WaylandFileDragSessionId),
    Dropped(WaylandFileDragSessionId),
}

impl FileDragNativeDndState {
    pub(crate) fn session_id(self) -> Option<WaylandFileDragSessionId> {
        match self {
            Self::NotRequested => None,
            Self::Requested(session_id) | Self::Started(session_id) | Self::Dropped(session_id) => {
                Some(session_id)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SidebarBookmarkDropSlot {
    Insert { index: usize },
}

#[derive(Debug, Clone)]
pub(crate) struct SidebarBookmarkDragState {
    pub(crate) path: PathBuf,
    pub(crate) origin: Point,
    pub(crate) source_index: usize,
    pub(crate) phase: FileDragPhase,
    pub(crate) order_changed: bool,
}

impl SidebarBookmarkDragState {
    pub(crate) fn is_dragging(&self) -> bool {
        matches!(self.phase, FileDragPhase::Dragging)
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum FileDragPhase {
    WaitingForMovement { origin: Point },
    Dragging,
}

/// 上一次没按 Ctrl/Shift 的左键按下：同一处、阈值内再按一下就是双击。
#[derive(Debug, Clone)]
pub(crate) struct LastPointerPress {
    pub(crate) spot: PressSpot,
    pub(crate) at: Instant,
}

/// 按在哪：条目按路径认；空白处没有东西可比，按位置认。
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PressSpot {
    Entry(PathBuf),
    Blank(Point),
}

/// 按下的是哪一块空白；几块空白单击的意思不一样（多栏的栏空白、补位栏各有各的单击）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BlankArea {
    /// 列表、图标视图的空白，多栏里栏外的空白。
    Pane,
    /// 多栏里一个目录栏的空白。
    Column(PathBuf),
    /// 多栏右边补位、没有目录的空栏。
    ColumnPlaceholder,
    /// 图标视图里展开的子文件夹面板的空白。
    IconGridPanel(PathBuf),
}
