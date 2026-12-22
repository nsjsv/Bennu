use bennu_ui_types::Point;

use super::{SplitRegion, TransferConflictMode};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SidebarBookmarkDropSlot {
    Insert { index: usize },
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum FileDragPhase {
    WaitingForMovement { origin: Point },
    Dragging,
}
