//! 读文件夹的时候它又变了几万项（正往里复制）：读完先在后台把这些补进读到的列表再换上，补的工夫又来的接着排。界面
//! 线程只补剩下的零头（`replay_changes_queued_during_current_scan`）。
//!
//! 补完就像晚一点才开始读的：读的时候没了的文件夹，展开着的由它自己的监视器收走，和平常重读一样。

use std::path::Path;

use file_core::ResolvedEntryChange;

use super::entry_changes::edit_listing;
use super::listing_order::ListingOrder;
use super::FileBrowser;
use crate::model::{BrowserPaneId, DirectoryEntrySnapshot, PrebuiltDirectoryDiscovery};
use crate::root_groups::RootGroupsRequest;

/// 这么多以内的落地时就地补，不到一帧。
const LEFT_FOR_LANDING: usize = 1_000;

/// 要补进读到的列表里的变化。
pub(super) struct ScanCatchUp {
    changes: Vec<ResolvedEntryChange>,
    order: ListingOrder,
    /// 正显示着、要被换掉的那份。
    shown: DirectoryEntrySnapshot,
    root_groups: Option<RootGroupsRequest>,
}

impl ScanCatchUp {
    pub(super) fn apply(self, mut read: PrebuiltDirectoryDiscovery) -> PrebuiltDirectoryDiscovery {
        let listing = &mut read.display_entries;
        edit_listing(listing, &mut read.source, &self.changes, &self.order);
        if read.replacement.is_some() {
            read.replacement = Some(read.display_entries.replacing(&self.shown));
        }
        read.with_root_groups(self.root_groups)
    }
}

impl FileBrowser {
    /// `directory` 这次读（`scan_generation`）的时候排了太多变化：取走，去后台补。
    pub(super) fn take_scan_catch_up(
        &mut self,
        pane_id: BrowserPaneId,
        directory: &Path,
        scan_generation: u64,
    ) -> Option<ScanCatchUp> {
        let tab = self.pane_by_id(pane_id)?.tab();
        if tab.queued_during_scan(directory, scan_generation) <= LEFT_FOR_LANDING {
            return None;
        }
        let (shown, root_groups) = if tab.current_directory() == Some(directory) {
            (tab.entries.clone(), self.root_groups_request(pane_id))
        } else {
            let expanded = tab.expanded_directories.get(directory)?;
            (expanded.entries.clone(), None)
        };
        let order = ListingOrder::as_scanned(&self.listing_options(pane_id, directory));
        let tab = self.pane_by_id_mut(pane_id)?.tab_mut();
        Some(ScanCatchUp {
            changes: tab.take_changes_queued_during_scan(directory, scan_generation),
            order,
            shown,
            root_groups,
        })
    }
}
