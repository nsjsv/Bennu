use std::collections::HashMap;
use std::path::Path;

use file_core::{DirectoryEntry, DirectoryMetadataRequirement, DirectoryMetadataResolution};
use crate::task::Task;

use super::global_error::GlobalErrorSource;
use super::FileBrowser;
use crate::commands::{load_directory_metadata_command, ListingScope, MetadataTargets};
use crate::model::{
    BrowserPaneId, BrowserViewMode, DirectoryEntrySnapshot, DirectoryMetadataLoadContext,
    DirectoryMetadataLoadFailure, DirectoryMetadataLoadRequest, ExpandedDirectory,
    ExpandedDirectoryStatus, ListColumnKind, ListingSource, Message, SelectionChange,
};
use crate::thumbnail_cache::ColumnViewport;

struct DirectoryMetadataDemandSource {
    context: DirectoryMetadataLoadContext,
    source: ListingSource,
    entries: DirectoryEntrySnapshot,
    /// 按要求的顺序（大小、时间）排好了：文件信息都齐了，不用再整份要。
    order_ready: bool,
    cancellation: tokio_util::sync::CancellationToken,
    targets: Vec<DirectoryEntry>,
}

impl FileBrowser {
    pub(super) fn clear_directory_metadata_demands_for_pane(&mut self, pane_id: BrowserPaneId) {
        self.directory_metadata_in_flight.forget_pane(pane_id);
    }

    pub(super) fn schedule_visible_directory_metadata(
        &mut self,
        pane_id: BrowserPaneId,
        viewport_override: Option<ColumnViewport>,
    ) -> Task<Message> {
        self.ensure_expanded_metadata_cancellation_tokens(pane_id);
        // 选中统计的大小需求与视图模式无关,借同一入口调度:目录加载、
        // 滚动等既有触发点由此自动覆盖选中条目。
        let selected_demand = self.schedule_selected_directory_metadata(pane_id);
        let visible_demand =
            self.schedule_list_visible_directory_metadata(pane_id, viewport_override);
        // 可见行、选中的先发：它们是小请求，不用等整个目录补完。
        let displayed_demand = self.schedule_displayed_directory_metadata(pane_id);
        Task::batch([selected_demand, visible_demand, displayed_demand])
    }

    /// 选中条目的文件系统元数据 demand:底部统计栏要显示选中文件的真实
    /// 大小,而可见范围 demand 只覆盖视口内且相关列可见的行。选中的文件
    /// 一律纳入,覆盖三种视图:直接条目走 Root,列表/多栏/图标的展开子
    /// 条目走 Expanded。是否真的发起由 in-flight 去重决定,重复调度安全。
    ///
    /// 按下标选的一批（全选、Shift 范围、框选，在某份列表里）整批交给后台挑出还缺信息的，界面线程只
    /// 记下标，不逐个复制条目、不逐个看：重读目录后全选的 10 万项要全部重新补。按路径记的逐个找。
    fn schedule_selected_directory_metadata(&mut self, pane_id: BrowserPaneId) -> Task<Message> {
        // 元数据按目录的扫描结果补齐；回收站条目来自回收站列表，没有可补的。
        let Some((pane, current_directory)) = self
            .pane_view(pane_id)
            .and_then(|pane| Some((pane, pane.current_directory()?)))
        else {
            return Task::none();
        };
        // 条目和上次一样时只找之后新加进来的选中项（拿掉的不用补）；否则全部。
        let lookup = self.selection_lookup_fingerprint(pane);
        let mark = pane.selected_paths.mark();
        let added = self
            .directory_metadata_in_flight
            .selected_demand(pane_id)
            .filter(|(previous_lookup, _)| *previous_lookup == lookup)
            .and_then(|(_, previous_mark)| pane.selected_paths.changes_since(previous_mark));
        let mut batches: Vec<(&DirectoryEntrySnapshot, Vec<u32>)> = Vec::new();
        let mut selected: Vec<&Path> = Vec::new();
        match added {
            Some(changes) => {
                for change in changes {
                    match change {
                        SelectionChange::Added(path) => selected.push(path),
                        SelectionChange::AddedIndices { entries, indices } => {
                            batches.push((entries, indices.clone()));
                        }
                        SelectionChange::Removed(_) | SelectionChange::RemovedIndices { .. } => {}
                    }
                }
            }
            None => {
                for (entries, indices) in pane.selected_paths.listing_indices() {
                    batches.push((entries, indices.map(|index| index as u32).collect()));
                }
                selected.extend(pane.selected_paths.loose_paths());
            }
        }
        let root_generation = self
            .pane_by_id(pane_id)
            .map(|pane| pane.directory_load_generation)
            .unwrap_or_default();
        let root_owner = pane.listing_source.map(|source| MetadataOwner {
            context: DirectoryMetadataLoadContext::Root {
                pane_id,
                path: current_directory.to_path_buf(),
                collection_generation: root_generation,
            },
            source: source.clone(),
            cancellation: self.directory_load_cancel_for_pane(pane_id),
        });
        let icon_expansion = self.pane_icon_expansion(pane_id, Some(current_directory));
        // 一份列表归谁补：根层的走 Root；列表/多栏展开的、图标交互展开的走 Expanded。
        let owner_of = |entries: &DirectoryEntrySnapshot| -> Option<MetadataOwner> {
            if entries.revision() == pane.entries.revision() {
                return root_owner.clone();
            }
            let directory = entries.directory()?;
            let listed = pane.expanded_directories.get(directory);
            let icon_listed = icon_expansion
                .and_then(|expansion| expansion.directory(directory))
                .map(|expanded| &expanded.contents);
            listed
                .into_iter()
                .chain(icon_listed)
                .find(|expanded| {
                    expanded.entries.revision() == entries.revision()
                        && matches!(expanded.status, ExpandedDirectoryStatus::Loaded)
                })
                .and_then(|expanded| expanded_owner(pane_id, directory, expanded))
        };

        let mut chosen = Vec::new();
        for (entries, indices) in batches {
            match owner_of(entries) {
                Some(owner) => chosen.push((owner, entries.clone(), indices)),
                // 指着已经换掉的旧列表：按路径到现在的列表里找。
                None => selected.extend(
                    indices
                        .iter()
                        .filter_map(|index| entries.get(*index as usize))
                        .map(DirectoryEntry::path),
                ),
            }
        }
        // 按路径记的逐个找（开销只与这些个数有关）。
        let mut by_path: Vec<(MetadataOwner, Vec<DirectoryEntry>)> = Vec::new();
        for path in selected {
            let Some(directory) = path.parent() else {
                continue;
            };
            let found = pane
                .entries
                .find(path)
                .and_then(|entry| Some((root_owner.clone()?, entry.clone())))
                .or_else(|| {
                    let listed = pane.expanded_directories.get(directory);
                    let icon_listed = icon_expansion
                        .and_then(|expansion| expansion.directory(directory))
                        .map(|expanded| &expanded.contents);
                    listed.into_iter().chain(icon_listed).find_map(|expanded| {
                        if !matches!(expanded.status, ExpandedDirectoryStatus::Loaded) {
                            return None;
                        }
                        let entry = expanded.entries.find(path)?.clone();
                        Some((expanded_owner(pane_id, directory, expanded)?, entry))
                    })
                });
            let Some((owner, entry)) = found else {
                continue;
            };
            match by_path
                .iter_mut()
                .find(|(known, _)| known.context == owner.context)
            {
                Some((_, targets)) => targets.push(entry),
                None => by_path.push((owner, vec![entry])),
            }
        }

        let mut tasks = chosen
            .into_iter()
            .map(|(owner, entries, indices)| self.schedule_chosen_metadata(owner, entries, indices))
            .collect::<Vec<_>>();
        for (owner, targets) in by_path {
            tasks.push(self.schedule_directory_metadata_requirement(
                owner.context,
                &owner.source,
                owner.cancellation,
                DirectoryMetadataRequirement::Filesystem,
                targets,
            ));
        }
        self.directory_metadata_in_flight
            .note_selected_demand(pane_id, lookup, mark);
        Task::batch(tasks)
    }

