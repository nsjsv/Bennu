//! 根层分组键的来去（键本身见 `root_groups`）：读目录时每来一批只给这批算，读完时加载任务给最终
//! 列表算好；换了分组方式、补到了文件信息（按大小、日期分组）、过了零点（日期分组）时 update 出口
//! 发现对不上，交给后台重算。

use crate::task::Task;

use super::FileBrowser;
use crate::model::{BrowserPaneId, BrowserViewMode, Message};
use crate::root_groups::{RootGroupKeys, RootGroupsRequest};
use crate::transfer_placeholder_view::root_grouping::RootGrouping;

impl FileBrowser {
    /// 窗格根层此刻要不要分组、按什么分。分组只在列表、图标视图的根层（不在搜索结果里）。
    pub(super) fn root_groups_request(&self, pane_id: BrowserPaneId) -> Option<RootGroupsRequest> {
        let tab = self.pane_by_id(pane_id)?.tab();
        if !matches!(
            tab.view_mode(),
            BrowserViewMode::List | BrowserViewMode::Icons | BrowserViewMode::Gallery
        ) {
            return None;
        }
        let grouping = RootGrouping::for_pane_root(self, &tab.location)?;
        Some(RootGroupsRequest {
            spec: grouping.key_spec(),
            now: grouping.now,
            metadata_revision: self.entry_metadata_revision,
        })
    }

    /// 可见窗格里分组键对不上、又没在算的：交给后台整份算一遍。update 出口调。
    pub(super) fn compute_stale_root_groups(&mut self) -> Task<Message> {
        Task::batch(self.stale_root_groups().into_iter().map(|(pane_id, job)| {
            // 和读目录后排序、建索引一样在后台执行器上做（逐个看名字、大小，不碰磁盘）。
            Task::perform(async move { job.compute() }, move |keys| {
                Message::RootGroupKeysComputed(pane_id, keys)
            })
        }))
    }

    fn stale_root_groups(&self) -> Vec<(BrowserPaneId, RootGroupsJob)> {
        self.pane_layout
            .visible_pane_ids()
            .into_iter()
            .filter_map(|pane_id| {
                let request = self.root_groups_request(pane_id)?;
                let tab = self.pane_by_id(pane_id)?.tab();
                // 读目录的过程中键跟着一批批追加（`follow_discovery_batch`），读完时加载任务会一起
                // 算好；中途不交给后台（后台拿着列表时，下一批追加只能整份复制）。
                if tab.directory_collection_phase.is_discovering() {
                    return None;
                }
                tab.root_groups
                    .start_compute(&tab.entries, request.spec, request.metadata_revision)
                    .then(|| {
                        (
                            pane_id,
                            RootGroupsJob {
                                request,
                                entries: tab.entries.clone(),
                            },
                        )
                    })
            })
            .collect()
    }

    /// 读目录时列表末尾来了一批：只给这批算键，读的过程中一直按组显示。第一批之前列表是空的，这批
    /// 就是全部，当场算也只和这批一样大。读的中途换了分组方式时键对不上，等读完加载任务算好的。
    pub(super) fn follow_discovery_batch(
        &mut self,
        pane_id: BrowserPaneId,
        old_revision: u64,
        appended: usize,
    ) {
        let Some(request) = self.root_groups_request(pane_id) else {
            return;
        };
        let Some(tab) = self.pane_by_id(pane_id).map(|pane| pane.tab()) else {
            return;
        };
        if tab.entries.len() == appended {
            tab.root_groups.accept(request.compute(&tab.entries));
        } else {
            tab.root_groups
                .follow_append(&tab.entries, old_revision, appended);
        }
    }

    /// 算好了：还是那份列表才换上（列表又变了时 update 出口会再要一次）。
    pub(super) fn accept_root_group_keys(
        &mut self,
        pane_id: BrowserPaneId,
        keys: RootGroupKeys,
    ) -> Task<Message> {
        if let Some(tab) = self.pane_by_id(pane_id).map(|pane| pane.tab()) {
            if keys.revision() == tab.entries.revision() {
                tab.root_groups.accept(keys);
            }
        }
        Task::none()
    }

    /// 测试里当场把要算的算完（和后台算的是同一个函数）。
    #[cfg(test)]
    pub(crate) fn compute_root_groups_now(&mut self) {
        for (pane_id, job) in self.stale_root_groups() {
            drop(self.accept_root_group_keys(pane_id, job.compute()));
        }
    }
}

/// 交给后台算的一份。
struct RootGroupsJob {
    request: RootGroupsRequest,
    entries: crate::model::DirectoryEntrySnapshot,
}

impl RootGroupsJob {
    fn compute(self) -> RootGroupKeys {
        self.request.compute(&self.entries)
    }
}

#[cfg(test)]
#[path = "root_group_keys_tests.rs"]
mod tests;
