use std::ops::Range;
use std::path::{Path, PathBuf};

use crate::task::Task;
use file_core::DirectoryEntry;
use thumbnails::ThumbnailRequest;
use tondo_ui::ScrollMotion;

use super::folder_photos::folder_photo_edge;
use super::gallery::FILM_ICON;
use super::photo_shapes::{wall_icon_side, wall_photo_edge};
use super::FileBrowser;
use crate::commands::thumbnail_commands;
use crate::model::{
    pane_entry, sanitized_application_log_detail, BrowserPane, BrowserPaneId, BrowserViewMode,
    LocationKey, Message,
};
use crate::thumbnail_cache::{
    request_for_transfer_conflict_path, ColumnViewport, ThumbnailLoadOutcome, ThumbnailLoadPolicy,
    ThumbnailLoadResult, ThumbnailPriority, ThumbnailPurpose, ThumbnailScope, ThumbnailWork,
    COLUMN_THUMBNAIL_EDGE, LIST_THUMBNAIL_EDGE, TRANSFER_CONFLICT_THUMBNAIL_EDGE,
};
use bennu_theme::virtual_range::initial_virtual_range;

/// 缩略图预热 overscan 行数：对齐视图实际 overscan（16 行），避免大量无效解码排队。
const OVERSCAN_ROWS: usize = 12;

impl FileBrowser {
    pub(super) fn schedule_thumbnail_refresh(&mut self) -> Task<Message> {
        self.schedule_interaction_thumbnails();
        self.schedule_shelf_thumbnails();
        self.schedule_rendered_browser_thumbnails();
        self.pump_thumbnail_queue()
    }

    pub(super) fn schedule_thumbnail_refresh_for_pane(
        &mut self,
        pane_id: BrowserPaneId,
    ) -> Task<Message> {
        if pane_id == self.active_pane_id() {
            self.schedule_interaction_thumbnails();
        }
        self.schedule_shelf_thumbnails();
        self.schedule_rendered_browser_thumbnails_for_pane(pane_id);
        self.pump_thumbnail_queue()
    }

    /// 窗格正显示的位置在滚动还是停下了（列表、图标视图）。
    pub(super) fn note_pane_scroll_motion(&mut self, pane_id: BrowserPaneId, motion: ScrollMotion) {
        if let Some(location) = self.pane_view(pane_id).map(|pane| pane.location.key()) {
            self.note_scroll_motion(pane_id, location, motion);
        }
    }

    /// 滚动中先不开始做这个位置的缩略图：一闪而过的格子不解码，停下后从可见的做起（处理滚动的
    /// 函数随后都会 `pump_thumbnail_queue`）。已经在做的照常做完，最多每个核一张。
    pub(super) fn note_scroll_motion(
        &mut self,
        pane_id: BrowserPaneId,
        location: LocationKey,
        motion: ScrollMotion,
    ) {
        self.thumbnail_cache
            .note_scroll_motion(thumbnail_scope_for_pane_location(pane_id, location), motion);
    }

    pub(super) fn handle_column_scrolled(
        &mut self,
        pane_id: BrowserPaneId,
        directory: PathBuf,
        offset_y: f32,
        height: f32,
    ) -> Task<Message> {
        let viewport = ColumnViewport {
            offset_y: offset_y.max(0.0),
            height: height.max(1.0),
        };
        let Some(pane) = self.pane_by_id_mut(pane_id) else {
            return Task::none();
        };
        pane.column_viewports.insert(directory.clone(), viewport);
        self.schedule_column_directory_thumbnails_for_pane(
            pane_id,
            &directory,
            ThumbnailPriority::Focused,
        );
        Task::batch([self.pump_thumbnail_queue()])
    }

    pub(super) fn handle_list_scrolled(
        &mut self,
        pane_id: BrowserPaneId,
        offset_y: f32,
        height: f32,
    ) -> Task<Message> {
        let viewport = ColumnViewport {
            offset_y: offset_y.max(0.0),
            height: height.max(1.0),
        };
        if let Some(pane) = self.pane_by_id_mut(pane_id) {
            pane.list_viewport = Some(viewport);
        }
        self.schedule_visible_list_thumbnail_range_for_pane(pane_id, Some(viewport));
        Task::batch([
            self.schedule_visible_list_directory_summary_range_for_pane(pane_id, Some(viewport)),
            self.pump_thumbnail_queue(),
            self.load_more_search_results_near_end(pane_id),
        ])
    }