    /// 一份列表里选中的一批下标：后台挑出还缺文件信息的去补。
    fn schedule_chosen_metadata(
        &mut self,
        owner: MetadataOwner,
        entries: DirectoryEntrySnapshot,
        indices: Vec<u32>,
    ) -> Task<Message> {
        let requirement = DirectoryMetadataRequirement::Filesystem;
        let request_generation = self.next_directory_metadata_request_generation;
        self.next_directory_metadata_request_generation = request_generation.wrapping_add(1);
        self.directory_metadata_in_flight
            .start_chosen(&owner.context, request_generation);
        load_directory_metadata_command(
            DirectoryMetadataLoadRequest {
                context: owner.context,
                request_generation,
                requirement,
                targets: Vec::new(),
            },
            MetadataTargets::Chosen { entries, indices },
            owner.source.resolver().clone(),
            owner.cancellation,
        )
    }

    /// 所有窗格选中条目的大小需求。选中集合变化的转换调用；重复调度由
    /// in-flight 去重兜住，所以调用方不必先判断选中是否真的变了。
    pub(super) fn schedule_selected_metadata_for_all_panes(&mut self) -> Task<Message> {
        let pane_ids: Vec<BrowserPaneId> = self.panes.iter().map(|pane| pane.id).collect();
        Task::batch(
            pane_ids
                .into_iter()
                .map(|pane_id| self.schedule_selected_directory_metadata(pane_id))
                .collect::<Vec<_>>(),
        )
    }

    pub(super) fn directory_load_cancel_for_pane(
        &self,
        pane_id: BrowserPaneId,
    ) -> tokio_util::sync::CancellationToken {
        self.pane_by_id(pane_id)
            .and_then(|pane| pane.directory_load_cancel.clone())
            .unwrap_or_default()
    }

    fn schedule_list_visible_directory_metadata(
        &mut self,
        pane_id: BrowserPaneId,
        viewport_override: Option<ColumnViewport>,
    ) -> Task<Message> {
        let root_generation = self
            .pane_by_id(pane_id)
            .map(|pane| pane.directory_load_generation)
            .unwrap_or_default();
        let root_cancellation = self.directory_load_cancel_for_pane(pane_id);
        let window_height = self.main_window_height;
        let sources = {
            let Some(pane) = self.pane_view(pane_id) else {
                return Task::none();
            };
            if pane.view_mode != BrowserViewMode::List {
                return Task::none();
            }
            let (Some(current_directory), Some(root_source)) =
                (pane.current_directory(), pane.listing_source.cloned())
            else {
                return Task::none();
            };
            let root_context = DirectoryMetadataLoadContext::Root {
                pane_id,
                path: current_directory.to_path_buf(),
                collection_generation: root_generation,
            };
            let mut sources = HashMap::from([(
                root_context.clone(),
                DirectoryMetadataDemandSource {
                    context: root_context.clone(),
                    source: root_source,
                    entries: pane.entries.clone(),
                    order_ready: self
                        .pane_by_id(pane_id)
                        .is_some_and(|pane| pane.tab().directory_order_phase.is_ready()),
                    cancellation: root_cancellation,
                    targets: Vec::new(),
                },
            )]);
            let list_density = self.user_config.list_view_density;
            let row_height = crate::list_view::ListGeometry::for_level(list_density).row_height;
            let layout = crate::transfer_placeholder_view::list_row_layout(self, pane, row_height);
            let range = viewport_override
                .or(pane.list_viewport)
                .map(|viewport| {
                    layout.range_for_viewport(
                        crate::list_view::LIST_HEADER_HEIGHT,
                        viewport.offset_y,
                        viewport.height,
                        crate::list_view::LIST_OVERSCAN_ROWS,
                    )
                })
                .unwrap_or_else(|| {
                    layout.initial_range(crate::list_view::list_initial_rows(
                        window_height,
                        list_density,
                    ))
                });
            for (_, visible) in layout.entries_in(pane, range.start..range.end) {
                if visible.entry.discovery_index().is_none() {
                    continue;
                }
                let context = if visible.entry.path().parent() == Some(current_directory) {
                    root_context.clone()
                } else {
                    let Some(parent) = visible.entry.path().parent() else {
                        continue;
                    };
                    let Some(expanded) = pane.expanded_directories.get(parent).filter(|expanded| {
                        matches!(expanded.status, ExpandedDirectoryStatus::Loaded)
                    }) else {
                        continue;
                    };
                    let Some(source) = expanded.listing_source.clone() else {
                        continue;
                    };
                    let context = DirectoryMetadataLoadContext::Expanded {
                        pane_id,
                        path: parent.to_path_buf(),
                        load_generation: expanded.load_generation,
                    };
                    sources.entry(context.clone()).or_insert_with(|| {
                        DirectoryMetadataDemandSource {
                            context: context.clone(),
                            source,
                            entries: expanded.entries.clone(),
                            order_ready: expanded.directory_order_phase.is_ready(),
                            cancellation: expanded.load_cancel.clone().unwrap_or_default(),
                            targets: Vec::new(),
                        }
                    });
                    context
                };
                if let Some(source) = sources.get_mut(&context) {
                    source.targets.push(visible.entry.clone());
                }
            }
            sources.into_values().collect::<Vec<_>>()
        };
        let visible_columns = self
            .user_config
            .list_view_preferences
            .visible_columns()
            .map(|column| column.kind)
            .collect::<Vec<_>>();
        let filesystem_is_visible = visible_columns.iter().any(|kind| {
            matches!(
                kind,
                ListColumnKind::Modified
                    | ListColumnKind::Size
                    | ListColumnKind::Permissions
                    | ListColumnKind::Accessed
                    | ListColumnKind::Created
                    | ListColumnKind::Changed
            )
        });
        let identity_names_are_visible = visible_columns
            .iter()
            .any(|kind| matches!(kind, ListColumnKind::Owner | ListColumnKind::Group));
        let sort_requires_filesystem = self.options.sort_field.needs_filesystem_metadata();
        let mut tasks = Vec::new();
        for source in sources {
            if sort_requires_filesystem && !source.order_ready {
                tasks.push(self.schedule_whole_listing_metadata(
                    source.context.clone(),
                    &source.source,
                    source.cancellation.clone(),
                    source.entries.clone(),
                    ListingScope::Everything,
                ));
            }
            let filesystem_targets = if filesystem_is_visible {
                source.targets.clone()
            } else {
                Vec::new()
            };
            tasks.push(self.schedule_directory_metadata_requirement(
                source.context.clone(),
                &source.source,
                source.cancellation.clone(),
                DirectoryMetadataRequirement::Filesystem,
                filesystem_targets,
            ));
            if identity_names_are_visible {
                tasks.push(self.schedule_directory_metadata_requirement(
                    source.context,
                    &source.source,
                    source.cancellation,
                    DirectoryMetadataRequirement::IdentityNames,
                    source.targets,
                ));
            }
        }
        Task::batch(tasks)
    }

