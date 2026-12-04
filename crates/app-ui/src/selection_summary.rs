use std::path::Path;

use file_core::{DirectoryEntry, FileKind};

use crate::model::{SelectedItem, SelectedPaths, SelectionChange, SelectionMark};

/// 窗格底部选中统计:文件夹只计数量,大小只累加非文件夹条目。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct PaneSelectionSummary {
    pub(crate) directory_count: usize,
    pub(crate) file_count: usize,
    pub(crate) file_total_bytes: u64,
}

impl PaneSelectionSummary {
    pub(crate) fn is_empty(&self) -> bool {
        self.directory_count == 0 && self.file_count == 0
    }
}

/// 底部工具栏单窗格状态:选中统计(无选中为空)+ 当前目录可见文件总大小。
/// 总大小由文件系统事实按 show_hidden_files 推导,加载中为 None(显 "-")。
/// 隐藏条目数是原样事实,两种开关状态都显示;None = 未加载,幽灵组隐藏。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PaneStatusStripEntry {
    pub(crate) selection: Option<PaneSelectionSummary>,
    pub(crate) visible_files_total_size_bytes: Option<u64>,
    pub(crate) hidden_entry_count: Option<usize>,
}

/// 状态栏的当前目录统计。由显示着的条目求和，与列表的大小列、选中统计用同一份文件信息；原来
/// 另起一遍读目录、逐个 stat，结果算完就扔，目录里有一个文件变化就整遍重来（10 万个文件一次约 1 秒）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DirectoryFileTotals {
    /// 可见文件（不含文件夹）的总大小；有文件的大小还没补上时为 `None`（显示 "-"）。
    pub(crate) visible_files_bytes: Option<u64>,
    pub(crate) hidden_entries: usize,
}

/// 窗格上次算的统计和它依据的输入：条目快照版本号、显不显示隐藏文件、扫描时见到的隐藏条目数；
/// 还没补齐时另加文件信息版本号（补齐之后格子不会再变，只看快照）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DirectoryTotalsKey {
    pub(crate) entries_revision: u64,
    pub(crate) show_hidden: bool,
    pub(crate) hidden_entries_seen: usize,
    pub(crate) entry_metadata_revision: u64,
}

pub(crate) type DirectoryTotalsCache =
    std::cell::RefCell<Option<(DirectoryTotalsKey, DirectoryFileTotals)>>;

/// 输入没变就是上次那份，否则在 `entries` 上重算一遍（只读内存，不碰磁盘）。
pub(crate) fn directory_file_totals<'a>(
    cache: &DirectoryTotalsCache,
    key: DirectoryTotalsKey,
    entries: impl IntoIterator<Item = &'a DirectoryEntry>,
) -> DirectoryFileTotals {
    let mut cached = cache.borrow_mut();
    if let Some((cached_key, totals)) = *cached {
        let same_listing = (
            cached_key.entries_revision,
            cached_key.show_hidden,
            cached_key.hidden_entries_seen,
        ) == (
            key.entries_revision,
            key.show_hidden,
            key.hidden_entries_seen,
        );
        if same_listing
            && (totals.visible_files_bytes.is_some()
                || cached_key.entry_metadata_revision == key.entry_metadata_revision)
        {
            return totals;
        }
    }
    let mut visible_files_bytes = Some(0u64);
    let mut hidden_listed = 0;
    for entry in entries {
        hidden_listed += usize::from(entry.is_hidden());
        if entry.kind() != FileKind::Directory {
            visible_files_bytes = visible_files_bytes
                .zip(entry.size_if_resolved())
                .map(|(total, size)| total.saturating_add(size));
        }
    }
    let totals = DirectoryFileTotals {
        visible_files_bytes,
        // 不显示隐藏文件时它们不在条目里，用扫描时见到的数。
        hidden_entries: if key.show_hidden {
            hidden_listed
        } else {
            key.hidden_entries_seen
        },
    };
    *cached = Some((key, totals));
    totals
}

/// 窗格上次算的选中统计依据的条目：选中项去哪里找条目（`selection_lookup_fingerprint`），和还有
/// 大小没补上时的文件信息版本号（都补上之后格子不会再变，不看它）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SelectionSummaryKey {
    pub(crate) lookup: u64,
    pub(crate) entry_metadata_revision: u64,
}

/// 上次的统计：依据的条目、算到选中流水的哪一笔、选中文件的大小是不是都补上了。
#[derive(Debug, Clone)]
pub(crate) struct SelectionSummaryState {
    key: SelectionSummaryKey,
    mark: SelectionMark,
    summary: PaneSelectionSummary,
    sizes_known: bool,
}

pub(crate) type SelectionSummaryCache = std::cell::RefCell<Option<SelectionSummaryState>>;

