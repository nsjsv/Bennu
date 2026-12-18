//! 整表重排都在后台做（`resort_listing_command`），排好的快照回来时列表还是排之前那一版才换上；期间
//! 列表又变了就拿现在的再排一次。两种时候要整表排：
//! - 按大小、时间排序的列表要等全部文件信息补齐才能定顺序，补齐后排一次；
//! - 列表视图按大小排时文件夹按显示的大小排：列表刚读完（读目录时只按名字）、换了大小的显示方式。
//!   之后某个文件夹的大小算出来、变了，只挪它一个（`reposition_folder_by_size`）。

use std::collections::HashMap;
use std::path::Path;

use crate::task::Task;

use super::listing_order::ListingOrder;
use super::FileBrowser;
use crate::commands::{resort_listing_command, ResortedListing};
use crate::model::{
    DirectoryEntrySnapshot, DirectoryMetadataLoadContext, DirectoryOrderPhase,
    ExpandedDirectoryStatus, ListingResortRequest, Message, ResortReason,
};

impl FileBrowser {
    /// 等文件信息的那次请求补完了：列表在等的正是它就交给后台重排。
    pub(super) fn resort_when_metadata_ready(
        &mut self,
        context: &DirectoryMetadataLoadContext,
        request_generation: u64,
    ) -> Task<Message> {
        match self.metadata_resort(context, request_generation) {
            Some((request, entries, order)) => resort_listing_command(request, entries, order),
            None => Task::none(),
        }
    }

    /// 要重排的话：请求、此刻的列表、排序规则。只有还在等这次请求、有列表来源的列表才排。
    pub(super) fn metadata_resort(
        &self,
        context: &DirectoryMetadataLoadContext,
        request_generation: u64,
    ) -> Option<(ListingResortRequest, DirectoryEntrySnapshot, ListingOrder)> {
        let (entries, phase) = self.resort_target(context)?;
        let DirectoryOrderPhase::WaitingForMetadata {
            request_generation: expected,
            field,
            direction,
        } = phase
        else {
            return None;
        };
        if expected != request_generation {
            return None;
        }
        let mut order = self.listing_order(context)?;
        order.sort_by(field, direction);
        let request = ListingResortRequest {
            context: context.clone(),
            base_revision: entries.revision(),
            reason: ResortReason::MetadataReady {
                request_generation,
                field,
                direction,
            },
        };
        Some((request, entries.clone(), order))
    }

    /// 列表视图按大小排时把 `context` 那份列表按文件夹显示的大小整表排（刚读完时）。
    pub(super) fn resort_by_folder_sizes(
        &mut self,
        context: &DirectoryMetadataLoadContext,
    ) -> Task<Message> {
        match self.folder_size_resort(context) {
            Some((request, entries, order)) => resort_listing_command(request, entries, order),
            None => Task::none(),
        }
    }

    /// 换了文件夹大小的显示方式：每个窗格里按大小排的列表都按新的大小整表排。
    pub(super) fn resort_all_by_folder_sizes(&mut self) -> Task<Message> {
        let contexts = self.listing_contexts();
        Task::batch(
            contexts
                .iter()
                .map(|context| self.resort_by_folder_sizes(context))
                .collect::<Vec<_>>(),
        )
    }

    /// 测试里当场把按文件夹大小的整表排做完（和后台排的是同一个函数）。
    #[cfg(test)]
    pub(super) fn resort_all_by_folder_sizes_now(&mut self) {
        for context in self.listing_contexts() {
            if let Some((request, entries, order)) = self.folder_size_resort(&context) {
                let sorted = crate::commands::resorted_listing(&entries, &order, request.reason);
                drop(self.accept_listing_resorted(request, sorted));
            }
        }
    }

    /// 每个窗格活动标签里的列表：根层和展开的子目录。
    fn listing_contexts(&self) -> Vec<DirectoryMetadataLoadContext> {
        self.panes
            .iter()
            .flat_map(|pane| {
                let tab = pane.tab();
                let root = tab
                    .current_directory()
                    .map(|path| DirectoryMetadataLoadContext::Root {
                        pane_id: pane.id,
                        path: path.to_path_buf(),
                        collection_generation: pane.directory_load_generation,
                    });
                let expanded = tab.expanded_directories.iter().map(|(path, expanded)| {
                    DirectoryMetadataLoadContext::Expanded {
                        pane_id: pane.id,
                        path: path.clone(),
                        load_generation: expanded.load_generation,
                    }
                });
                root.into_iter().chain(expanded).collect::<Vec<_>>()
            })
            .collect()
    }

    pub(super) fn folder_size_resort(
        &self,
        context: &DirectoryMetadataLoadContext,
    ) -> Option<(ListingResortRequest, DirectoryEntrySnapshot, ListingOrder)> {
        let (entries, _) = self.resort_target(context)?;
        let order = self
            .listing_order(context)
            .filter(ListingOrder::sorts_by_folder_size)?;
        let request = ListingResortRequest {
            context: context.clone(),
            base_revision: entries.revision(),
            reason: ResortReason::FolderSizes,
        };
        Some((request, entries.clone(), order))
    }

