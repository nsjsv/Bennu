//! 按大小排时每一项占最大的那个几成：列表里的数下面画一条那么长的细线（[`tondo_ui::share_line`]），谁占地方一眼看得出。

use file_core::{DirectoryEntry, DirectoryMetadataAvailability, FileKind, SortField};

use super::FileBrowser;
use crate::model::{BrowserPaneId, ListDirectorySizeDisplayMode};

/// 一份列表里最大的那一项有多大。
#[derive(Clone, Copy)]
pub(crate) struct Largest(u64);

impl FileBrowser {
    /// 窗格 `pane` 列着的最大的有多大；不按大小排、还没排好、都是空的没有。排好的列表里最大的在两头，不一个个看。
    pub(crate) fn largest_listed(&self, pane: BrowserPaneId) -> Option<Largest> {
        let tab = self.pane_tab(pane);
        let by_size = self.root_sort(&tab.location).field == SortField::Size;
        if !by_size || tab.location.search().is_some() || !tab.directory_order_phase.is_ready() {
            return None;
        }
        let entries = &tab.entries[..];
        let folders = entries.partition_point(|entry| entry.kind() == FileKind::Directory);
        let (folders, files) = entries.split_at(folders);
        // 还没算出多大的排在最后。
        let ends = [folders, files].map(|sorted| {
            let known = sorted.partition_point(|entry| self.listed_bytes(entry).is_some());
            let known = &sorted[..known];
            [known.first(), known.last()]
        });
        let sizes = ends.as_flattened().iter().flatten();
        let largest = sizes.filter_map(|entry| self.listed_bytes(entry)).max()?;
        (largest > 0).then_some(Largest(largest))
    }

    /// `entry` 有最大的那个几成大。展开的文件夹里可能有更大的，画满。
    pub(crate) fn share_of(&self, Largest(largest): Largest, entry: &DirectoryEntry) -> f32 {
        let bytes = self.listed_bytes(entry).unwrap_or(0);
        (bytes as f64 / largest as f64).min(1.0) as f32
    }

    /// 大小那一列写的是多少字节；写的是有几项的、还没读到的没有。
    fn listed_bytes(&self, entry: &DirectoryEntry) -> Option<u64> {
        if entry.kind() != FileKind::Directory {
            let metadata = entry.metadata();
            let read = metadata.filesystem_availability == DirectoryMetadataAvailability::Complete;
            return read.then_some(metadata.len);
        }
        match self.user_config.list_directory_size_display_mode {
            ListDirectorySizeDisplayMode::ItemCount => None,
            ListDirectorySizeDisplayMode::RecursiveTotalSize => {
                let cache = &self.list_directory_summary_cache;
                let summary = cache.summary_for_path(entry.path())?;
                Some(summary.recursive_total_size?.bytes)
            }
        }
    }
}

#[cfg(test)]
#[path = "size_shares_tests.rs"]
mod tests;
