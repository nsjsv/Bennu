use crate::task::Task;
use file_core::DirectoryDiscoveryBatch;

use super::entry_changes::apply_to_expanded_directory;
use super::listing_order::ListingOrder;
use super::FileBrowser;
use crate::model::{
    DirectoryEntrySnapshot, DirectoryLoadFailure, EntryEdit, ExpandedDirectoryLoadRequest,
    ExpandedDirectoryStatus, ListingSource, Message,
};

impl FileBrowser {
    /// 同 [`Self::directory_load_is_current`]，问的是展开的文件夹。
    fn expanded_directory_load_is_current(&self, request: &ExpandedDirectoryLoadRequest) -> bool {
        self.pane_by_id(request.pane_id)
            .and_then(|pane| pane.tab().expanded_directories.get(&request.path))
            .is_some_and(|expanded| expanded.load_generation == request.generation)
    }

    pub(super) fn accept_expanded_directory_discovery_batch(
        &mut self,
        request: ExpandedDirectoryLoadRequest,
        batch: DirectoryDiscoveryBatch,
    ) -> Task<Message> {
        if !self.expanded_directory_load_is_current(&request) {
            return Task::none();
        }
        let options = self.listing_options(request.pane_id, &request.path);
        let mut entries = batch
            .entries
            .iter()
            .map(file_core::DiscoveredDirectoryEntry::display_entry)
            .collect::<Vec<_>>();
        file_core::sort_entries(&mut entries, &options);
        let expanded = self
            .pane_by_id_mut(request.pane_id)
            .and_then(|pane| pane.tab_mut().expanded_directories.get_mut(&request.path))
            .expect("the load request matched this directory");
        // 分批只填第一次加载的空列表；刷新中的旧条目等结果落地整体替换。
        if !expanded.status.has_listing() {
            expanded.entries.make_mut().extend(entries);
        }
        Task::none()
    }

    pub(super) fn accept_expanded_directory_discovery(
        &mut self,
        request: ExpandedDirectoryLoadRequest,
        prebuilt: Result<crate::model::PrebuiltDirectoryDiscovery, DirectoryLoadFailure>,
    ) -> Task<Message> {
        let prebuilt = match prebuilt {
            Ok(prebuilt) => prebuilt,
            Err(failure) => return self.accept_expanded_directory_entries(request, Err(failure)),
        };
        let (pane_id, generation) = (request.pane_id, request.generation);
        if let Some(catch_up) = self.take_scan_catch_up(pane_id, &prebuilt.path, generation) {
            return Task::perform(async move { catch_up.apply(prebuilt) }, |prebuilt| {
                Message::ExpandedDirectoryEntriesReady(request, Ok(prebuilt))
            });
        }
        let entries = (
            prebuilt.display_entries,
            Some(prebuilt.source),
            prebuilt.replacement,
        );
        self.accept_expanded_directory_entries(request, Ok(entries))
    }

    #[cfg(test)]
    pub(super) fn accept_complete_expanded_directory_fixture(
        &mut self,
        request: ExpandedDirectoryLoadRequest,
        scan: Result<file_core::DirectoryScan, DirectoryLoadFailure>,
    ) -> Task<Message> {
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
        if !self.expanded_directory_load_is_current(&request) {
            return Task::none();
        }
        let pane_id = request.pane_id;
        let options = self.listing_options(pane_id, &request.path);
        let loaded_path = request.path.clone();
        let mut loaded_child_count = None;
        let pending_failure = {
            let tab = self
                .pane_by_id_mut(pane_id)
                .expect("the load request matched this pane")
                .tab_mut();
            let queued_changes =
                tab.take_changes_queued_during_scan(&request.path, request.generation);
            let expanded = tab
                .expanded_directories
                .get_mut(&request.path)
                .expect("the load request matched this directory");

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
            self.clamp_pane_viewports(&[pane_id]);
            return Task::batch([
                folder_sizes,
                self.schedule_visible_list_directory_summaries_for_pane(pane_id),
                self.schedule_visible_directory_metadata(pane_id, None),
            ]);
        }
        let pending_keyboard_focus = self.complete_pending_keyboard_column_focus(&loaded_path);
        let awaited = self.look_for_awaited_entries();
        self.clamp_pane_viewports(&[pane_id]);
        Task::batch([
            folder_sizes,
            pending_keyboard_focus,
            awaited,
            self.schedule_visible_list_directory_summaries_for_pane(pane_id),
            self.schedule_visible_directory_metadata(pane_id, None),
            self.schedule_thumbnail_refresh(),
        ])
    }
}