    /// 图标网格看得见的换了（滚动、换大小、条目变了）：只为这几项读缩略图、标签，搜索结果快到头了接着取。
    pub(super) fn show_grid_items(
        &mut self,
        pane_id: BrowserPaneId,
        items: Vec<Range<usize>>,
    ) -> Task<Message> {
        let location = self
            .pane_view(pane_id)
            .expect("报的窗格是画着的")
            .location
            .key();
        self.grid_shown.insert(pane_id, (location, items));
        self.schedule_visible_icon_grid_thumbnails_for_pane(pane_id);
        Task::batch([
            self.pump_thumbnail_queue(),
            self.load_more_search_results_near_end(pane_id),
        ])
    }

    /// 网格报过的看得见的那几段；换了位置、还没报时没有。
    pub(crate) fn grid_items_shown(&self, pane_id: BrowserPaneId) -> Option<&[Range<usize>]> {
        let pane = self.pane_view(pane_id)?;
        let (location, items) = self.grid_shown.get(&pane_id)?;
        (*location == pane.location.key()).then_some(items.as_slice())
    }

    pub(super) fn schedule_transfer_conflict_thumbnails(&mut self) -> Task<Message> {
        self.enqueue_current_transfer_conflict_thumbnail_requests();
        self.pump_thumbnail_queue()
    }

    /// 一张缩略图有结果了：腾出它占的那一路，马上开始排着的下一张。每张各自回来，不等同一批里的别的：
    /// 一张 8000×8000 的大图要解一秒多，原来一批（四路）都等它，另外三路做完小图就闲着（2026-12-09
    /// 对比测试：3000 个混合文件的图标视图，CPU 只用到一核多一点）。
    pub(super) fn accept_thumbnail(&mut self, outcome: ThumbnailLoadOutcome) -> Task<Message> {
        let command = self.settle_thumbnail_outcome(outcome);
        Task::batch([command, self.pump_thumbnail_queue()])
    }

    fn settle_thumbnail_outcome(&mut self, outcome: ThumbnailLoadOutcome) -> Task<Message> {
        let key = outcome.work.key();
        self.thumbnail_cache.finish(&key);

        match outcome.result {
            ThumbnailLoadResult::Ready(thumbnail) => {
                tracing::debug!(
                    target: "app_ui::thumbnail",
                    source = ?thumbnail.source,
                    purpose = ?outcome.work.purpose,
                    width = thumbnail.width,
                    height = thumbnail.height,
                    cache_hit = thumbnail.cache_hit,
                    key_prefix = %thumbnail.key.as_str().get(..12).unwrap_or(""),
                    "thumbnail loaded"
                );
                let is_current_request = self.is_current_thumbnail_request(&outcome.work.request);
                if !is_current_request {
                    self.requeue_drifted_thumbnail_request(&outcome.work);
                    if outcome.work.purpose == ThumbnailPurpose::Preview {
                        self.accept_preview_thumbnail_unavailable(&outcome.work.request);
                    }
                    return Task::none();
                }
                // 诊断埋点：插入的 key 与当前条目 key 不同 = 视图将永远查不到这份结果。
                if let Some(entry) = self.entry_for_path(outcome.work.request.shown_for()) {
                    if let Some(current_request) =
                        ThumbnailRequest::for_entry(entry, outcome.work.request.max_edge)
                    {
                        let inserted = thumbnail.key.as_str();
                        let current = current_request.key();
                        if inserted != current.as_str() {
                            tracing::warn!(
                                target: "app_ui::thumbnail",
                                source = ?thumbnail.source,
                                inserted_prefix = %inserted.get(..12).unwrap_or(""),
                                current_prefix = %current.as_str().get(..12).unwrap_or(""),
                                "inserted thumbnail key mismatches current entry key"
                            );
                        }
                    }
                }
                if outcome.work.request.cover_of.is_none() {
                    self.learn_shape_of_thumbnail(
                        &outcome.work.request.source,
                        (thumbnail.width, thumbnail.height),
                    );
                }
                let ready = self
                    .thumbnail_cache
                    .insert_ready(thumbnail, outcome.work.request.max_edge);
                if outcome.work.purpose == ThumbnailPurpose::Preview {
                    return self.accept_preview_thumbnail_ready(&outcome.work.request, ready);
                }
            }
            ThumbnailLoadResult::CacheMiss => {
                tracing::debug!(
                    target: "app_ui::thumbnail",
                    source = ?outcome.work.request.source,
                    purpose = ?outcome.work.purpose,
                    "cached thumbnail missed"
                );
                self.thumbnail_cache
                    .mark_failure(key, outcome.work.load_policy);
                if outcome.work.purpose == ThumbnailPurpose::Preview {
                    self.accept_preview_thumbnail_unavailable(&outcome.work.request);
                }
            }
            ThumbnailLoadResult::Failed(error) => {
                let log_error = sanitized_application_log_detail(&error);
                tracing::debug!(
                    target: "app_ui::thumbnail",
                    source = ?outcome.work.request.source,
                    purpose = ?outcome.work.purpose,
                    error = %log_error,
                    "thumbnail failed"
                );
                self.thumbnail_cache
                    .mark_failure(key, outcome.work.load_policy);
                if outcome.work.purpose == ThumbnailPurpose::Preview {
                    self.accept_preview_thumbnail_unavailable(&outcome.work.request);
                }
            }
        }
        Task::none()
    }

