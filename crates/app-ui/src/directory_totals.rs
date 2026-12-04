//! 状态栏的当前目录统计（可见文件总大小、隐藏条目数）。由显示着的条目求和，与列表的大小列、选中
//! 统计用同一份文件信息；原来另起一遍读目录、逐个 stat，结果算完就扔，目录里有一个文件变化就整遍
//! 重来（10 万个文件一次约 1 秒）。
//!
//! 整份数一遍放到后台：10 万个条目的记录散在堆里，逐个看一遍要好几毫秒（重读目录时实测占了状态栏
//! 那一帧的大半）。界面线程只认结果；列表编辑、换顺序时按变了的条目加减（`follow_*`）。还没数好时
//! 同一目录显示上一次的。

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

use file_core::FileKind;

use crate::model::{DirectoryEntrySnapshot, EntryEdit};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DirectoryFileTotals {
    /// 可见文件（不含文件夹）的总大小；有文件的大小还没补上时为 `None`（显示 "-"）。
    pub(crate) visible_files_bytes: Option<u64>,
    pub(crate) hidden_entries: usize,
}

/// 统计依据的输入：条目快照版本号、显不显示隐藏文件、扫描时见到的隐藏条目数；还没补齐时另加文件
/// 信息版本号（补齐之后格子不会再变，只看快照）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DirectoryTotalsKey {
    pub(crate) entries_revision: u64,
    pub(crate) show_hidden: bool,
    pub(crate) hidden_entries_seen: usize,
    pub(crate) entry_metadata_revision: u64,
}

/// 数好的统计、依据的输入、是哪个目录的，和列出来的隐藏条目数（显示隐藏文件时状态栏显示它）。
#[derive(Debug, Clone)]
pub(crate) struct DirectoryTotalsState {
    key: DirectoryTotalsKey,
    directory: PathBuf,
    totals: DirectoryFileTotals,
    hidden_listed: usize,
}

impl DirectoryTotalsState {
    /// 和 `key` 是同一份列表、同样的显示规则。
    fn same_listing(&self, key: &DirectoryTotalsKey) -> bool {
        (
            self.key.entries_revision,
            self.key.show_hidden,
            self.key.hidden_entries_seen,
        ) == (
            key.entries_revision,
            key.show_hidden,
            key.hidden_entries_seen,
        )
    }

    /// 还对：同一份列表，大小都知道了（之后不会再变）或文件信息没再补过。
    fn is_current(&self, key: &DirectoryTotalsKey) -> bool {
        self.same_listing(key)
            && (self.totals.visible_files_bytes.is_some()
                || self.key.entry_metadata_revision == key.entry_metadata_revision)
    }
}

/// 窗格的统计：上次数好的，和正在后台数的那份依据。
#[derive(Debug, Default, Clone)]
pub(crate) struct DirectoryTotalsCache {
    state: RefCell<Option<DirectoryTotalsState>>,
    counting: Cell<Option<DirectoryTotalsKey>>,
}

impl DirectoryTotalsCache {
    /// 和 `key` 对得上的统计；对不上（还在数）时没有。
    pub(crate) fn current(&self, key: &DirectoryTotalsKey) -> Option<DirectoryFileTotals> {
        self.state
            .borrow()
            .as_ref()
            .filter(|state| state.is_current(key))
            .map(|state| state.totals)
    }

    /// 状态栏显示的：对得上的，或者还在数时同一目录上次的。
    pub(crate) fn shown(
        &self,
        key: &DirectoryTotalsKey,
        directory: &Path,
    ) -> Option<DirectoryFileTotals> {
        self.state
            .borrow()
            .as_ref()
            .filter(|state| state.is_current(key) || state.directory == directory)
            .map(|state| state.totals)
    }

    /// 要不要为 `key` 再数一遍：对不上，也没有正在数它。记下开始数。
    pub(crate) fn start_count(&self, key: DirectoryTotalsKey) -> bool {
        if self.current(&key).is_some() || self.counting.get() == Some(key) {
            return false;
        }
        self.counting.set(Some(key));
        true
    }

    /// 忘掉数好的（测试里拿它和整份重数比）。
    #[cfg(test)]
    pub(crate) fn forget(&self) {
        *self.state.borrow_mut() = None;
        self.counting.set(None);
    }

    /// 后台数好了：同一份列表就记下（文件信息又补过也比没有强，过期了下次再数）。
    pub(crate) fn accept(&self, counted: DirectoryTotalsState) {
        if self.counting.get() == Some(counted.key) {
            self.counting.set(None);
        }
        *self.state.borrow_mut() = Some(counted);
    }

    /// 列表只是换了顺序（按文件信息重排）：条目没变，上次的统计照用，记成依据新那份。
    pub(crate) fn follow_reorder(&self, old_revision: u64, new_revision: u64) {
        if let Some(state) = self
            .state
            .borrow_mut()
            .as_mut()
            .filter(|state| state.key.entries_revision == old_revision)
        {
            state.key.entries_revision = new_revision;
        }
    }

    /// 列表编辑之后：上次的统计按拿掉、放进来的条目加减，不再整份重数。只在上次统计的正是编辑前那份
    /// 列表时这样做；大小还没补全（`None`）时只跟着改隐藏条目数。
    pub(crate) fn follow_edit(&self, edit: &EntryEdit) {
        let mut state = self.state.borrow_mut();
        let Some(state) = state
            .as_mut()
            .filter(|state| state.key.entries_revision == edit.old_revision)
        else {
            return;
        };
        state.key.entries_revision = edit.new_revision;
        // 不显示隐藏文件时状态栏用扫描时见到的数，列出来的隐藏条目（点名去的）不数。
        let counts_hidden = usize::from(state.key.show_hidden);
        for entry in &edit.removed {
            state.hidden_listed -= counts_hidden * usize::from(entry.is_hidden());
            if entry.kind() != FileKind::Directory {
                state.totals.visible_files_bytes = state
                    .totals
                    .visible_files_bytes
                    .map(|total| total.saturating_sub(entry.size_if_resolved().unwrap_or(0)));
            }
        }
        for entry in &edit.inserted {
            state.hidden_listed += counts_hidden * usize::from(entry.is_hidden());
            if entry.kind() != FileKind::Directory {
                state.totals.visible_files_bytes = state
                    .totals
                    .visible_files_bytes
                    .zip(entry.size_if_resolved())
                    .map(|(total, size)| total.saturating_add(size));
            }
        }
        if state.key.show_hidden {
            state.totals.hidden_entries = state.hidden_listed;
        }
    }
}

/// 整份数一遍（后台线程里）：大小遇到还没补上的就停，补完之前不必数完。
pub(crate) fn count_directory_totals(
    directory: PathBuf,
    key: DirectoryTotalsKey,
    entries: &DirectoryEntrySnapshot,
) -> DirectoryTotalsState {
    let hidden_listed = if key.show_hidden {
        entries.iter().filter(|entry| entry.is_hidden()).count()
    } else {
        0
    };
    let visible_files_bytes = entries
        .iter()
        .filter(|entry| entry.kind() != FileKind::Directory)
        .try_fold(0u64, |total, entry| {
            Some(total.saturating_add(entry.size_if_resolved()?))
        });
    DirectoryTotalsState {
        key,
        directory,
        totals: DirectoryFileTotals {
            visible_files_bytes,
            // 不显示隐藏文件时它们不在条目里，用扫描时见到的数。
            hidden_entries: if key.show_hidden {
                hidden_listed
            } else {
                key.hidden_entries_seen
            },
        },
        hidden_listed,
    }
}
