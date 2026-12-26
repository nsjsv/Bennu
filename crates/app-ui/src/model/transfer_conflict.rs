//! 复制、移动时名字撞上了：还剩哪几处要问，怎么答的管到哪。

use file_core::TransferConflictItem;
use file_operations::QueuedTransfer;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TransferConflictMode {
    Copy,
    Move,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TransferConflictChoice {
    Replace,
    Skip,
    /// 保留两者:目标不变,策略设为 KeepBoth,由复制/移动引擎在提交时续编号为「名字 2」。
    KeepBoth,
    /// 合并:仅源与目标都是目录时提供,展开成子项传输后再逐项走冲突流程。
    Merge,
}

#[derive(Debug, Clone)]
pub(crate) struct TransferConflictState {
    pub(crate) mode: TransferConflictMode,
    /// 两头以什么身份读写：有一头是管理员时冲突按 GVfs 查、「合并」由执行时做（不先展开）。
    pub(crate) access: file_operations::TransferAccess,
    pub(crate) transfers: Vec<QueuedTransfer>,
    pub(crate) conflicts: Vec<TransferConflictItem>,
    pub(crate) current_index: usize,
    pub(crate) apply_to_all: bool,
}

impl TransferConflictState {
    pub(crate) fn current_conflict(&self) -> Option<&TransferConflictItem> {
        self.conflicts.get(self.current_index)
    }

    /// 还没答的冲突（当前这个起）：前面的已经按回答标在传输上，不能再问、再合并。
    pub(crate) fn pending_conflicts(&self) -> &[TransferConflictItem] {
        self.conflicts.get(self.current_index..).unwrap_or_default()
    }
}