    pub(super) fn pump_thumbnail_queue(&mut self) -> Task<Message> {
        let works = self.thumbnail_cache.take_next_batch();
        if works.is_empty() {
            return Task::none();
        }
        tracing::debug!(
            target: "app_ui::thumbnail",
            count = works.len(),
            "thumbnail batch scheduled"
        );
        thumbnail_commands(self.thumbnail_cache.cache_dir().to_path_buf(), works)
    }

    fn schedule_interaction_thumbnails(&mut self) {
        if self
            .pane_view(self.active_pane_id())
            .is_some_and(|pane| match pane.view_mode {
                BrowserViewMode::List | BrowserViewMode::Columns => false,
                BrowserViewMode::Icons
                | BrowserViewMode::Gallery
                | BrowserViewMode::Compact
                | BrowserViewMode::PhotoWall => true,
            })
        {
            return;
        }

        if let Some(path) = self.tab().selected.clone() {
            if let Some(entry) = self.entry_for_path(&path).cloned() {
                self.enqueue_list_thumbnail_for_entry(
                    &entry,
                    self.active_entry_thumbnail_edge(),
                    ThumbnailPriority::Focused,
                );
                tracing::debug!(
                    target: "app_ui::thumbnail",
                    source = ?entry.path(),
                    interaction = "selected",
                    "interaction thumbnail enqueue"
                );
            }
        }

        if let Some(path) = self.hovered_entry.clone() {
            if let Some(entry) = self.entry_for_path(&path).cloned() {
                self.enqueue_list_thumbnail_for_entry(
                    &entry,
                    self.active_entry_thumbnail_edge(),
                    ThumbnailPriority::Focused,
                );
                tracing::debug!(
                    target: "app_ui::thumbnail",
                    source = ?entry.path(),
                    interaction = "hovered",
                    "interaction thumbnail enqueue"
                );
            }
        }
    }

    fn schedule_rendered_browser_thumbnails(&mut self) {
        for pane_id in self.pane_layout.visible_pane_ids() {
            self.schedule_rendered_browser_thumbnails_for_pane(pane_id);
        }
    }

    fn schedule_rendered_browser_thumbnails_for_pane(&mut self, pane_id: BrowserPaneId) {
        match self.pane_view(pane_id).map(|pane| pane.view_mode) {
            Some(BrowserViewMode::List) => {
                self.schedule_visible_list_thumbnails_for_pane(pane_id);
                return;
            }
            Some(
                BrowserViewMode::Icons
                | BrowserViewMode::Gallery
                | BrowserViewMode::Compact
                | BrowserViewMode::PhotoWall,
            ) => {
                self.schedule_visible_icon_grid_thumbnails_for_pane(pane_id);
                return;
            }
            Some(BrowserViewMode::Columns) => {}
            None => return,
        }

        let directories = rendered_column_directories_for_browser(self, pane_id);
        let focused_index = directories.len().saturating_sub(1);
        for (index, directory) in directories.iter().enumerate() {
            let priority = if index == focused_index {
                ThumbnailPriority::Focused
            } else {
                ThumbnailPriority::Visible
            };
            self.schedule_column_directory_thumbnails_for_pane(pane_id, directory, priority);
        }
    }

