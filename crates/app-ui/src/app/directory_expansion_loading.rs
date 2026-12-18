use crate::task::Task;
use file_core::DirectoryDiscoveryBatch;

use super::entry_changes::apply_to_expanded_directory;
use super::listing_order::ListingOrder;
use super::FileBrowser;
use crate::model::{
    DirectoryEntrySnapshot, DirectoryExpansionLoadContext, DirectoryLoadFailure, EntryEdit,
    ExpandedDirectory, ExpandedDirectoryLoadRequest, ExpandedDirectoryStatus, ListingSource,
    Message,
};

impl FileBrowser {
    pub(super) fn accept_expanded_directory_discovery_batch(
        &mut self,
        request: ExpandedDirectoryLoadRequest,
        batch: DirectoryDiscoveryBatch,
    ) -> Task<Message> {
        if matches!(
            &request.context,
            DirectoryExpansionLoadContext::IconGrid { .. }
        ) {
            return self.accept_icon_grid_directory_discovery_batch(request, batch);
        }
        let mut entries = batch
            .entries
            .iter()
            .map(file_core::DiscoveredDirectoryEntry::display_entry)
            .collect::<Vec<_>>();
        file_core::sort_entries(&mut entries, &self.options);
        let Some(load_owner) = self.browser_tree_load_owner(&request) else {
            return Task::none();
        };
        let pane_id = load_owner.pane_id();
        let Some(expanded) = self
            .pane_by_id_mut(pane_id)
            .and_then(|pane| pane.tab_mut().expanded_directories.get_mut(&request.path))
        else {
            return Task::none();
        };
        // 分批只填第一次加载的空列表；刷新中的旧条目等结果落地整体替换。
        if !expanded_load_request_matches_directory(&request, expanded)
            || expanded.status.has_listing()
        {
            return Task::none();
        }
        expanded.entries.make_mut().extend(entries);
        Task::none()
    }

    pub(super) fn accept_expanded_directory_discovery(
        &mut self,
        request: ExpandedDirectoryLoadRequest,
        prebuilt: Result<crate::model::PrebuiltDirectoryDiscovery, DirectoryLoadFailure>,
    ) -> Task<Message> {
        if matches!(
            &request.context,
            DirectoryExpansionLoadContext::IconGrid { .. }
        ) {
            let entries = prebuilt.map(|prebuilt| prebuilt.display_entries);
            return self.accept_icon_grid_directory_entries(request, entries);
        }
        let entries = prebuilt.map(|prebuilt| {
            (
                prebuilt.display_entries,
                Some(prebuilt.source),
                prebuilt.replacement,
            )
        });
        self.accept_expanded_directory_entries(request, entries)
    }

    #[cfg(test)]
    pub(super) fn accept_complete_expanded_directory_fixture(
        &mut self,
        request: ExpandedDirectoryLoadRequest,
        scan: Result<file_core::DirectoryScan, DirectoryLoadFailure>,
    ) -> Task<Message> {
        if matches!(
            &request.context,
            DirectoryExpansionLoadContext::IconGrid { .. }
        ) {
            return self
                .accept_icon_grid_directory_entries(request, scan.map(|scan| scan.entries.into()));
        }
        self.accept_expanded_directory_entries(
            request,
            scan.map(|scan| (scan.entries.into(), None, None)),
        )
    }

