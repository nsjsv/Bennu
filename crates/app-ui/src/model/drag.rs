use super::{SplitRegion, TransferConflictMode};

/// 从标签条里拉出来的那个标签；拉回去、松手就没了。
#[derive(Debug, Clone)]
pub(crate) struct PulledTab {
    pub(crate) source_pane_id: super::BrowserPaneId,
    pub(crate) tab_id: usize,
    /// 现在松手分到哪一边；停在分不了的地方时没有。
    pub(crate) lands: Option<SplitRegion>,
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