    fn schedule_visible_icon_grid_thumbnails_for_pane(&mut self, pane_id: BrowserPaneId) {
        self.want_photo_shapes(pane_id);
        let (Some(pane), Some(items)) = (self.pane_view(pane_id), self.grid_items_shown(pane_id))
        else {
            return;
        };
        let thumbnail_edge = self.entry_thumbnail_edge(pane.view_mode);
        let folder_photo_edge = self
            .folder_photo_edge_in(pane.view_mode)
            .filter(|_| pane.location.counts_folder_items());
        let location = pane.location.key();
        let placed = self.list_items(pane_id);
        // 报了以后条目可能少了，新的还没排、还没报：不在了的那几项没有条目。
        let shown = items
            .iter()
            .cloned()
            .flatten()
            .filter_map(|item| placed.entry_shown_at(pane, item).cloned())
            .collect::<Vec<_>>();
        let mut requests = shown
            .iter()
            .filter_map(|entry| ThumbnailRequest::for_entry(entry, thumbnail_edge))
            .collect::<Vec<_>>();
        let scope = thumbnail_scope_for_pane_location(pane_id, location);
        self.entry_attribute_reads.want(scope.clone(), &shown);
        if let Some(edge) = folder_photo_edge {
            requests.extend(self.want_folder_photos(&scope, &shown, edge));
        }
        let keep = requests
            .iter()
            .map(ThumbnailRequest::key)
            .collect::<Vec<_>>();
        self.thumbnail_cache.prune_scope_except(&scope, &keep);
        for request in requests {
            self.enqueue_list_thumbnail_request_for_scope(
                request,
                ThumbnailPriority::Visible,
                scope.clone(),
            );
        }
    }

    fn schedule_visible_list_thumbnails_for_pane(&mut self, pane_id: BrowserPaneId) {
        self.schedule_visible_list_thumbnail_range_for_pane(pane_id, None);
    }

    fn schedule_visible_list_thumbnail_range_for_pane(
        &mut self,
        pane_id: BrowserPaneId,
        viewport: Option<ColumnViewport>,
    ) {
        let Some(pane) = self.pane_view(pane_id) else {
            return;
        };
        let row_height = crate::list_view::list_row_height(self.user_config.list_view_density);
        let location = pane.location.key();
        // 初始预热行数必须由真实视口高度推导；固定行数在窗口较高时会让
        // 折叠线以下的可见条目永远等不到调度，只能靠 hover/滚动补救。
        let initial_rows = crate::list_view::list_initial_rows(
            self.main_window_height,
            self.user_config.list_view_density,
        );
        let layout = crate::transfer_placeholder_view::list_row_layout(self, pane, row_height);
        let range = viewport
            .map(|viewport| {
                layout.range_for_viewport(
                    crate::list_view::LIST_HEADER_HEIGHT,
                    viewport.offset_y,
                    viewport.height,
                    OVERSCAN_ROWS,
                )
            })
            .unwrap_or_else(|| layout.initial_range(initial_rows));
        let shown = layout
            .entries_in(pane, range.start..range.end)
            .map(|(_, visible_entry)| visible_entry.entry.clone())
            .collect::<Vec<_>>();
        let requests = shown
            .iter()
            .filter_map(|entry| ThumbnailRequest::for_entry(entry, LIST_THUMBNAIL_EDGE))
            .collect::<Vec<_>>();
        tracing::debug!(
            target: "app_ui::thumbnail",
            pane = %pane_id.key(),
            location = ?location,
            range_start = range.start,
            range_end = range.end,
            requests = requests.len(),
            "list thumbnail schedule"
        );
        let scope = thumbnail_scope_for_pane_location(pane_id, location);
        self.entry_attribute_reads.want(scope.clone(), &shown);
        let keep = requests
            .iter()
            .map(ThumbnailRequest::key)
            .collect::<Vec<_>>();
        self.thumbnail_cache.prune_scope_except(&scope, &keep);
        for request in requests {
            self.enqueue_list_thumbnail_request_for_scope(
                request,
                ThumbnailPriority::Visible,
                scope.clone(),
            );
        }
    }