    fn ensure_expanded_metadata_cancellation_tokens(&mut self, pane_id: BrowserPaneId) {
        let Some(pane) = self.pane_by_id_mut(pane_id) else {
            return;
        };
        for expanded in pane
            .tab_mut()
            .expanded_directories
            .values_mut()
            .filter(|expanded| {
                matches!(expanded.status, ExpandedDirectoryStatus::Loaded)
                    && expanded.listing_source.is_some()
            })
        {
            if expanded.load_cancel.is_none() {
                expanded.load_cancel = Some(tokio_util::sync::CancellationToken::new());
            }
        }
    }

    pub(super) fn schedule_directory_metadata_requirement(
        &mut self,
        context: DirectoryMetadataLoadContext,
        source: &ListingSource,
        cancellation: tokio_util::sync::CancellationToken,
        requirement: DirectoryMetadataRequirement,
        targets: impl IntoIterator<Item = DirectoryEntry>,
    ) -> Task<Message> {
        let pending = targets
            .into_iter()
            .filter(|entry| entry.awaits_metadata(requirement));
        let targets = self
            .directory_metadata_in_flight
            .start(&context, requirement, pending);
        if targets.is_empty() {
            return Task::none();
        }
        let request_generation = self.next_directory_metadata_request_generation;
        self.next_directory_metadata_request_generation = request_generation.wrapping_add(1);
        if requirement == DirectoryMetadataRequirement::Filesystem
            && self.options.sort_field.needs_filesystem_metadata()
        {
            self.set_directory_order_waiting(&context, request_generation);
        }
        load_directory_metadata_command(
            DirectoryMetadataLoadRequest {
                context,
                request_generation,
                requirement,
                targets: targets
                    .iter()
                    .filter_map(DirectoryEntry::discovery_index)
                    .collect(),
            },
            MetadataTargets::Entries(targets),
            source.resolver().clone(),
            cancellation,
        )
    }

    /// 整份列表一起要（状态栏合计要全部文件大小、按大小排序要全部条目）：界面线程只记"这份在补"，
    /// 还缺哪些条目在后台挑。原来在界面线程把全部条目过一遍、逐个复制句柄、逐个记进在补的位图，
    /// 10 万项读完时要几毫秒，大小没补齐之前每次滚动都再过一遍。
    pub(super) fn schedule_whole_listing_metadata(
        &mut self,
        context: DirectoryMetadataLoadContext,
        source: &ListingSource,
        cancellation: tokio_util::sync::CancellationToken,
        entries: DirectoryEntrySnapshot,
        scope: ListingScope,
    ) -> Task<Message> {
        let requirement = DirectoryMetadataRequirement::Filesystem;
        let request_generation = self.next_directory_metadata_request_generation;
        if !self.directory_metadata_in_flight.start_whole_listing(
            &context,
            requirement,
            request_generation,
            scope,
        ) {
            return Task::none();
        }
        self.next_directory_metadata_request_generation = request_generation.wrapping_add(1);
        if self.options.sort_field.needs_filesystem_metadata() {
            self.set_directory_order_waiting(&context, request_generation);
        }
        load_directory_metadata_command(
            DirectoryMetadataLoadRequest {
                context,
                request_generation,
                requirement,
                targets: Vec::new(),
            },
            MetadataTargets::WholeListing { entries, scope },
            source.resolver().clone(),
            cancellation,
        )
    }

    fn set_directory_order_waiting(
        &mut self,
        context: &DirectoryMetadataLoadContext,
        request_generation: u64,
    ) {
        let phase = crate::model::DirectoryOrderPhase::WaitingForMetadata {
            request_generation,
            field: self.options.sort_field,
            direction: self.options.sort_direction,
        };
        let Some(pane) = self.pane_by_id_mut(context.pane_id()) else {
            return;
        };
        match context {
            DirectoryMetadataLoadContext::Root { .. } => {
                pane.tab_mut().directory_order_phase = phase;
            }
            DirectoryMetadataLoadContext::Expanded { path, .. } => {
                if let Some(expanded) = pane.tab_mut().expanded_directories.get_mut(path) {
                    expanded.directory_order_phase = phase;
                }
            }
        }
    }