/// 底栏、信息面板每帧都要的选中统计。条目没变时按选中流水只加减变化的那几项；条目变了、
/// 流水重开了、还有大小在补时整体重数。全选 10 万项后每一步只动一两项，不必每帧重数一遍。
pub(crate) fn selection_summary<'a>(
    cache: &SelectionSummaryCache,
    key: SelectionSummaryKey,
    selection: &SelectedPaths,
    entry_of: impl Fn(&Path) -> Option<&'a DirectoryEntry>,
) -> PaneSelectionSummary {
    let mut cached = cache.borrow_mut();
    if let Some(state) = cached.as_mut().filter(|state| {
        state.key.lookup == key.lookup
            && (state.sizes_known
                || state.key.entry_metadata_revision == key.entry_metadata_revision)
    }) {
        if let Some(changes) = selection.changes_since(state.mark) {
            // 上次的统计与此刻的文件信息一致（都补上了，或版本号没变），加减用的是同一份大小。
            for change in changes {
                match change {
                    SelectionChange::Added(path) => {
                        if let Some(entry) = entry_of(path) {
                            state.sizes_known &= count_entry(&mut state.summary, entry);
                        }
                    }
                    SelectionChange::Removed(path) => {
                        if let Some(entry) = entry_of(path) {
                            uncount_entry(&mut state.summary, entry);
                        }
                    }
                    SelectionChange::AddedIndices { entries, indices } => {
                        for entry in indices
                            .iter()
                            .filter_map(|index| entries.get(*index as usize))
                        {
                            state.sizes_known &= count_entry(&mut state.summary, entry);
                        }
                    }
                    SelectionChange::RemovedIndices { entries, indices } => {
                        for entry in indices
                            .iter()
                            .filter_map(|index| entries.get(*index as usize))
                        {
                            uncount_entry(&mut state.summary, entry);
                        }
                    }
                }
            }
            state.key.entry_metadata_revision = key.entry_metadata_revision;
            state.mark = selection.mark();
            return state.summary;
        }
    }
    let mut summary = PaneSelectionSummary::default();
    let mut sizes_known = true;
    // 整段选的直接拿条目，按路径记的才去找。
    let entries = selection.items().filter_map(|item| match item {
        SelectedItem::Entry(entry) => Some(entry),
        SelectedItem::Path(path) => entry_of(path),
    });
    for entry in entries {
        sizes_known &= count_entry(&mut summary, entry);
    }
    *cached = Some(SelectionSummaryState {
        key,
        mark: selection.mark(),
        summary,
        sizes_known,
    });
    summary
}

/// 把一个条目算进统计（文件夹只计数量，大小只累加非文件夹；还没补上的大小算 0）。返回它的大小是不是知道了。
fn count_entry(summary: &mut PaneSelectionSummary, entry: &DirectoryEntry) -> bool {
    match entry.kind() {
        FileKind::Directory => {
            summary.directory_count += 1;
            true
        }
        FileKind::File | FileKind::Symlink | FileKind::Other => {
            summary.file_count += 1;
            let size = entry.size_if_resolved();
            summary.file_total_bytes += size.unwrap_or(0);
            size.is_some()
        }
    }
}

fn uncount_entry(summary: &mut PaneSelectionSummary, entry: &DirectoryEntry) {
    match entry.kind() {
        FileKind::Directory => summary.directory_count = summary.directory_count.saturating_sub(1),
        FileKind::File | FileKind::Symlink | FileKind::Other => {
            summary.file_count = summary.file_count.saturating_sub(1);
            summary.file_total_bytes = summary
                .file_total_bytes
                .saturating_sub(entry.size_if_resolved().unwrap_or(0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::path::PathBuf;

    use file_core::EntryMetadata;

    fn entry(path: &str, kind: FileKind, len: u64) -> DirectoryEntry {
        DirectoryEntry::new(
            PathBuf::from(path),
            kind,
            EntryMetadata {
                len,
                ..EntryMetadata::default()
            },
            false,
            false,
            false,
        )
    }

    #[test]
    fn counts_directories_separately_and_sums_only_file_sizes() {
        let selected = [
            entry("/dir/a", FileKind::Directory, 4096),
            entry("/dir/b.txt", FileKind::File, 100),
            entry("/dir/d", FileKind::Directory, 4096),
        ];

        let mut summary = PaneSelectionSummary::default();
        for entry in &selected {
            count_entry(&mut summary, entry);
        }

        assert_eq!(summary.directory_count, 2);
        assert_eq!(summary.file_count, 1);
        assert_eq!(summary.file_total_bytes, 100);
    }

    #[test]
    fn empty_selection_yields_empty_summary() {
        let summary = PaneSelectionSummary::default();

        assert!(summary.is_empty());
    }
}