    fn schedule_column_directory_thumbnails_for_pane(
        &mut self,
        pane_id: BrowserPaneId,
        directory: &Path,
        priority: ThumbnailPriority,
    ) {
        let shown = self.shown_entries_for_pane_directory(pane_id, directory);
        let scope =
            thumbnail_scope_for_pane_location(pane_id, LocationKey::Directory(directory.into()));
        self.entry_attribute_reads.want(scope.clone(), &shown);
        let requests = self.thumbnail_requests_for_pane_directory_range(pane_id, directory);
        let keep = requests
            .iter()
            .map(ThumbnailRequest::key)
            .collect::<Vec<_>>();
        self.thumbnail_cache.prune_scope_except(&scope, &keep);
        for request in requests {
            self.enqueue_list_thumbnail_request_for_scope(request, priority, scope.clone());
        }
    }

    /// 书架上看得见的那几个的缩略图。放上来的多半刚在列表里看过，已经做好了。
    pub(super) fn schedule_shelf_thumbnails(&mut self) {
        let requests: Vec<ThumbnailRequest> = self
            .shelf
            .shown()
            .iter()
            .filter_map(|item| ThumbnailRequest::for_entry(item, LIST_THUMBNAIL_EDGE))
            .collect();
        for request in requests {
            self.enqueue_thumbnail_request(
                request,
                ThumbnailPurpose::List,
                ThumbnailPriority::Visible,
            );
        }
    }

    fn enqueue_list_thumbnail_for_entry(
        &mut self,
        entry: &DirectoryEntry,
        max_edge: u32,
        priority: ThumbnailPriority,
    ) {
        let Some(request) = ThumbnailRequest::for_entry(entry, max_edge) else {
            return;
        };
        self.enqueue_thumbnail_request(request, ThumbnailPurpose::List, priority);
    }

    fn enqueue_current_transfer_conflict_thumbnail_requests(&mut self) {
        let requests = self
            .transfer_conflict
            .as_ref()
            .and_then(|state| state.current_conflict())
            .map(|conflict| {
                [
                    request_for_transfer_conflict_path(
                        &conflict.target,
                        &conflict.target_metadata,
                        TRANSFER_CONFLICT_THUMBNAIL_EDGE,
                    ),
                    request_for_transfer_conflict_path(
                        &conflict.source,
                        &conflict.source_metadata,
                        TRANSFER_CONFLICT_THUMBNAIL_EDGE,
                    ),
                ]
            });

        let Some(requests) = requests else {
            return;
        };

        for request in requests.into_iter().flatten() {
            self.enqueue_thumbnail_request(
                request,
                ThumbnailPurpose::TransferConflict,
                ThumbnailPriority::Focused,
            );
        }
    }

    pub(super) fn enqueue_thumbnail_request(
        &mut self,
        request: ThumbnailRequest,
        purpose: ThumbnailPurpose,
        priority: ThumbnailPriority,
    ) {
        match self.thumbnail_load_policy_for_path(&request.source) {
            ThumbnailLoadPolicy::LoadOrGenerate => {
                self.thumbnail_cache
                    .enqueue_request(request, purpose, priority);
            }
            ThumbnailLoadPolicy::CacheOnly => {
                self.thumbnail_cache
                    .enqueue_cached_request(request, purpose, priority);
            }
        }
    }

    fn enqueue_list_thumbnail_request_for_scope(
        &mut self,
        request: ThumbnailRequest,
        priority: ThumbnailPriority,
        scope: ThumbnailScope,
    ) {
        match self.thumbnail_load_policy_for_path(&request.source) {
            ThumbnailLoadPolicy::LoadOrGenerate => {
                self.thumbnail_cache.enqueue_request_for_scope(
                    request,
                    ThumbnailPurpose::List,
                    priority,
                    scope,
                );
            }
            ThumbnailLoadPolicy::CacheOnly => {
                self.thumbnail_cache.enqueue_cached_request_for_scope(
                    request,
                    ThumbnailPurpose::List,
                    priority,
                    scope,
                );
            }
        }
    }

    pub(super) fn thumbnail_load_policy_for_path(&self, path: &Path) -> ThumbnailLoadPolicy {
        let remote_without_downloads =
            self.path_is_remote_mount(path) && !self.remote_list_thumbnail_downloads_enabled();
        if remote_without_downloads || self.is_seen_as_administrator(path) {
            ThumbnailLoadPolicy::CacheOnly
        } else {
            ThumbnailLoadPolicy::LoadOrGenerate
        }
    }

