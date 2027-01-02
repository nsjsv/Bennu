use std::collections::HashMap;
use std::path::Path;

use crate::task::Task;
use file_core::{DirectoryEntry, DirectoryMetadataRequirement, DirectoryMetadataResolution};

use super::global_error::GlobalErrorSource;
use super::panes::BrowserPaneView;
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
        let visible_demand = self.schedule_shown_entry_metadata(pane_id, viewport_override);
        // 可见行、选中的先发：它们是小请求，不用等整个目录补完。
        let displayed_demand = self.schedule_displayed_directory_metadata(pane_id);
        Task::batch([selected_demand, visible_demand, displayed_demand])
    }

    /// 选中条目的文件系统元数据 demand:底部统计栏要显示选中文件的真实
    /// 大小,而可见范围 demand 只覆盖视口内且相关列可见的行。选中的文件
    /// 一律纳入,覆盖三种视图:直接条目走 Root,列表/多栏/图标的展开子
    /// 条目走 Expanded。是否真的发起由 in-flight 去重决定,重复调度安全。画廊没选着东西时大图下面写的是第一项的，
    /// 也要它。
    ///
    /// 按下标选的一批（全选、Shift 范围、框选，在某份列表里）整批交给后台挑出还缺信息的，界面线程只
    /// 记下标，不逐个复制条目、不逐个看：重读目录后全选的 10 万项要全部重新补。按路径记的逐个找。
    pub(super) fn schedule_selected_directory_metadata(
        &mut self,
        pane_id: BrowserPaneId,
    ) -> Task<Message> {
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
                        SelectionChange::Removed(_) => {}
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
        if pane.view_mode == BrowserViewMode::Gallery && pane.selected_paths.is_empty() {
            selected.extend(self.gallery_entry(pane_id).map(DirectoryEntry::path));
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
        // 一份列表归谁补：根层的走 Root；列表、多栏展开的走 Expanded。
        let owner_of = |entries: &DirectoryEntrySnapshot| -> Option<MetadataOwner> {
            if entries.revision() == pane.entries.revision() {
                return root_owner.clone();
            }
            let directory = entries.directory()?;
            pane.expanded_directories
                .get(directory)
                .filter(|expanded| {
                    expanded.entries.revision() == entries.revision()
                        && matches!(expanded.status, ExpandedDirectoryStatus::Loaded)
                })
                .and_then(|expanded| expanded_owner(pane_id, directory, expanded))
        };

        let mut chosen = Vec::new();
        for (entries, indices) in batches {
            match owner_of(entries) {
                Some(owner) => chosen.push((owner, entries.clone(), indices)),
                // 指着已经换掉的旧列表：按路径到现在的列表里找。回到选了十万个的文件夹，头一批才列出来一百来个，从少的
                // 那边找。
                None if pane.entries.len() < indices.len()
                    && entries.may_share_paths_with(pane.entries) =>
                {
                    let found = pane.selected_paths.ranges_in(pane.entries).into_iter();
                    selected.extend(found.flatten().map(|index| pane.entries[index].path()));
                }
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
                    let expanded = pane
                        .expanded_directories
                        .get(directory)
                        .filter(|expanded| {
                            matches!(expanded.status, ExpandedDirectoryStatus::Loaded)
                        })?;
                    let entry = expanded.entries.find(path)?.clone();
                    Some((expanded_owner(pane_id, directory, expanded)?, entry))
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

    /// 看得见的那几项写着大小、时间的，还没读到就去读。
    pub(super) fn schedule_shown_entry_metadata(
        &mut self,
        pane_id: BrowserPaneId,
        viewport_override: Option<ColumnViewport>,
    ) -> Task<Message> {
        let root_generation = self
            .pane_by_id(pane_id)
            .map(|pane| pane.directory_load_generation)
            .unwrap_or_default();
        let root_cancellation = self.directory_load_cancel_for_pane(pane_id);
        let sources = {
            let Some(pane) = self.pane_view(pane_id) else {
                return Task::none();
            };
            let shown = self.entries_showing_facts(pane, viewport_override);
            if shown.is_empty() {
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
            for entry in shown {
                if entry.discovery_index().is_none() {
                    continue;
                }
                let context = if entry.path().parent() == Some(current_directory) {
                    root_context.clone()
                } else {
                    let Some(parent) = entry.path().parent() else {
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
                    source.targets.push(entry);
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
        let is_list = self.pane_tab(pane_id).view_mode() == BrowserViewMode::List;
        let filesystem_is_visible = !is_list
            || visible_columns.iter().any(|kind| {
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
        let identity_names_are_visible = is_list
            && visible_columns
                .iter()
                .any(|kind| matches!(kind, ListColumnKind::Owner | ListColumnKind::Group));
        let mut tasks = Vec::new();
        for source in sources {
            let sort = self.listing_sort(&source.context);
            if sort.field.needs_filesystem_metadata() && !source.order_ready {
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

    /// 看得见的、写着大小或时间的那几项；这种看法不写就没有。
    pub(super) fn entries_showing_facts(
        &self,
        pane: BrowserPaneView<'_>,
        viewport_override: Option<ColumnViewport>,
    ) -> Vec<DirectoryEntry> {
        let list_density = self.user_config.list_view_density;
        let row_height = crate::list_view::list_row_height(list_density);
        let layout = crate::transfer_placeholder_view::list_row_layout(self, pane, row_height);
        match pane.view_mode {
            BrowserViewMode::List => {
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
                            self.main_window_height,
                            list_density,
                        ))
                    });
                layout
                    .entries_in(pane, range.start..range.end)
                    .map(|(_, visible)| visible.entry.clone())
                    .collect()
            }
            BrowserViewMode::Tiles | BrowserViewMode::Content => {
                let items = self.grid_items_shown(pane.id).unwrap_or_default();
                // 报了以后条目可能少了，新的还没排、还没报：不在了的那几项没有条目。
                let entries = items
                    .iter()
                    .cloned()
                    .flatten()
                    .filter_map(|item| layout.entry_shown_at(pane, item).cloned());
                entries.collect()
            }
            BrowserViewMode::Columns
            | BrowserViewMode::Icons
            | BrowserViewMode::Gallery
            | BrowserViewMode::Compact => Vec::new(),
        }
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
            && self
                .listing_sort(&context)
                .field
                .needs_filesystem_metadata()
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
        if self
            .listing_sort(&context)
            .field
            .needs_filesystem_metadata()
        {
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
        let sort = self.listing_sort(context);
        let phase = crate::model::DirectoryOrderPhase::WaitingForMetadata {
            request_generation,
            field: sort.field,
            direction: sort.direction,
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
mod tests;