    /// 后台排好回来：列表还是排之前那一版（按文件信息排的还在等这次请求）才换上：顺序变了、条目没变，
    /// 选中按新旧位置平移，状态栏合计照用。版本变了就拿现在的再排一次。
    pub(super) fn accept_listing_resorted(
        &mut self,
        request: ListingResortRequest,
        sorted: Option<ResortedListing>,
    ) -> Task<Message> {
        let Some((entries, phase)) = self.resort_target(&request.context) else {
            return Task::none();
        };
        if let ResortReason::MetadataReady {
            request_generation, ..
        } = request.reason
        {
            let still_waiting = matches!(
                phase,
                DirectoryOrderPhase::WaitingForMetadata { request_generation: waiting, .. }
                    if waiting == request_generation
            );
            if !still_waiting {
                return Task::none();
            }
        }
        if entries.revision() != request.base_revision {
            return match request.reason {
                ResortReason::MetadataReady {
                    request_generation, ..
                } => self.resort_when_metadata_ready(&request.context, request_generation),
                ResortReason::FolderSizes => self.resort_by_folder_sizes(&request.context),
            };
        }
        let Some(sorted) = sorted else {
            return Task::none();
        };
        let derivations = self.selection_derivations_before_edit();
        let pane_id = request.context.pane_id();
        let Some(pane) = self.pane_by_id_mut(pane_id) else {
            return Task::none();
        };
        pane.directory_totals
            .follow_reorder(request.base_revision, sorted.entries.revision());
        let tab = pane.tab_mut();
        tab.selected_paths.follow_reorder(
            request.base_revision,
            &sorted.entries,
            &sorted.new_to_old,
        );
        tab.root_groups.follow_reorder(
            request.base_revision,
            sorted.entries.revision(),
            &sorted.new_to_old,
        );
        let ready = match request.reason {
            ResortReason::MetadataReady {
                field, direction, ..
            } => Some(DirectoryOrderPhase::Ready { field, direction }),
            ResortReason::FolderSizes => None,
        };
        match &request.context {
            DirectoryMetadataLoadContext::Root { .. } => {
                tab.entries = sorted.entries;
                if let Some(ready) = ready {
                    tab.directory_order_phase = ready;
                }
            }
            DirectoryMetadataLoadContext::Expanded { path, .. } => {
                let Some(expanded) = tab.expanded_directories.get_mut(path) else {
                    return Task::none();
                };
                expanded.entries = sorted.entries;
                if let Some(ready) = ready {
                    expanded.directory_order_phase = ready;
                }
            }
        }
        self.follow_selection_derivations(derivations, &HashMap::new());
        self.entries_replaced();
        if ready.is_some()
            && matches!(request.context, DirectoryMetadataLoadContext::Root { .. })
            && pane_id == self.active_pane_id()
        {
            crate::startup_trace::mark_once("initial_directory_requested_sort_ready");
            crate::startup_trace::mark_once("initial_directory_ready");
        }
        // 条目元数据从 Pending 落地为真实值，缩略图缓存 key 随之漂移；换了顺序后用新条目重新调度，
        // 否则缩略图要等悬停、滚动才出现。
        self.schedule_thumbnail_refresh_for_pane(pane_id)
    }

    /// `context` 那份列表的排序规则（和合进变化、挪文件夹用的同一个）。
    pub(super) fn listing_order(
        &self,
        context: &DirectoryMetadataLoadContext,
    ) -> Option<ListingOrder> {
        let pane = self.pane_by_id(context.pane_id())?;
        let directory: &Path = match context {
            DirectoryMetadataLoadContext::Root { path, .. }
            | DirectoryMetadataLoadContext::Expanded { path, .. } => path,
        };
        Some(ListingOrder::for_listing(
            pane.tab(),
            &self.listing_options(context.pane_id()),
            &self.list_directory_summary_cache,
            self.user_config.list_directory_size_display_mode,
            directory,
        ))
    }

    /// `context` 说的那份列表（还是那次读的、读完了）和它的排序状态。
    fn resort_target(
        &self,
        context: &DirectoryMetadataLoadContext,
    ) -> Option<(&DirectoryEntrySnapshot, DirectoryOrderPhase)> {
        let pane = self.pane_by_id(context.pane_id())?;
        let tab = pane.tab();
        match context {
            DirectoryMetadataLoadContext::Root {
                path,
                collection_generation,
                ..
            } => (tab.current_directory() == Some(path.as_path())
                && *collection_generation == pane.directory_load_generation)
                .then_some((&tab.entries, tab.directory_order_phase)),
            DirectoryMetadataLoadContext::Expanded {
                path,
                load_generation,
                ..
            } => tab
                .expanded_directories
                .get(path)
                .filter(|expanded| {
                    expanded.load_generation == *load_generation
                        && matches!(expanded.status, ExpandedDirectoryStatus::Loaded)
                })
                .map(|expanded| (&expanded.entries, expanded.directory_order_phase)),
        }
    }
}