    fn thumbnail_requests_for_pane_directory_range(
        &self,
        pane_id: BrowserPaneId,
        directory: &Path,
    ) -> Vec<ThumbnailRequest> {
        let Some(entries) = self.entries_for_pane_directory(pane_id, directory) else {
            return Vec::new();
        };
        if entries.is_empty() {
            return Vec::new();
        }

        let (start, end) =
            self.thumbnail_range_for_pane_directory(pane_id, directory, entries.len());
        entries[start..end]
            .iter()
            .filter_map(|entry| ThumbnailRequest::for_entry(entry, COLUMN_THUMBNAIL_EDGE))
            .collect()
    }

    /// 多栏里一栏正显示的条目（和缩略图同一个范围）。
    fn shown_entries_for_pane_directory(
        &self,
        pane_id: BrowserPaneId,
        directory: &Path,
    ) -> Vec<DirectoryEntry> {
        let Some(entries) = self.entries_for_pane_directory(pane_id, directory) else {
            return Vec::new();
        };
        let (start, end) =
            self.thumbnail_range_for_pane_directory(pane_id, directory, entries.len());
        entries[start..end].to_vec()
    }

    fn entries_for_pane_directory(
        &self,
        pane_id: BrowserPaneId,
        directory: &Path,
    ) -> Option<&[DirectoryEntry]> {
        let tab = self.pane_by_id(pane_id)?.tab();
        if tab.current_directory() == Some(directory) {
            return Some(&tab.entries);
        }

        tab.expanded_directories
            .get(directory)
            .map(|expanded| expanded.entries.as_slice())
    }

    fn thumbnail_range_for_pane_directory(
        &self,
        pane_id: BrowserPaneId,
        directory: &Path,
        len: usize,
    ) -> (usize, usize) {
        let geometry = crate::three_column_view::ColumnGeometry::for_level(
            self.user_config.columns_view_density,
        );
        let range = self
            .column_viewport_for_pane_directory(pane_id, directory)
            .map(|viewport| {
                crate::three_column_view::column_virtual_range_for_viewport(
                    len,
                    viewport.offset_y,
                    viewport.height,
                    OVERSCAN_ROWS,
                    geometry,
                )
            })
            .unwrap_or_else(|| {
                initial_virtual_range(
                    len,
                    geometry.entry_scroll_height,
                    crate::three_column_view::column_initial_rows(
                        self.main_window_height,
                        self.user_config.columns_view_density,
                    ),
                )
            });
        (range.start, range.end)
    }

    fn column_viewport_for_pane_directory(
        &self,
        pane_id: BrowserPaneId,
        directory: &Path,
    ) -> Option<ColumnViewport> {
        self.pane_by_id(pane_id)
            .and_then(|pane| pane.column_viewports.get(directory).copied())
    }

    fn is_current_thumbnail_request(&self, request: &ThumbnailRequest) -> bool {
        self.entry_for_path(request.shown_for())
            .is_some_and(|entry| thumbnail_request_matches_entry(entry, request))
            || self.folder_photos.still_shows(request)
            || self
                .panes
                .iter()
                .any(|pane| thumbnail_request_matches_pane(pane, request))
            || self
                .shelf
                .listed()
                .iter()
                .any(|item| thumbnail_request_matches_entry(item, request))
            || self
                .transfer_conflict
                .as_ref()
                .is_some_and(|state| thumbnail_request_matches_transfer_conflict(state, request))
    }

    /// 被拒结果里条目仍在、只是请求 key 漂移时（inflight 期间条目元数据落地：
    /// 初始扫描的 Pending → demand 填充、增量应用预填真实值），用当前条目的
    /// key 重新入队。否则该条目在 hover/滚动重新调度前一直显示占位图标。
    fn requeue_drifted_thumbnail_request(&mut self, work: &ThumbnailWork) {
        let Some(entry) = self.entry_for_path(work.request.shown_for()) else {
            return;
        };
        let Some(request) = ThumbnailRequest::for_entry(entry, work.request.max_edge) else {
            return;
        };
        if request.key() == work.request.key() {
            return;
        }
        tracing::debug!(
            target: "app_ui::thumbnail",
            source = ?work.request.source,
            purpose = ?work.purpose,
            "thumbnail request key drifted; requeueing with current entry metadata"
        );
        match (work.load_policy, work.scope.clone()) {
            (ThumbnailLoadPolicy::LoadOrGenerate, Some(scope)) => self
                .thumbnail_cache
                .enqueue_request_for_scope(request, work.purpose, work.priority, scope),
            (ThumbnailLoadPolicy::LoadOrGenerate, None) => {
                let _ = self
                    .thumbnail_cache
                    .enqueue_request(request, work.purpose, work.priority);
            }
            (ThumbnailLoadPolicy::CacheOnly, Some(scope)) => {
                self.thumbnail_cache.enqueue_cached_request_for_scope(
                    request,
                    work.purpose,
                    work.priority,
                    scope,
                );
            }
            (ThumbnailLoadPolicy::CacheOnly, None) => {
                self.thumbnail_cache
                    .enqueue_cached_request(request, work.purpose, work.priority);
            }
        }
    }