    pub(super) fn accept_directory_metadata_resolution(
        &mut self,
        request: DirectoryMetadataLoadRequest,
        outcome: Result<DirectoryMetadataResolution, DirectoryMetadataLoadFailure>,
    ) -> Task<Message> {
        // 过期的请求也照样写了条目里的格子（同一条目可能还在别的快照里显示），一律算一次。
        self.entry_metadata_revision += 1;
        self.directory_metadata_in_flight.finish(&request);
        if !self.directory_metadata_request_is_current(&request) {
            return Task::none();
        }
        let resolution = match outcome {
            Ok(resolution)
                if resolution.request_generation == request.request_generation
                    && resolution.requirement == request.requirement =>
            {
                resolution
            }
            Ok(_) | Err(DirectoryMetadataLoadFailure::Cancelled) => {
                self.directory_metadata_in_flight
                    .forget_selected_demand(request.context.pane_id());
                return Task::none();
            }
            Err(DirectoryMetadataLoadFailure::ReadFailed(message)) => {
                self.directory_metadata_in_flight
                    .forget_selected_demand(request.context.pane_id());
                self.show_global_error_from(GlobalErrorSource::DirectoryLoad, message);
                return Task::none();
            }
        };
        crate::startup_trace::record_directory_metadata_resolution(
            directory_metadata_requirement_label(request.requirement),
            request.targets.len(),
            resolution.resolved_targets,
            resolution.warnings.len(),
        );
        if let Some(warning) = resolution.warnings.first() {
            self.show_global_error_from(GlobalErrorSource::DirectoryLoad, warning.message.clone());
        }
        self.resort_when_metadata_ready(&request.context, request.request_generation)
    }

    fn directory_metadata_request_is_current(
        &self,
        request: &DirectoryMetadataLoadRequest,
    ) -> bool {
        let Some(pane) = self.pane_by_id(request.context.pane_id()) else {
            return false;
        };
        let tab = pane.tab();
        match &request.context {
            DirectoryMetadataLoadContext::Root {
                path,
                collection_generation,
                ..
            } => {
                tab.current_directory() == Some(path.as_path())
                    && *collection_generation == pane.directory_load_generation
                    && tab.listing_source.is_some()
            }
            DirectoryMetadataLoadContext::Expanded {
                path,
                load_generation,
                ..
            } => tab.expanded_directories.get(path).is_some_and(|expanded| {
                *load_generation == expanded.load_generation
                    && matches!(expanded.status, ExpandedDirectoryStatus::Loaded)
                    && expanded.listing_source.is_some()
            }),
        }
    }
}

fn directory_metadata_requirement_label(requirement: DirectoryMetadataRequirement) -> &'static str {
    match requirement {
        DirectoryMetadataRequirement::Filesystem => "filesystem",
        DirectoryMetadataRequirement::IdentityNames => "identity_names",
    }
}

/// 一份列表的补信息归属：哪份列表（上下文）、用哪个来源、哪个取消令牌。
#[derive(Clone)]
struct MetadataOwner {
    context: DirectoryMetadataLoadContext,
    source: ListingSource,
    cancellation: tokio_util::sync::CancellationToken,
}

/// 展开目录（读完了、有列表来源）的补信息归属。
fn expanded_owner(
    pane_id: BrowserPaneId,
    directory: &Path,
    expanded: &ExpandedDirectory,
) -> Option<MetadataOwner> {
    Some(MetadataOwner {
        context: DirectoryMetadataLoadContext::Expanded {
            pane_id,
            path: directory.to_path_buf(),
            load_generation: expanded.load_generation,
        },
        source: expanded.listing_source.clone()?,
        cancellation: expanded.load_cancel.clone().unwrap_or_default(),
    })
}

