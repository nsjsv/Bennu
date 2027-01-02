//! 点名路径：用户明确要去的地方（地址栏输入、定位找到的文件）在上一级列表里看得见，哪怕它是
//! 隐藏的。规则本身是 `ScanOptions::includes_entry`；这里管标签的点名怎么换、换了以后哪些已经
//! 列出来的目录要按新规则重读、文件监听要为哪些目录放行隐藏条目的变化。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::task::Task;
use file_core::{is_dot_name, DirectoryEntry, ScanOptions};

use super::FileBrowser;
use crate::model::{BrowserPaneId, Message};

fn is_dot_entry(path: &Path) -> bool {
    path.file_name().is_some_and(is_dot_name)
}

impl FileBrowser {
    /// 窗格活动标签列 `directory` 的规则。扫描都从这里取，同一个目录不论哪条路径去读，列出来的都一样。
    pub(super) fn listing_options(&self, pane_id: BrowserPaneId, directory: &Path) -> ScanOptions {
        self.pane_by_id(pane_id)
            .expect("a directory listing belongs to an existing pane")
            .tab()
            .listing_options(&self.options, &self.folder_displays, directory)
    }

    /// 活动标签改为点名 `path`。不显示隐藏文件时，新旧路径上的隐藏部分有出入的，所在目录的
    /// 列表会多一项或少一项：已经列着的按新规则重读，正在读的重新发起。写在 `.hidden` 里的只有
    /// 读过盘才知道，看列表：点过名的带着隐藏的记号列着，还没列出来的重读一遍就有了。
    pub(super) fn reveal_path(&mut self, path: PathBuf) -> Task<Message> {
        let previous = self.tab_mut().revealed_path.replace(path.clone());
        if self.options.include_hidden || previous.as_ref() == Some(&path) {
            return Task::none();
        }
        let is_hidden = DirectoryEntry::is_hidden;
        let before = previous
            .iter()
            .flat_map(|previous| previous.ancestors())
            .filter(|entry| {
                is_dot_entry(entry) || self.entry_for_path(entry).is_some_and(is_hidden)
            })
            .collect::<HashSet<_>>();
        let after = path
            .ancestors()
            .filter(|entry| is_dot_entry(entry) || self.entry_for_path(entry).is_none_or(is_hidden))
            .collect::<HashSet<_>>();
        let stale_directories = before
            .symmetric_difference(&after)
            .filter_map(|entry| entry.parent())
            .map(Path::to_path_buf)
            .collect::<HashSet<_>>();
        let pane_id = self.active_pane_id();
        Task::batch(
            stale_directories
                .into_iter()
                .map(|directory| self.reload_observed_directory_in_pane(pane_id, &directory))
                .collect::<Vec<_>>(),
        )
    }

    /// 选中点名的 `path`：是隐藏的也列出来，不然什么都没选中，像是没找到。
    pub(super) fn reveal_and_select(&mut self, path: PathBuf) -> Task<Message> {
        let revealed = self.reveal_path(path.clone());
        self.select_path(path);
        revealed
    }

    /// 关掉显示隐藏文件时，各标签开着的那串栏照样看得见，不会剩下一串找不到上级的栏。
    pub(super) fn reveal_open_column_chains(&mut self) {
        for tab in self.panes.iter_mut().flat_map(|pane| pane.tabs.iter_mut()) {
            tab.revealed_path = tab.deepest_open_column_directory.clone();
        }
    }

    /// 列着点名隐藏条目的目录（只看可见窗格）。它们的监听要放行隐藏条目的变化，留给各标签
    /// 按自己的规则取舍：几个窗格在同一目录点名了不同的隐藏条目也不会漏。
    pub(super) fn directories_listing_revealed_entries(&self) -> HashSet<&Path> {
        self.pane_layout
            .visible_pane_ids()
            .into_iter()
            .filter_map(|pane_id| self.pane_by_id(pane_id))
            .filter_map(|pane| pane.tab().revealed_path.as_deref())
            .flat_map(Path::ancestors)
            .filter(|entry| is_dot_entry(entry))
            .filter_map(Path::parent)
            .collect()
    }
}