    fn accept_expanded_directory_entries(
        &mut self,
        request: ExpandedDirectoryLoadRequest,
        entries: Result<
            (
                DirectoryEntrySnapshot,
                Option<ListingSource>,
                Option<EntryEdit>,
            ),
            DirectoryLoadFailure,
        >,
    ) -> Task<Message> {
        let Some(load_owner) = self.browser_tree_load_owner(&request) else {
            return Task::none();
        };
        let pane_id = load_owner.pane_id();
        let options = self.listing_options(pane_id);
        let loaded_path = request.path.clone();
        let loaded_successfully = entries.is_ok();
        let mut loaded_child_count = None;
        let pending_failure = {
            let Some(tab) = self.pane_by_id_mut(pane_id).map(|pane| pane.tab_mut()) else {
                return Task::none();
            };
            if !tab
                .expanded_directories
                .get(&request.path)
                .is_some_and(|expanded| expanded_load_request_matches_directory(&request, expanded))
            {
                return Task::none();
            }
            let queued_changes =
                tab.take_changes_queued_during_scan(&request.path, request.generation);
            let expanded = tab
                .expanded_directories
                .get_mut(&request.path)
                .expect("the load request matched this directory");
            expanded.load_context = None;

            match entries {
                Ok((entries, source, replacement)) => {
                    expanded.entries = entries;
                    expanded.listing_source = source;
                    tab.selected_paths.follow_replacement(
                        &request.path,
                        &expanded.entries,
                        replacement.as_ref(),
                    );
                    // 扫描读到的是启动那一刻的磁盘，期间到达的变化排在队里，落地后补上。
                    if !queued_changes.is_empty() {
                        apply_to_expanded_directory(
                            tab,
                            &request.path,
                            &queued_changes,
                            &ListingOrder::as_scanned(&options),
                        );
                    }
                    let expanded = tab
                        .expanded_directories
                        .get_mut(&request.path)
                        .expect("a replayed change never removes its own directory");
                    expanded.directory_order_phase =
                        super::navigation::directory_order_phase_after_collection(
                            &options,
                            &expanded.entries,
                        );
                    expanded.status = ExpandedDirectoryStatus::Loaded;
                    loaded_child_count = Some(expanded.entries.len());
                    None
                }
                Err(failure) => {
                    expanded.entries = Default::default();
                    expanded.listing_source = None;
                    expanded.load_cancel = None;
                    expanded.status = if failure == DirectoryLoadFailure::AccessDenied {
                        ExpandedDirectoryStatus::AccessDenied
                    } else {
                        ExpandedDirectoryStatus::Error
                    };
                    Some(failure)
                }
            }
        };

        if let Some(loaded_child_count) = loaded_child_count {
            self.remember_loaded_list_directory_children(&request.path, loaded_child_count);
            let gone = self
                .pane_by_id(pane_id)
                .and_then(|pane| pane.tab().expanded_directories.get(&request.path))
                .map(|expanded| {
                    self.interaction_targets_missing_from(&request.path, &expanded.entries)
                })
                .unwrap_or_default();
            self.release_interactions_targeting(|target| gone.iter().any(|path| path == target));
        }
        if let Some(failure) = pending_failure {
            self.accept_expanded_directory_load_failure(pane_id, &request.path, failure);
        }
        // 列表视图按大小排时：这一份按文件夹大小整表排；它自己在上级列表里显示的项目数也知道了，挪一下。
        let folder_sizes = match self.pane_by_id(pane_id).and_then(|pane| {
            Some(
                pane.tab()
                    .expanded_directories
                    .get(&loaded_path)?
                    .load_generation,
            )
        }) {
            Some(load_generation) => {
                self.resort_by_folder_sizes(&crate::model::DirectoryMetadataLoadContext::Expanded {
                    pane_id,
                    path: loaded_path.clone(),
                    load_generation,
                })
            }
            None => Task::none(),
        };
        self.reposition_folder_by_size(&loaded_path);
        if pane_id != self.active_pane_id() {
            return Task::batch([
                folder_sizes,
                self.clamp_pane_viewports(&[pane_id]),
                self.schedule_visible_list_directory_summaries_for_pane(pane_id),
                self.schedule_visible_directory_metadata(pane_id, None),
            ]);
        }
        let pending_keyboard_focus = self.complete_pending_keyboard_column_focus(&loaded_path);
        let expansion_follow = if load_owner.advances_list_follow() {
            self.advance_list_expansion_follow(loaded_successfully)
        } else {
            Task::none()
        };
        let view_switch_reveal = self.complete_pending_selection_reveal(&loaded_path);
        let command = self.focus_created_entry_for_rename();
        Task::batch([
            folder_sizes,
            pending_keyboard_focus,
            expansion_follow,
            view_switch_reveal,
            command,
            self.clamp_pane_viewports(&[pane_id]),
            self.schedule_visible_list_directory_summaries_for_pane(pane_id),
            self.schedule_visible_directory_metadata(pane_id, None),
            self.schedule_thumbnail_refresh(),
            self.remeasure_active_file_drop_layout(),
        ])
    }
    fn browser_tree_load_owner(
        &self,
        request: &ExpandedDirectoryLoadRequest,
    ) -> Option<BrowserTreeLoadOwner> {
        match &request.context {
            DirectoryExpansionLoadContext::BrowserTree { pane_id } => {
                Some(BrowserTreeLoadOwner::Persistent(*pane_id))
            }
            DirectoryExpansionLoadContext::ListFollow { pane_id, .. }
                if self.list_expansion_follow_request_is_current(request) =>
            {
                Some(BrowserTreeLoadOwner::ListFollow(*pane_id))
            }
            DirectoryExpansionLoadContext::ListFollow { .. }
            | DirectoryExpansionLoadContext::IconGrid { .. } => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BrowserTreeLoadOwner {
    Persistent(crate::model::BrowserPaneId),
    ListFollow(crate::model::BrowserPaneId),
}

impl BrowserTreeLoadOwner {
    fn pane_id(self) -> crate::model::BrowserPaneId {
        match self {
            Self::Persistent(pane_id) | Self::ListFollow(pane_id) => pane_id,
        }
    }

    fn advances_list_follow(self) -> bool {
        matches!(self, Self::ListFollow(_))
    }
}

fn expanded_load_request_matches_directory(
    request: &ExpandedDirectoryLoadRequest,
    expanded: &ExpandedDirectory,
) -> bool {
    request.generation == expanded.load_generation
        && expanded.load_context.as_ref() == Some(&request.context)
}
