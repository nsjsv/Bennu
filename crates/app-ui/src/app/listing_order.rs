//! 一份列表按什么排。只有一个比较函数：整表排、合进变化（新建、改名）、文件夹大小算出来后挪位置都用
//! 它，增量放进去的位置和整表重排的一样。列表视图按大小排时文件夹按显示的大小（项目数或总大小）排、
//! 一律排在文件前面；其余时候和读目录时一样（`file_core::compare_entries`）。

use std::cmp::Ordering;
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::Path;

use file_core::{DirectoryEntry, FileKind, ScanOptions, SortDirection, SortField};

use crate::model::{
    BrowserTab, BrowserViewMode, ExpandedDirectoryStatus, FolderSummaries,
    ListDirectorySizeDisplayMode, ListDirectorySummaryCache,
};

/// 自带要读的数据（不借界面状态），可以交给后台整表排。
#[derive(Debug, Clone)]
pub(crate) struct ListingOrder {
    options: ScanOptions,
    folder_sizes: Option<FolderSizeOrder>,
}

/// 文件夹按显示的大小排要读的：这个目录下算好的文件夹大小、展开着的子文件夹里有几项（按名字）、
/// 显示哪种大小、升降序。
#[derive(Debug, Clone)]
struct FolderSizeOrder {
    summaries: FolderSummaries,
    loaded_child_counts: HashMap<OsString, usize>,
    mode: ListDirectorySizeDisplayMode,
    direction: SortDirection,
}

impl ListingOrder {
    /// 标签里 `directory` 那份列表（根层或展开的子目录，同一个规则）按 `options` 排。
    pub(crate) fn for_listing(
        tab: &BrowserTab,
        options: &ScanOptions,
        summaries: &ListDirectorySummaryCache,
        mode: ListDirectorySizeDisplayMode,
        directory: &Path,
    ) -> Self {
        let by_folder_size = options.sort_field == SortField::Size
            && tab.view_mode() == BrowserViewMode::List
            && tab.location.counts_folder_items();
        Self {
            options: options.clone(),
            folder_sizes: by_folder_size.then(|| FolderSizeOrder {
                summaries: summaries.folder_summaries(directory),
                loaded_child_counts: tab
                    .expanded_directories
                    .iter()
                    .filter(|(path, expanded)| {
                        path.parent() == Some(directory)
                            && matches!(expanded.status, ExpandedDirectoryStatus::Loaded)
                    })
                    .filter_map(|(path, expanded)| {
                        Some((path.file_name()?.to_os_string(), expanded.entries.len()))
                    })
                    .collect(),
                mode,
                direction: options.sort_direction,
            }),
        }
    }

    /// 读目录时的顺序。读完目录、展开目录读完时重放排队的变化用它：紧接着列表视图按大小排的会按
    /// 文件夹大小整表重排（`request_folder_size_resorts`）。
    pub(crate) fn as_scanned(options: &ScanOptions) -> Self {
        Self {
            options: options.clone(),
            folder_sizes: None,
        }
    }

    /// 按 `field`、`direction` 排（等文件信息补齐后按请求的排序定顺序）。
    pub(crate) fn sort_by(&mut self, field: SortField, direction: SortDirection) {
        self.options.sort_field = field;
        self.options.sort_direction = direction;
        if let Some(order) = &mut self.folder_sizes {
            order.direction = direction;
        }
    }

    /// 读目录时用的规则（隐藏文件列不列也在里面）。
    pub(crate) fn options(&self) -> &ScanOptions {
        &self.options
    }

    pub(crate) fn sorts_by_folder_size(&self) -> bool {
        self.folder_sizes.is_some()
    }

    /// 整表排好的顺序：第几位是原来的第几个（后台线程里调）。
    pub(crate) fn sorted_indices(&self, entries: &[DirectoryEntry]) -> Vec<usize> {
        if self.folder_sizes.is_none() {
            return file_core::sort_entry_indices(entries, &self.options);
        }
        let mut order = (0..entries.len()).collect::<Vec<_>>();
        order.sort_unstable_by(|&left, &right| self.compare(&entries[left], &entries[right]));
        order
    }

    pub(crate) fn compare(&self, left: &DirectoryEntry, right: &DirectoryEntry) -> Ordering {
        let Some(order) = &self.folder_sizes else {
            return file_core::compare_entries(left, right, &self.options);
        };
        match (
            left.kind() == FileKind::Directory,
            right.kind() == FileKind::Directory,
        ) {
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (false, false) => compare_file_sizes(left, right, order.direction),
            (true, true) => order.compare_folders(left, right),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DirectoryDisplayedSizeValue {
    Known(u64),
    Unknown,
}

impl FolderSizeOrder {
    fn compare_folders(&self, left: &DirectoryEntry, right: &DirectoryEntry) -> Ordering {
        match (self.displayed_size(left), self.displayed_size(right)) {
            (
                DirectoryDisplayedSizeValue::Known(left_value),
                DirectoryDisplayedSizeValue::Known(right_value),
            ) => apply_sort_direction(
                left_value
                    .cmp(&right_value)
                    .then_with(|| compare_entry_names(left, right)),
                self.direction,
            ),
            (DirectoryDisplayedSizeValue::Known(_), DirectoryDisplayedSizeValue::Unknown) => {
                Ordering::Less
            }
            (DirectoryDisplayedSizeValue::Unknown, DirectoryDisplayedSizeValue::Known(_)) => {
                Ordering::Greater
            }
            (DirectoryDisplayedSizeValue::Unknown, DirectoryDisplayedSizeValue::Unknown) => {
                apply_sort_direction(compare_entry_names(left, right), self.direction)
            }
        }
    }

    fn displayed_size(&self, entry: &DirectoryEntry) -> DirectoryDisplayedSizeValue {
        let name = entry.name();
        let summary = self.summaries.summary(name);
        match self.mode {
            ListDirectorySizeDisplayMode::ItemCount => summary
                .map(|summary| summary.direct_child_count as u64)
                .or_else(|| {
                    self.loaded_child_counts
                        .get(name)
                        .map(|count| *count as u64)
                })
                .map(DirectoryDisplayedSizeValue::Known)
                .unwrap_or(DirectoryDisplayedSizeValue::Unknown),
            ListDirectorySizeDisplayMode::RecursiveTotalSize => summary
                .and_then(|summary| summary.recursive_total_size)
                .map(|size| DirectoryDisplayedSizeValue::Known(size.bytes))
                .unwrap_or(DirectoryDisplayedSizeValue::Unknown),
        }
    }
}

fn compare_file_sizes(
    left: &DirectoryEntry,
    right: &DirectoryEntry,
    sort_direction: SortDirection,
) -> Ordering {
    apply_sort_direction(
        left.size()
            .cmp(&right.size())
            .then_with(|| compare_entry_names(left, right)),
        sort_direction,
    )
}

fn compare_entry_names(left: &DirectoryEntry, right: &DirectoryEntry) -> Ordering {
    file_core::compare_entries(
        left,
        right,
        &ScanOptions {
            include_hidden: true,
            revealed_path: None,
            sort_field: SortField::Name,
            sort_direction: SortDirection::Ascending,
            directories_first: false,
        },
    )
}

fn apply_sort_direction(ordering: Ordering, sort_direction: SortDirection) -> Ordering {
    match sort_direction {
        SortDirection::Ascending => ordering,
        SortDirection::Descending => ordering.reverse(),
    }
}