#[cfg(test)]
#[path = "directory_metadata_demand_selected_tests.rs"]
mod selected_tests;

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use crate::model::BrowserLocation;
    use file_core::{
        discover_directory_with_progress, resolve_directory_metadata, DirectoryMetadataRequest,
        ScanOptions, SortDirection, SortField,
    };
    use tokio_util::sync::CancellationToken;

    use super::*;

    /// 后台重排在测试里当场做：和真的一样先问要不要排，排好再交回去。
    fn finish_resort(
        browser: &mut FileBrowser,
        context: &DirectoryMetadataLoadContext,
        request_generation: u64,
    ) {
        let (request, entries, order) = browser
            .metadata_resort(context, request_generation)
            .expect("the listing waits for this request");
        drop(browser.accept_listing_resorted(
            request.clone(),
            crate::commands::resorted_listing(&entries, &order, request.reason),
        ));
    }

    /// 扫描结果里这几个下标的条目（补信息请求直接带条目）。
    fn scanned_entries(
        discovery: &file_core::DirectoryDiscovery,
        ids: &[usize],
    ) -> Vec<DirectoryEntry> {
        ids.iter()
            .map(|id| discovery.entries[*id].display_entry())
            .collect()
    }

    /// 根层列表里编号是这些的条目。
    fn root_entries_numbered(browser: &FileBrowser, ids: &[usize]) -> Vec<DirectoryEntry> {
        ids.iter()
            .filter_map(|id| {
                browser
                    .tab()
                    .entries
                    .iter()
                    .find(|entry| entry.discovery_index() == Some(*id))
                    .cloned()
            })
            .collect()
    }

    async fn discovered_fixture(
        entry_count: usize,
        options: ScanOptions,
    ) -> (tempfile::TempDir, file_core::DirectoryDiscovery) {
        let directory = tempfile::tempdir().unwrap();
        for index in 0..entry_count {
            std::fs::write(directory.path().join(format!("file-{index:04}.dat")), []).unwrap();
        }
        let discovery = discover_directory_with_progress(
            directory.path(),
            options,
            CancellationToken::new(),
            |_| {},
        )
        .await
        .unwrap();
        (directory, discovery)
    }

    /// 全是子文件夹的目录：状态栏的总大小只要文件，这里只剩按可见行的请求，测得到它的规则。
    async fn discovered_folders_fixture(
        entry_count: usize,
        options: ScanOptions,
    ) -> (tempfile::TempDir, file_core::DirectoryDiscovery) {
        let directory = tempfile::tempdir().unwrap();
        for index in 0..entry_count {
            std::fs::create_dir(directory.path().join(format!("folder-{index:04}"))).unwrap();
        }
        let discovery = discover_directory_with_progress(
            directory.path(),
            options,
            CancellationToken::new(),
            |_| {},
        )
        .await
        .unwrap();
        (directory, discovery)
    }

    #[tokio::test]
    async fn visible_metadata_demand_is_bounded_and_deduplicated() {
        let options = ScanOptions::default();
        let (directory, discovery) = discovered_folders_fixture(300, options.clone()).await;
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        browser.tab_mut().choose_view_mode(BrowserViewMode::List);
        browser.options = options;
        browser.tab_mut().location = BrowserLocation::Directory(directory.path().to_path_buf());
        let request = browser.next_directory_load_request(directory.path().to_path_buf());

        drop(browser.accept_directory_discovery(
            request,
            crate::model::PrebuiltDirectoryDiscovery::build(discovery),
        ));
        let first_demand_count = browser.directory_metadata_in_flight.len();
        assert!(first_demand_count > 0);
        assert!(first_demand_count < 300);

        drop(browser.schedule_visible_directory_metadata(BrowserPaneId::PRIMARY, None));
        assert_eq!(
            browser.directory_metadata_in_flight.len(),
            first_demand_count
        );
    }

    /// 状态栏的总大小要当前目录每个文件的大小：整份列表一起要一次（缺哪些在后台挑），之后不重复要，
    /// 也不给每个条目记在补。
    #[tokio::test]
    async fn every_file_size_of_the_displayed_directory_is_demanded_once() {
        let options = ScanOptions::default();
        let (directory, discovery) = discovered_fixture(300, options.clone()).await;
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        browser.tab_mut().choose_view_mode(BrowserViewMode::Icons);
        browser.options = options;
        browser.tab_mut().location = BrowserLocation::Directory(directory.path().to_path_buf());
        let request = browser.next_directory_load_request(directory.path().to_path_buf());

        drop(browser.accept_directory_discovery(
            request,
            crate::model::PrebuiltDirectoryDiscovery::build(discovery),
        ));
        // 状态栏统计在后台数；数出来还有文件大小不知道才要整份列表。
        browser.count_directory_totals_now();
        let whole_listings = |browser: &FileBrowser| {
            browser
                .directory_metadata_in_flight
                .whole_listings()
                .map(|(_, requirement, scope)| (requirement, scope))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            whole_listings(&browser),
            [(
                DirectoryMetadataRequirement::Filesystem,
                ListingScope::Files
            )]
        );
        assert_eq!(browser.directory_metadata_in_flight.len(), 0);

        drop(browser.schedule_visible_directory_metadata(BrowserPaneId::PRIMARY, None));
        assert_eq!(whole_listings(&browser).len(), 1);
    }

    #[tokio::test]
    async fn size_sort_demands_every_discovered_entry_once() {
        let options = ScanOptions {
            sort_field: SortField::Size,
            sort_direction: SortDirection::Ascending,
            ..ScanOptions::default()
        };
        let (directory, discovery) = discovered_fixture(300, options.clone()).await;
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        browser.tab_mut().choose_view_mode(BrowserViewMode::List);
        browser.options = options;
        browser.tab_mut().location = BrowserLocation::Directory(directory.path().to_path_buf());
        let request = browser.next_directory_load_request(directory.path().to_path_buf());

        drop(browser.accept_directory_discovery(
            request,
            crate::model::PrebuiltDirectoryDiscovery::build(discovery),
        ));

        let whole_listings = browser
            .directory_metadata_in_flight
            .whole_listings()
            .collect::<Vec<_>>();
        assert_eq!(whole_listings.len(), 1);
        let (context, requirement, scope) = whole_listings[0];
        assert_eq!(requirement, DirectoryMetadataRequirement::Filesystem);
        assert_eq!(scope, ListingScope::Everything);
        assert!(matches!(
            context,
            DirectoryMetadataLoadContext::Root {
                collection_generation,
                ..
            } if *collection_generation == browser.pane().directory_load_generation
        ));
    }

    #[tokio::test]
    async fn empty_size_sort_is_ready_without_metadata_request() {
        let options = ScanOptions {
            sort_field: SortField::Size,
            sort_direction: SortDirection::Ascending,
            ..ScanOptions::default()
        };
        let (directory, discovery) = discovered_fixture(0, options.clone()).await;
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        browser.tab_mut().choose_view_mode(BrowserViewMode::List);
        browser.options = options;
        browser.tab_mut().location = BrowserLocation::Directory(directory.path().to_path_buf());
        let request = browser.next_directory_load_request(directory.path().to_path_buf());

        drop(browser.accept_directory_discovery(
            request,
            crate::model::PrebuiltDirectoryDiscovery::build(discovery),
        ));

        assert_eq!(
            browser.tab().directory_collection_phase,
            crate::model::DirectoryCollectionPhase::Ready
        );
        assert!(browser.tab().directory_order_phase.is_ready());
        assert!(browser.directory_metadata_in_flight.is_empty());
    }

    #[tokio::test]
    async fn size_sort_waits_for_metadata_before_committing_order() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("a-large.dat"), vec![0_u8; 100]).unwrap();
        std::fs::write(directory.path().join("z-small.dat"), [0_u8]).unwrap();
        let options = ScanOptions {
            sort_field: SortField::Size,
            sort_direction: SortDirection::Ascending,
            ..ScanOptions::default()
        };
        let discovery = discover_directory_with_progress(
            directory.path(),
            options.clone(),
            CancellationToken::new(),
            |_| {},
        )
        .await
        .unwrap();
        let resolver = discovery.metadata_resolver.clone();
        resolve_directory_metadata(
            resolver.clone(),
            DirectoryMetadataRequest {
                request_generation: 98,
                requirement: DirectoryMetadataRequirement::Filesystem,
                targets: scanned_entries(&discovery, &[0]),
            },
            CancellationToken::new(),
        )
        .await
        .unwrap();
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        browser.tab_mut().choose_view_mode(BrowserViewMode::List);
        browser.options = options;
        browser.tab_mut().location = BrowserLocation::Directory(directory.path().to_path_buf());
        let load_request = browser.next_directory_load_request(directory.path().to_path_buf());
        let collection_generation = load_request.generation;

        drop(browser.accept_directory_discovery(
            load_request,
            crate::model::PrebuiltDirectoryDiscovery::build(discovery),
        ));
        assert_eq!(
            browser.tab().directory_collection_phase,
            crate::model::DirectoryCollectionPhase::Ready
        );
        let crate::model::DirectoryOrderPhase::WaitingForMetadata {
            request_generation, ..
        } = browser.tab().directory_order_phase
        else {
            panic!("size order must wait for metadata");
        };
        let targets = vec![0, 1];
        let stale_request_generation = request_generation + 1;
        let stale_resolution = resolve_directory_metadata(
            resolver.clone(),
            DirectoryMetadataRequest {
                request_generation: stale_request_generation,
                requirement: DirectoryMetadataRequirement::Filesystem,
                targets: root_entries_numbered(&browser, &targets),
            },
            CancellationToken::new(),
        )
        .await
        .unwrap();
        drop(browser.accept_directory_metadata_resolution(
            DirectoryMetadataLoadRequest {
                context: DirectoryMetadataLoadContext::Root {
                    pane_id: BrowserPaneId::PRIMARY,
                    path: directory.path().to_path_buf(),
                    collection_generation,
                },
                request_generation: stale_request_generation,
                requirement: DirectoryMetadataRequirement::Filesystem,
                targets: targets.clone(),
            },
            Ok(stale_resolution),
        ));
        assert!(matches!(
            browser.tab().directory_order_phase,
            crate::model::DirectoryOrderPhase::WaitingForMetadata {
                request_generation: expected,
                ..
            } if expected == request_generation
        ));

        let resolution = resolve_directory_metadata(
            resolver,
            DirectoryMetadataRequest {
                request_generation,
                requirement: DirectoryMetadataRequirement::Filesystem,
                targets: root_entries_numbered(&browser, &targets),
            },
            CancellationToken::new(),
        )
        .await
        .unwrap();

        drop(browser.accept_directory_metadata_resolution(
            DirectoryMetadataLoadRequest {
                context: DirectoryMetadataLoadContext::Root {
                    pane_id: BrowserPaneId::PRIMARY,
                    path: directory.path().to_path_buf(),
                    collection_generation,
                },
                request_generation,
                requirement: DirectoryMetadataRequirement::Filesystem,
                targets,
            },
            Ok(resolution),
        ));
        finish_resort(
            &mut browser,
            &DirectoryMetadataLoadContext::Root {
                pane_id: BrowserPaneId::PRIMARY,
                path: directory.path().to_path_buf(),
                collection_generation,
            },
            request_generation,
        );

        assert!(browser.tab().directory_order_phase.is_ready());
        assert_eq!(
            browser
                .tab()
                .entries
                .iter()
                .map(|entry| entry.name().to_string_lossy().into_owned())
                .collect::<Vec<_>>(),
            ["z-small.dat", "a-large.dat"]
        );
    }

    #[tokio::test]
    async fn stale_metadata_completion_cannot_change_new_collection_phase() {
        let options = ScanOptions::default();
        let (directory, discovery) = discovered_fixture(1, options.clone()).await;
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        browser.tab_mut().choose_view_mode(BrowserViewMode::List);
        browser.options = options;
        browser.tab_mut().location = BrowserLocation::Directory(directory.path().to_path_buf());
        let load_request = browser.next_directory_load_request(directory.path().to_path_buf());
        let stale_collection_generation = load_request.generation;
        drop(browser.accept_directory_discovery(
            load_request,
            crate::model::PrebuiltDirectoryDiscovery::build(discovery),
        ));

        let replacement = directory.path().join("replacement");
        std::fs::create_dir(&replacement).unwrap();
        browser.tab_mut().location = BrowserLocation::Directory(replacement.clone());
        browser.tab_mut().directory_collection_phase =
            crate::model::DirectoryCollectionPhase::Discovering;
        let _ = browser.next_directory_load_request(replacement);
        drop(browser.accept_directory_metadata_resolution(
            DirectoryMetadataLoadRequest {
                context: DirectoryMetadataLoadContext::Root {
                    pane_id: BrowserPaneId::PRIMARY,
                    path: directory.path().to_path_buf(),
                    collection_generation: stale_collection_generation,
                },
                request_generation: 1,
                requirement: DirectoryMetadataRequirement::Filesystem,
                targets: vec![0],
            },
            Ok(file_core::DirectoryMetadataResolution {
                request_generation: 1,
                requirement: DirectoryMetadataRequirement::Filesystem,
                requested_targets: 1,
                resolved_targets: 1,
                warnings: Vec::new(),
                filesystem_calls: 1,
                user_name_lookups: 0,
                group_name_lookups: 0,
                identity_worker_runs: 0,
            }),
        ));

        assert_eq!(
            browser.tab().directory_collection_phase,
            crate::model::DirectoryCollectionPhase::Discovering
        );
        assert!(browser.tab().listing_source.is_none());
    }

    #[tokio::test]
    async fn owner_column_requests_identity_names_without_offscreen_filesystem_demand() {
        let options = ScanOptions::default();
        let (directory, discovery) = discovered_folders_fixture(2, options.clone()).await;
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        browser.tab_mut().choose_view_mode(BrowserViewMode::List);
        browser.options = options;
        browser.tab_mut().location = BrowserLocation::Directory(directory.path().to_path_buf());
        for column in [
            ListColumnKind::Modified,
            ListColumnKind::Size,
            ListColumnKind::Permissions,
            ListColumnKind::Accessed,
            ListColumnKind::Created,
        ] {
            browser
                .user_config
                .list_view_preferences
                .set_column_visible(column, false);
        }
        browser
            .user_config
            .list_view_preferences
            .set_column_visible(ListColumnKind::Owner, true);
        let load_request = browser.next_directory_load_request(directory.path().to_path_buf());
        drop(browser.accept_directory_discovery(
            load_request,
            crate::model::PrebuiltDirectoryDiscovery::build(discovery),
        ));

        drop(browser.schedule_visible_directory_metadata(BrowserPaneId::PRIMARY, None));

        assert!(!browser
            .directory_metadata_in_flight
            .iter()
            .any(|key| key.requirement == DirectoryMetadataRequirement::Filesystem));
        assert!(browser
            .directory_metadata_in_flight
            .iter()
            .any(|key| key.requirement == DirectoryMetadataRequirement::IdentityNames));
    }

    #[tokio::test]
    async fn switching_to_list_demands_visible_rows_despite_stale_shared_viewport() {
        let options = ScanOptions::default();
        let (directory, discovery) = discovered_folders_fixture(2, options.clone()).await;
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        browser.tab_mut().choose_view_mode(BrowserViewMode::Columns);
        browser.options = options;
        browser.tab_mut().location = BrowserLocation::Directory(directory.path().to_path_buf());
        let load_request = browser.next_directory_load_request(directory.path().to_path_buf());
        drop(browser.accept_directory_discovery(
            load_request,
            crate::model::PrebuiltDirectoryDiscovery::build(discovery),
        ));
        // Columns 模式下目录加载不产生 List filesystem demand
        assert!(!browser
            .directory_metadata_in_flight
            .iter()
            .any(|key| key.requirement == DirectoryMetadataRequirement::Filesystem));

        // 列表与多栏共用 column_viewports 键位:这里预置多栏当前列滚到
        // 很深处的旧记录。切换后列表从顶部开始,demand 必须按列表真实
        // 起始视口取范围,而不是沿用该记录(否则首屏行日期一直显示 "-")。
        browser.pane_mut().column_viewports.insert(
            directory.path().to_path_buf(),
            ColumnViewport {
                offset_y: 100_000.0,
                height: 600.0,
            },
        );

        drop(browser.select_browser_view_mode(BrowserPaneId::PRIMARY, BrowserViewMode::List));

        assert!(browser.directory_metadata_in_flight.iter().any(|key| {
            key.requirement == DirectoryMetadataRequirement::Filesystem
                && matches!(key.context, DirectoryMetadataLoadContext::Root { .. })
                && key.index == 0
        }));
    }

    #[tokio::test]
    async fn expanded_metadata_uses_its_own_discovery_owner() {
        let root = tempfile::tempdir().unwrap();
        let expanded_path = root.path().join("expanded");
        std::fs::create_dir(&expanded_path).unwrap();
        std::fs::write(expanded_path.join("child.dat"), vec![0_u8; 100]).unwrap();
        let root_discovery = discover_directory_with_progress(
            root.path(),
            ScanOptions::default(),
            CancellationToken::new(),
            |_| {},
        )
        .await
        .unwrap();
        let expanded_discovery = discover_directory_with_progress(
            &expanded_path,
            ScanOptions::default(),
            CancellationToken::new(),
            |_| {},
        )
        .await
        .unwrap();
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        browser.tab_mut().choose_view_mode(BrowserViewMode::List);
        browser.tab_mut().location = BrowserLocation::Directory(root.path().to_path_buf());
        let load_request = browser.next_directory_load_request(root.path().to_path_buf());
        drop(browser.accept_directory_discovery(
            load_request,
            crate::model::PrebuiltDirectoryDiscovery::build(root_discovery),
        ));
        let expanded_listing =
            crate::model::PrebuiltDirectoryDiscovery::build(expanded_discovery.clone());
        browser.tab_mut().expanded_directories.insert(
            expanded_path.clone(),
            crate::model::ExpandedDirectory {
                entries: expanded_listing.display_entries,
                listing_source: Some(expanded_listing.source),
                status: ExpandedDirectoryStatus::Loaded,
                is_expanded: true,
                is_collapsing: false,
                animation_progress: 1.0,
                load_generation: 7,
                load_context: None,
                load_cancel: Some(CancellationToken::new()),
                directory_order_phase: crate::model::DirectoryOrderPhase::Ready {
                    field: SortField::Name,
                    direction: SortDirection::Ascending,
                },
            },
        );
        browser.directory_metadata_in_flight.clear();

        drop(browser.schedule_visible_directory_metadata(BrowserPaneId::PRIMARY, None));

        assert!(browser
            .directory_metadata_in_flight
            .iter()
            .any(|key| { matches!(key.context, DirectoryMetadataLoadContext::Root { .. }) }));
        assert!(browser.directory_metadata_in_flight.iter().any(|key| {
            matches!(
                &key.context,
                DirectoryMetadataLoadContext::Expanded { path, .. } if path == &expanded_path
            )
        }));
        resolve_directory_metadata(
            expanded_discovery.metadata_resolver.clone(),
            DirectoryMetadataRequest {
                request_generation: 99,
                requirement: DirectoryMetadataRequirement::Filesystem,
                targets: scanned_entries(&expanded_discovery, &[0]),
            },
            CancellationToken::new(),
        )
        .await
        .unwrap();
        let pane = browser.pane_view(BrowserPaneId::PRIMARY).unwrap();
        let child_entry = &pane.expanded_directories[&expanded_path].entries[0];

        assert_eq!(child_entry.discovery_index(), Some(0));
        assert_eq!(child_entry.size(), 100);
    }

    #[tokio::test]
    async fn current_metadata_warning_remains_user_visible() {
        // 真读不到（读信息前目录被换成了同名文件）；文件只是被删了不报警告。
        let base = tempfile::tempdir().unwrap();
        let directory = base.path().join("listed");
        std::fs::create_dir(&directory).unwrap();
        std::fs::write(directory.join("unreadable.dat"), b"data").unwrap();
        let discovery = discover_directory_with_progress(
            &directory,
            ScanOptions::default(),
            CancellationToken::new(),
            |_| {},
        )
        .await
        .unwrap();
        let resolver = discovery.metadata_resolver.clone();
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        browser.tab_mut().choose_view_mode(BrowserViewMode::List);
        browser.tab_mut().location = BrowserLocation::Directory(directory.clone());
        let load_request = browser.next_directory_load_request(directory.clone());
        let collection_generation = load_request.generation;
        drop(browser.accept_directory_discovery(
            load_request,
            crate::model::PrebuiltDirectoryDiscovery::build(discovery),
        ));
        std::fs::remove_dir_all(&directory).unwrap();
        std::fs::write(&directory, b"now a file").unwrap();
        let resolution = resolve_directory_metadata(
            resolver,
            DirectoryMetadataRequest {
                request_generation: 1,
                requirement: DirectoryMetadataRequirement::Filesystem,
                targets: root_entries_numbered(&browser, &[0]),
            },
            CancellationToken::new(),
        )
        .await
        .unwrap();

        drop(browser.accept_directory_metadata_resolution(
            DirectoryMetadataLoadRequest {
                context: DirectoryMetadataLoadContext::Root {
                    pane_id: BrowserPaneId::PRIMARY,
                    path: directory.clone(),
                    collection_generation,
                },
                request_generation: 1,
                requirement: DirectoryMetadataRequirement::Filesystem,
                targets: vec![0],
            },
            Ok(resolution),
        ));

        assert!(browser.current_error().is_some());
    }

    #[tokio::test]
    async fn metadata_commit_reschedules_thumbnails_with_real_entry_metadata() {
        let directory = tempfile::tempdir().unwrap();
        let image_path = directory.path().join("a-photo.png");
        std::fs::write(&image_path, vec![0_u8; 64]).unwrap();
        let options = ScanOptions {
            sort_field: SortField::Size,
            sort_direction: SortDirection::Ascending,
            ..ScanOptions::default()
        };
        let discovery = discover_directory_with_progress(
            directory.path(),
            options.clone(),
            CancellationToken::new(),
            |_| {},
        )
        .await
        .unwrap();
        let resolver = discovery.metadata_resolver.clone();
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        browser.tab_mut().choose_view_mode(BrowserViewMode::List);
        browser.options = options;
        browser.tab_mut().location = BrowserLocation::Directory(directory.path().to_path_buf());

        // 预占全部解码槽位：commit 内部的 pump 取不走新请求，才能断言入队结果。
        let max_slots = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .clamp(2, 8);
        let mut filler_keys = Vec::new();
        for index in 0..max_slots {
            let filler_request = thumbnails::ThumbnailRequest::new(
                PathBuf::from(format!("/filler-{index}.png")),
                thumbnails::ThumbnailSourceMetadata {
                    len: index as u64,
                    modified: None,
                },
                crate::thumbnail_cache::LIST_THUMBNAIL_EDGE,
            );
            filler_keys.push(filler_request.key());
            browser.thumbnail_cache.enqueue_request(
                filler_request,
                crate::thumbnail_cache::ThumbnailPurpose::List,
                crate::thumbnail_cache::ThumbnailPriority::Visible,
            );
        }
        drop(browser.thumbnail_cache.take_next_batch());

        let load_request = browser.next_directory_load_request(directory.path().to_path_buf());
        let collection_generation = load_request.generation;
        drop(browser.accept_directory_discovery(
            load_request,
            crate::model::PrebuiltDirectoryDiscovery::build(discovery),
        ));
        // 权威扫描提交后条目元数据是 Pending，自动调度的缩略图请求基于空值 key。
        assert_eq!(
            browser.tab().entries[0].metadata().filesystem_availability,
            file_core::DirectoryMetadataAvailability::Pending
        );
        let stale_key = thumbnails::ThumbnailRequest::for_entry(
            &browser.tab().entries[0],
            crate::thumbnail_cache::LIST_THUMBNAIL_EDGE,
        )
        .expect("pending request")
        .key();

        let expected_generation = match browser.tab().directory_order_phase {
            crate::model::DirectoryOrderPhase::WaitingForMetadata {
                request_generation, ..
            } => request_generation,
            other => panic!("size sort must wait for metadata, got {other:?}"),
        };
        let resolution = resolve_directory_metadata(
            resolver,
            DirectoryMetadataRequest {
                request_generation: expected_generation,
                requirement: DirectoryMetadataRequirement::Filesystem,
                targets: root_entries_numbered(&browser, &[0]),
            },
            CancellationToken::new(),
        )
        .await
        .unwrap();
        drop(browser.accept_directory_metadata_resolution(
            DirectoryMetadataLoadRequest {
                context: DirectoryMetadataLoadContext::Root {
                    pane_id: BrowserPaneId::PRIMARY,
                    path: directory.path().to_path_buf(),
                    collection_generation,
                },
                request_generation: expected_generation,
                requirement: DirectoryMetadataRequirement::Filesystem,
                targets: vec![0],
            },
            Ok(resolution),
        ));
        let context = DirectoryMetadataLoadContext::Root {
            pane_id: BrowserPaneId::PRIMARY,
            path: browser.tab().current_directory().unwrap().to_path_buf(),
            collection_generation: browser.pane().directory_load_generation,
        };
        finish_resort(&mut browser, &context, expected_generation);

        // 排序提交重建条目后元数据落地，且必须已经用真实 key 重新入队缩略图。
        assert_eq!(
            browser.tab().entries[0].metadata().filesystem_availability,
            file_core::DirectoryMetadataAvailability::Complete
        );
        let current_request = thumbnails::ThumbnailRequest::for_entry(
            &browser.tab().entries[0],
            crate::thumbnail_cache::LIST_THUMBNAIL_EDGE,
        )
        .expect("current request");
        assert_ne!(current_request.key(), stale_key);

        browser.thumbnail_cache.finish(&filler_keys[0]);
        let requeued = browser.thumbnail_cache.take_next_batch();
        assert_eq!(requeued.len(), 1);
        assert_eq!(requeued[0].request.source, image_path);
        assert_eq!(requeued[0].request.metadata.len, 64);
        assert_eq!(requeued[0].key(), current_request.key());
    }

    // ---- 选中统计的大小需求：每个选择入口自己发出，不靠 update 出口兜底 ----
    //
    // 多栏视图下目录加载不产生文件系统 demand，所以选中前 in-flight 为空；
    // 被选中的第 250 个条目远在任何可见范围之外，只能靠选中入口的调度拿到。

    async fn browser_with_loaded_columns() -> (tempfile::TempDir, FileBrowser, PathBuf, usize) {
        let options = ScanOptions::default();
        let (directory, discovery) = discovered_fixture(300, options.clone()).await;
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        browser.tab_mut().choose_view_mode(BrowserViewMode::Columns);
        browser.options = options;
        browser.tab_mut().location = BrowserLocation::Directory(directory.path().to_path_buf());
        let request = browser.next_directory_load_request(directory.path().to_path_buf());
        drop(browser.accept_directory_discovery(
            request,
            crate::model::PrebuiltDirectoryDiscovery::build(discovery),
        ));
        browser.directory_metadata_in_flight.clear();
        let target = directory.path().join("file-0250.dat");
        let index = browser
            .tab()
            .entries
            .iter()
            .find(|entry| entry.path() == target)
            .and_then(|entry| entry.discovery_index())
            .expect("the fixture entry has a discovery index");
        (directory, browser, target, index)
    }

    /// 这一项的大小在补：单独要的（点选、键盘），或整批选中的那一批（全选、拖选，后台挑）。
    fn filesystem_demand_exists(browser: &FileBrowser, index: usize) -> bool {
        let one_by_one = browser.directory_metadata_in_flight.iter().any(|key| {
            key.requirement == DirectoryMetadataRequirement::Filesystem
                && matches!(key.context, DirectoryMetadataLoadContext::Root { .. })
                && key.index == index
        });
        let chosen = browser
            .directory_metadata_in_flight
            .chosen()
            .any(|context| matches!(context, DirectoryMetadataLoadContext::Root { .. }));
        one_by_one || chosen
    }

    #[tokio::test]
    async fn clicking_an_entry_demands_its_metadata() {
        let (_directory, mut browser, target, index) = browser_with_loaded_columns().await;

        drop(browser.handle_column_entry_clicked(target));

        assert!(filesystem_demand_exists(&browser, index));
    }

    #[tokio::test]
    async fn keyboard_selection_demands_its_metadata() {
        let (_directory, mut browser, target, index) = browser_with_loaded_columns().await;

        drop(browser.select_path_from_keyboard(target));

        assert!(filesystem_demand_exists(&browser, index));
    }

    #[tokio::test]
    async fn right_click_selection_demands_its_metadata() {
        let (_directory, mut browser, target, index) = browser_with_loaded_columns().await;

        drop(browser.handle_entry_right_clicked(target));

        assert!(filesystem_demand_exists(&browser, index));
    }

    #[tokio::test]
    async fn select_all_demands_every_selected_entry() {
        let (_directory, mut browser, _target, index) = browser_with_loaded_columns().await;

        drop(browser.select_all_in_file_selection_scope());

        assert!(filesystem_demand_exists(&browser, index));
    }

    #[tokio::test]
    async fn drag_selecting_over_an_entry_demands_its_metadata() {
        let (_directory, mut browser, target, index) = browser_with_loaded_columns().await;
        browser.drag_selection_anchor = Some(target.clone());

        drop(browser.handle_entry_hovered(target));

        assert!(filesystem_demand_exists(&browser, index));
    }
}