    fn active_entry_thumbnail_edge(&self) -> u32 {
        self.entry_thumbnail_edge(self.tab().view_mode())
    }

    /// 这种看法里一个条目的图标要多大的缩略图。画廊的小图和列表用同一份。
    fn entry_thumbnail_edge(&self, view_mode: BrowserViewMode) -> u32 {
        match view_mode {
            BrowserViewMode::Columns => COLUMN_THUMBNAIL_EDGE,
            BrowserViewMode::Icons => {
                bennu_theme::icon_grid_geometry::thumbnail_edge(self.user_config.icons_icon_edge())
            }
            BrowserViewMode::List | BrowserViewMode::Gallery | BrowserViewMode::Compact => {
                LIST_THUMBNAIL_EDGE
            }
            BrowserViewMode::PhotoWall => wall_photo_edge(self.user_config.photo_wall_row()),
        }
    }

    /// 这种看法里文件夹露出来的照片要多大的缩略图，图标小的不露。画廊中间那张大的另外要（[`super::gallery`]）。
    fn folder_photo_edge_in(&self, view_mode: BrowserViewMode) -> Option<u32> {
        folder_photo_edge(match view_mode {
            BrowserViewMode::Icons => self.user_config.icons_icon_side(),
            BrowserViewMode::Gallery => FILM_ICON,
            BrowserViewMode::PhotoWall => wall_icon_side(self.user_config.photo_wall_row()),
            BrowserViewMode::List | BrowserViewMode::Compact | BrowserViewMode::Columns => {
                return None
            }
        })
    }
}

fn rendered_column_directories_for_browser(
    browser: &FileBrowser,
    pane_id: BrowserPaneId,
) -> Vec<PathBuf> {
    browser
        .pane_view(pane_id)
        .map(crate::three_column_view::column_directories_for_pane)
        .unwrap_or_default()
}

fn thumbnail_request_matches_entry(entry: &DirectoryEntry, request: &ThumbnailRequest) -> bool {
    ThumbnailRequest::for_entry(entry, request.max_edge)
        .is_some_and(|current| current.key() == request.key())
}

fn thumbnail_request_matches_pane(pane: &BrowserPane, request: &ThumbnailRequest) -> bool {
    let tab = pane.tab();
    pane_entry(&tab.entries, &tab.expanded_directories, request.shown_for())
        .is_some_and(|entry| thumbnail_request_matches_entry(entry, request))
}

fn thumbnail_request_matches_transfer_conflict(
    state: &crate::model::TransferConflictState,
    request: &ThumbnailRequest,
) -> bool {
    state.current_conflict().is_some_and(|conflict| {
        thumbnail_request_matches_transfer_conflict_path(
            &conflict.target,
            &conflict.target_metadata,
            request,
        ) || thumbnail_request_matches_transfer_conflict_path(
            &conflict.source,
            &conflict.source_metadata,
            request,
        )
    })
}

fn thumbnail_request_matches_transfer_conflict_path(
    path: &Path,
    metadata: &file_core::TransferConflictMetadata,
    request: &ThumbnailRequest,
) -> bool {
    request_for_transfer_conflict_path(path, metadata, request.max_edge)
        .is_some_and(|current| current.key() == request.key())
}

fn thumbnail_scope_for_pane_location(
    pane_id: BrowserPaneId,
    location: LocationKey,
) -> ThumbnailScope {
    ThumbnailScope::PaneLocation {
        pane_id: pane_id.key(),
        location,
    }
}

#[cfg(test)]
mod tests;
