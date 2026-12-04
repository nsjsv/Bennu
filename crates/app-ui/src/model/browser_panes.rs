use std::collections::HashMap;
use std::path::{Path, PathBuf};

use file_core::{
    DirectoryDiscovery, DirectoryEntry, ResolvedEntryChange, ScanOptions, SortDirection, SortField,
    TrashEntry,
};
use tokio_util::sync::CancellationToken;

use crate::thumbnail_cache::ColumnViewport;
use file_operations::{
    completed_migrations_change_path, completed_migrations_leaving_directory_tree,
    completed_migrations_move_within_directory_tree, completed_migrations_touch_directory_tree,
    path_after_completed_migrations, CompletedPathMigration,
};

use super::path_migration::{
    cancel_and_clear_expanded_directories, detach_directory_discovery, migrate_directory_entries,
    migrate_directory_entry, migrate_expanded_directories, migrate_optional_path,
    migrate_path_map_keys, retain_optional_path_outside_subtree,
};
use super::{
    displayed_address_directory, BrowserLocation, HistoryEntry, IconGridExpansionState,
    LocationReadFailure, ReadFailureReason, TabDropDestination,
};

mod load_requests;
pub(crate) use load_requests::{
    DirectoryExpansionLoadContext, DirectoryLoadFailure, DirectoryLoadRequest,
    DirectoryMetadataLoadContext, DirectoryMetadataLoadFailure, DirectoryMetadataLoadRequest,
    ExpandedDirectoryLoadRequest,
};

mod entry_snapshot;
pub(crate) use entry_snapshot::{next_content_revision, path_hash, DirectoryEntrySnapshot};
mod selected_paths;
pub(crate) use selected_paths::{SelectedItem, SelectedPaths, SelectionChange, SelectionMark};

pub(crate) fn empty_directory_entry_snapshot() -> DirectoryEntrySnapshot {
    DirectoryEntrySnapshot::default()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct BrowserPaneId(pub(crate) u64);

impl BrowserPaneId {
    pub(crate) const PRIMARY: Self = Self(0);

    pub(crate) fn key(self) -> u64 {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct IconGridExpansionSessionId(u64);

impl IconGridExpansionSessionId {
    pub(crate) fn new(value: u64) -> Self {
        Self(value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct ListExpansionFollowSessionId(u64);

impl ListExpansionFollowSessionId {
    pub(crate) fn new(value: u64) -> Self {
        Self(value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DirectoryCollectionPhase {
    /// 列表从空开始填：分批结果陆续追加，空列表显示加载中。
    Discovering,
    Ready,
    /// 列表是完整的，一次替换它的扫描在跑：照常显示和使用旧列表，分批结果不追加，
    /// 结果落地时整体替换。界面上等同 Ready，增量变化上等同 Discovering（排队重放）。
    Refreshing,
}

impl DirectoryCollectionPhase {
    pub(crate) fn is_discovering(self) -> bool {
        matches!(self, Self::Discovering)
    }

    /// 有扫描在跑：期间到达的变化要排队，落地后重放。
    pub(crate) fn scan_in_flight(self) -> bool {
        matches!(self, Self::Discovering | Self::Refreshing)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DirectoryOrderPhase {
    Ready {
        field: SortField,
        direction: SortDirection,
    },
    WaitingForMetadata {
        request_generation: u64,
        field: SortField,
        direction: SortDirection,
    },
}

impl DirectoryOrderPhase {
    pub(crate) fn is_ready(self) -> bool {
        matches!(self, Self::Ready { .. })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SplitAxis {
    Horizontal,
    Vertical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SplitRegion {
    Left,
    Right,
    Top,
    Bottom,
}

impl SplitRegion {
    pub(crate) fn axis(self) -> SplitAxis {
        match self {
            Self::Left | Self::Right => SplitAxis::Horizontal,
            Self::Top | Self::Bottom => SplitAxis::Vertical,
        }
    }

    pub(crate) fn places_dragged_first(self) -> bool {
        matches!(self, Self::Left | Self::Top)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BrowserPaneLayout {
    Single {
        active: BrowserPaneId,
    },
    Split {
        axis: SplitAxis,
        first: BrowserPaneId,
        second: BrowserPaneId,
        active: BrowserPaneId,
        first_portion: u16,
    },
}

impl BrowserPaneLayout {
    pub(crate) fn active(self) -> BrowserPaneId {
        match self {
            Self::Single { active } | Self::Split { active, .. } => active,
        }
    }

    pub(crate) fn visible_pane_ids(self) -> Vec<BrowserPaneId> {
        match self {
            Self::Single { active } => vec![active],
            Self::Split { first, second, .. } => vec![first, second],
        }
    }

    pub(crate) fn with_active(self, next_active: BrowserPaneId) -> Self {
        match self {
            Self::Single { .. } => Self::Single {
                active: next_active,
            },
            Self::Split {
                axis,
                first,
                second,
                first_portion,
                ..
            } => Self::Split {
                axis,
                first,
                second,
                active: next_active,
                first_portion,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BrowserViewMode {
    Columns,
    List,
    Icons,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct ColumnBrowserViewport {
    pub(crate) offset_x: f32,
    pub(crate) width: f32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct IconGridViewport {
    pub(crate) offset_y: f32,
    pub(crate) width: f32,
    pub(crate) height: f32,
}

#[derive(Debug, Clone)]
pub(crate) struct DirectoryLoadingPlaceholder {
    pub(crate) before_height: f32,
    pub(crate) entries: Vec<DirectoryLoadingPlaceholderEntry>,
    pub(crate) after_height: f32,
}

#[derive(Debug, Clone)]
pub(crate) struct DirectoryLoadingPlaceholderEntry {
    pub(crate) entry: DirectoryEntry,
    pub(crate) depth: usize,
    pub(crate) animation_progress: f32,
    /// 正常列表里这一行的条纹序号（行流的条纹规则见 `ListTransferRow`）。
    pub(crate) stripe_index: usize,
    pub(crate) trailing_status_height: f32,
}

/// 窗格：一组标签，加上只属于窗格自己的加载与滚动状态。浏览状态（目录、
/// 条目、选择、历史……）只存在于标签里；窗格同一时刻只加载活动标签，所以
/// 加载代号、取消令牌、占位和滚动视口跟着窗格走。「活动标签」只是
/// `active_tab_id` 这个引用，`tab()` 取到的就是唯一的那份。
#[derive(Debug, Clone)]
pub(crate) struct BrowserPane {
    pub(crate) id: BrowserPaneId,
    pub(crate) tabs: Vec<BrowserTab>,
    pub(crate) active_tab_id: usize,
    pub(crate) directory_loading_placeholder: Option<DirectoryLoadingPlaceholder>,
    pub(crate) column_browser_viewport: ColumnBrowserViewport,
    /// 多栏视图每一栏的滚动位置，键是那一栏的目录。
    pub(crate) column_viewports: HashMap<PathBuf, ColumnViewport>,
    /// 列表视图主区域的滚动位置。主区域可能是回收站，没有目录可当键，所以与
    /// 多栏各栏分开存。
    pub(crate) list_viewport: Option<ColumnViewport>,
    /// 列表视图上次排好的行流（派生数据，输入变了自己重排，见 `list_row_layout`）。
    pub(crate) list_rows: crate::transfer_placeholder_view::ListRowCache,
    /// 图标视图上次排好的格子（同上，见 `icon_grid_cell_plan`）。
    pub(crate) icon_cells: crate::icon_grid_layout::IconGridCellCache,
    /// 状态栏上次算的当前目录统计（同上，见 `directory_file_totals`）。
    pub(crate) directory_totals: crate::selection_summary::DirectoryTotalsCache,
    /// 多栏各栏上次算的传输占位位置（同上，见 `column_merged_items`）。
    pub(crate) column_placements: crate::transfer_placeholder_view::ColumnPlacementCache,
    /// 底栏、信息面板上次算的选中统计（同上，见 `selection_summary`）。
    pub(crate) selection_summary: crate::selection_summary::SelectionSummaryCache,
    pub(crate) directory_load_generation: u64,
    pub(crate) directory_load_cancel: Option<CancellationToken>,
}

/// 标签迁移路径后对窗格层面的影响，由窗格对其活动标签落实。
#[derive(Default)]
struct TabMigrationEffect {
    load_interrupted: bool,
    cached_tree: CachedTreeEffect,
    /// 移出这棵树的源路径：窗格按目录记的多栏滚动位置跟着丢。
    departed: Vec<PathBuf>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum CachedTreeEffect {
    #[default]
    Kept,
    PathsMigrated,
}

impl BrowserPane {
    pub(crate) fn new(id: BrowserPaneId, tab: BrowserTab) -> Self {
        let active_tab_id = tab.id;
        Self::with_tabs(id, vec![tab], active_tab_id)
    }

    /// 调用方保证 `active_tab_id` 在 `tabs` 里（窗格的不变量）。
    pub(crate) fn with_tabs(
        id: BrowserPaneId,
        tabs: Vec<BrowserTab>,
        active_tab_id: usize,
    ) -> Self {
        debug_assert!(tabs.iter().any(|tab| tab.id == active_tab_id));
        Self {
            id,
            active_tab_id,
            tabs,
            directory_loading_placeholder: None,
            column_browser_viewport: ColumnBrowserViewport::default(),
            column_viewports: HashMap::new(),
            list_viewport: None,
            list_rows: Default::default(),
            icon_cells: Default::default(),
            directory_totals: Default::default(),
            column_placements: Default::default(),
            selection_summary: Default::default(),
            directory_load_generation: 0,
            directory_load_cancel: None,
        }
    }

    /// 窗格的活动标签。「`active_tab_id` 必在 `tabs` 里」是窗格的不变量，
    /// 由新建、关闭、拆分、合并、会话恢复这几个改变标签集合的入口维护。
    pub(crate) fn tab(&self) -> &BrowserTab {
        self.tabs
            .iter()
            .find(|tab| tab.id == self.active_tab_id)
            .expect("a pane owns its active tab")
    }

    pub(crate) fn tab_mut(&mut self) -> &mut BrowserTab {
        let active_tab_id = self.active_tab_id;
        self.tabs
            .iter_mut()
            .find(|tab| tab.id == active_tab_id)
            .expect("a pane owns its active tab")
    }

    /// 切换活动标签。占位属于离开的那个目录，不带给新标签。
    pub(crate) fn activate_tab(&mut self, tab_id: usize) {
        debug_assert!(self.tabs.iter().any(|tab| tab.id == tab_id));
        self.active_tab_id = tab_id;
        self.directory_loading_placeholder = None;
    }

    /// 开始活动标签的一次目录加载：作废上一次（取消令牌、换代号），迟到的
    /// 响应按代号被拒收。
    pub(crate) fn begin_directory_load(
        &mut self,
        path: PathBuf,
    ) -> (DirectoryLoadRequest, CancellationToken) {
        self.cancel_directory_load();
        self.tab_mut().read_failure = None;
        let cancellation = CancellationToken::new();
        self.directory_load_cancel = Some(cancellation.clone());
        let request = DirectoryLoadRequest {
            pane_id: self.id,
            path,
            generation: self.directory_load_generation,
        };
        (request, cancellation)
    }

    /// 作废进行中的加载但不发起新的：令牌取消、代号前进、丢弃半成品 discovery。
    pub(crate) fn cancel_directory_load(&mut self) {
        if let Some(cancel) = self.directory_load_cancel.take() {
            cancel.cancel();
        }
        self.directory_load_generation = self.directory_load_generation.wrapping_add(1);
        self.tab_mut().directory_discovery = None;
    }

    pub(crate) fn migrate_completed_paths(&mut self, migrations: &[CompletedPathMigration]) {
        let active_tab_id = self.active_tab_id;
        let mut active_effect = TabMigrationEffect::default();
        for tab in &mut self.tabs {
            let effect = tab.migrate_completed_paths(migrations);
            if tab.id == active_tab_id {
                active_effect = effect;
            }
        }
        if active_effect.load_interrupted {
            self.cancel_current_directory_load();
        }
        for departed in &active_effect.departed {
            self.column_viewports
                .retain(|directory, _| !directory.starts_with(departed));
        }
        match active_effect.cached_tree {
            CachedTreeEffect::Kept => {}
            CachedTreeEffect::PathsMigrated => {
                if let Some(placeholder) = &mut self.directory_loading_placeholder {
                    for placeholder_entry in &mut placeholder.entries {
                        migrate_directory_entry(&mut placeholder_entry.entry, migrations);
                    }
                }
                migrate_path_map_keys(&mut self.column_viewports, migrations);
            }
        }
    }

    pub(crate) fn recover_from_unavailable_directory(
        &mut self,
        unavailable_directory: &Path,
        parent_directory: PathBuf,
    ) {
        let tab = self.tab_mut();
        tab.forget_history_into(unavailable_directory, &parent_directory);
        tab.location = BrowserLocation::Directory(parent_directory);
        tab.trash_entries.clear();
        tab.invalidate_cached_directory_tree();
        tab.directory_collection_phase = DirectoryCollectionPhase::Discovering;
        tab.directory_discovery = None;
        self.reset_directory_view();
    }

    pub(crate) fn discard_unavailable_directory_subtree(&mut self, unavailable_directory: &Path) {
        self.tab_mut()
            .discard_unavailable_directory_subtree(unavailable_directory);
        self.directory_loading_placeholder = None;
        self.column_viewports
            .retain(|path, _| !path.starts_with(unavailable_directory));
    }

    fn cancel_current_directory_load(&mut self) {
        if let Some(cancellation) = self.directory_load_cancel.take() {
            cancellation.cancel();
        }
        // File-operation callers synchronously schedule the replacement load; that
        // request owns the single generation advance for the whole commit batch.
        let tab = self.tab_mut();
        detach_directory_discovery(
            tab.entries.make_mut().as_mut_slice(),
            &mut tab.directory_discovery,
            &mut tab.directory_order_phase,
        );
        tab.directory_collection_phase = DirectoryCollectionPhase::Ready;
    }

    /// 活动标签换了目录或缓存的目录树作废时，窗格自己持有的那部分：占位与
    /// 多栏滚动位置。
    pub(crate) fn reset_directory_view(&mut self) {
        self.directory_loading_placeholder = None;
        self.column_browser_viewport = ColumnBrowserViewport::default();
        self.column_viewports.clear();
        self.list_viewport = None;
    }
}

/// 一个标签的全部浏览状态。每个标签只存一份：活动窗格的活动标签与其它
/// 标签没有区别，只是被引用得更多。
#[derive(Debug, Clone)]
pub(crate) struct BrowserTab {
    pub(crate) id: usize,
    pub(crate) location: BrowserLocation,
    pub(crate) entries: DirectoryEntrySnapshot,
    pub(crate) directory_discovery: Option<DirectoryDiscovery>,
    pub(crate) trash_entries: Vec<TrashEntry>,
    pub(crate) read_failure: Option<LocationReadFailure>,
    pub(crate) selected: Option<PathBuf>,
    pub(crate) selected_paths: SelectedPaths,
    pub(crate) selection_anchor: Option<PathBuf>,
    pub(crate) deepest_open_column_directory: Option<PathBuf>,
    /// 用户点名要去的路径（地址栏、定位找到的文件），见 `ScanOptions::revealed_path`。
    /// 一直留到离开这棵目录树：在栏里点到别处时，上一级栏里那个隐藏条目还在，点得回去。
    pub(crate) revealed_path: Option<PathBuf>,
    pub(crate) expanded_directories: HashMap<PathBuf, ExpandedDirectory>,
    /// 用户给这个标签选的视图，会话保存的也是它；实际显示方式见 `view_mode()`。
    chosen_view_mode: BrowserViewMode,
    pub(crate) back_stack: Vec<HistoryEntry>,
    pub(crate) forward_stack: Vec<HistoryEntry>,
    pub(crate) directory_collection_phase: DirectoryCollectionPhase,
    pub(crate) directory_order_phase: DirectoryOrderPhase,
    /// 目录 → 它正在被扫描时到达、还没落到列表上的变化。
    pub(crate) pending_changes: HashMap<PathBuf, PendingDirectoryChanges>,
}

/// 一次扫描期间到达的目录变化，按到达顺序排队，等这次扫描落地后重放到结果上。
/// 扫描读到的是启动那一刻的磁盘状态，期间的变化不排队就会被快照覆盖。
#[derive(Debug, Clone)]
pub(crate) struct PendingDirectoryChanges {
    /// 排队时该目录那次扫描的代号。换了新扫描（代号前进）这份就作废：新扫描
    /// 读到的已是这些变化之后的磁盘状态，重放只会把旧事件再套一遍。靠代号
    /// 比对失效，所有重新发起扫描的入口就不必各自记得清队列。
    scan_generation: u64,
    changes: Vec<ResolvedEntryChange>,
}

impl BrowserTab {
    /// 正在看的真实目录；回收站没有。
    pub(crate) fn current_directory(&self) -> Option<&Path> {
        self.location.directory()
    }

    /// 正在看的位置读不出来的原因。
    pub(crate) fn read_failure_here(&self) -> Option<&ReadFailureReason> {
        self.read_failure
            .as_ref()
            .filter(|failure| failure.location == self.location.key())
            .map(|failure| &failure.reason)
    }

    pub(crate) fn fail_to_read_here(&mut self, reason: ReadFailureReason) {
        self.read_failure = Some(LocationReadFailure {
            location: self.location.key(),
            reason,
        });
    }

    /// 这个标签列目录的规则：全局的显示与排序选项，加上本标签的点名路径。
    pub(crate) fn listing_options(&self, base: &ScanOptions) -> ScanOptions {
        ScanOptions {
            revealed_path: self.revealed_path.clone(),
            ..base.clone()
        }
    }

    /// 这个位置实际的显示方式。分栏要沿一串目录展开，回收站、搜索结果和局域网不是目录，选了
    /// 分栏也按列表显示。
    pub(crate) fn view_mode(&self) -> BrowserViewMode {
        self.view_mode_when_chosen(self.chosen_view_mode)
    }

    /// 在这个位置选了 `chosen` 时实际的显示方式。
    pub(crate) fn view_mode_when_chosen(&self, chosen: BrowserViewMode) -> BrowserViewMode {
        match (&self.location, chosen) {
            (
                BrowserLocation::Trash
                | BrowserLocation::Search(_)
                | BrowserLocation::Network(_)
                | BrowserLocation::Administrator(_),
                BrowserViewMode::Columns,
            ) => BrowserViewMode::List,
            (_, chosen) => chosen,
        }
    }

    pub(crate) fn chosen_view_mode(&self) -> BrowserViewMode {
        self.chosen_view_mode
    }

    pub(crate) fn choose_view_mode(&mut self, view_mode: BrowserViewMode) {
        self.chosen_view_mode = view_mode;
    }

    /// 把文件拖到这个标签上时放到哪儿；搜索结果、局域网不是放文件的地方。
    pub(crate) fn file_drop_destination(&self) -> Option<TabDropDestination> {
        match &self.location {
            BrowserLocation::Trash => Some(TabDropDestination::Trash),
            BrowserLocation::Directory(directory) => Some(TabDropDestination::Directory(
                displayed_address_directory(
                    directory,
                    self.view_mode(),
                    self.deepest_open_column_directory.as_ref(),
                )
                .to_path_buf(),
            )),
            BrowserLocation::Search(_)
            | BrowserLocation::Network(_)
            | BrowserLocation::Administrator(_) => None,
        }
    }

    pub(crate) fn directory(id: usize, directory: PathBuf) -> Self {
        Self::at(id, BrowserLocation::Directory(directory))
    }

    pub(crate) fn trash(id: usize) -> Self {
        Self::at(id, BrowserLocation::Trash)
    }

    pub(crate) fn at(id: usize, location: BrowserLocation) -> Self {
        Self {
            id,
            location,
            entries: empty_directory_entry_snapshot(),
            directory_discovery: None,
            trash_entries: Vec::new(),
            read_failure: None,
            selected: None,
            selected_paths: SelectedPaths::default(),
            selection_anchor: None,
            deepest_open_column_directory: None,
            revealed_path: None,
            expanded_directories: HashMap::new(),
            chosen_view_mode: BrowserViewMode::Columns,
            back_stack: Vec::new(),
            forward_stack: Vec::new(),
            directory_collection_phase: DirectoryCollectionPhase::Discovering,
            directory_order_phase: DirectoryOrderPhase::Ready {
                field: SortField::Name,
                direction: SortDirection::Ascending,
            },
            pending_changes: HashMap::new(),
        }
    }

    pub(crate) fn queue_changes_during_scan(
        &mut self,
        directory: &Path,
        scan_generation: u64,
        changes: &[ResolvedEntryChange],
    ) {
        let pending = self
            .pending_changes
            .entry(directory.to_path_buf())
            .or_insert_with(|| PendingDirectoryChanges {
                scan_generation,
                changes: Vec::new(),
            });
        if pending.scan_generation != scan_generation {
            pending.scan_generation = scan_generation;
            pending.changes.clear();
        }
        pending.changes.extend_from_slice(changes);
    }

    /// 取走 `scan_generation` 这次扫描期间排队的变化。调用方已确认这次扫描
    /// 就是该目录当前的扫描，所以其它代号的队列属于被取代的扫描，直接丢弃。
    pub(crate) fn take_changes_queued_during_scan(
        &mut self,
        directory: &Path,
        scan_generation: u64,
    ) -> Vec<ResolvedEntryChange> {
        let changes = self
            .pending_changes
            .remove(directory)
            .filter(|pending| pending.scan_generation == scan_generation)
            .map(|pending| pending.changes)
            .unwrap_or_default();
        // 队列只属于标签仍在显示的目录；导航走开后遗留的队列在此清掉。
        let current_directory = self.location.directory();
        let expanded_directories = &self.expanded_directories;
        self.pending_changes.retain(|queued_directory, _| {
            current_directory == Some(queued_directory.as_path())
                || expanded_directories.contains_key(queued_directory)
        });
        changes
    }

    /// 目录消失后让历史不再指向它（及其子树），也不让「后退」落回 `landing`
    /// 自己。
    pub(crate) fn forget_history_into(&mut self, unavailable_directory: &Path, landing: &Path) {
        self.back_stack
            .retain(|entry| !entry.lies_in(unavailable_directory));
        while self
            .back_stack
            .last()
            .is_some_and(|entry| entry.is_directory(landing))
        {
            self.back_stack.pop();
        }
        self.forward_stack
            .retain(|entry| !entry.lies_in(unavailable_directory));
    }

    /// 离开当前位置时记进历史的一站；回收站不进历史。
    pub(crate) fn history_entry(&self) -> Option<HistoryEntry> {
        match &self.location {
            BrowserLocation::Directory(directory) => {
                Some(HistoryEntry::Directory(directory.clone()))
            }
            BrowserLocation::Search(search) => Some(HistoryEntry::Search(search.recall())),
            BrowserLocation::Network(place) => Some(HistoryEntry::Network(place.clone())),
            BrowserLocation::Administrator(directory) => {
                Some(HistoryEntry::Administrator(directory.clone()))
            }
            BrowserLocation::Trash => None,
        }
    }

    /// 离开当前目录树：取消展开目录的加载，清空展开状态与多栏链。
    pub(crate) fn close_expanded_directories(&mut self) {
        self.deepest_open_column_directory = None;
        self.revealed_path = None;
        cancel_and_clear_expanded_directories(&mut self.expanded_directories);
    }

    pub(crate) fn clear_selection(&mut self) {
        self.selected = None;
        self.selected_paths.clear();
        self.selection_anchor = None;
    }

    /// `directory` 的列表整个换成新读到的之后：在这个目录里选中、新列表里却没有的（读之前就
    /// 没了）不再选着，和增量变化删掉条目时一样；子文件夹里的选择不归这次列表管。
    pub(crate) fn drop_selection_missing_from(&mut self, directory: &Path) {
        let in_directory = |path: &Path| path.parent() == Some(directory);
        if !self
            .selected
            .as_deref()
            .into_iter()
            .chain(self.selected_paths.iter())
            .any(in_directory)
        {
            return;
        }
        let entries = &self.entries;
        let missing = |path: &Path| in_directory(path) && entries.position(path).is_none();
        self.selected_paths.retain(|path| !missing(path));
        if self.selected.as_deref().is_some_and(missing) {
            self.selected = None;
        }
        if self.selection_anchor.as_deref().is_some_and(missing) {
            self.selection_anchor = None;
        }
    }

    /// 只保留仍是主列表直接条目的选择（切换到/离开图标视图时展开内容不再可见）。
    pub(crate) fn retain_direct_entry_selection(&mut self) {
        retain_direct_entry_selection(
            &self.entries,
            &mut self.selected,
            &mut self.selected_paths,
            &mut self.selection_anchor,
        );
    }

    fn migrate_completed_paths(
        &mut self,
        migrations: &[CompletedPathMigration],
    ) -> TabMigrationEffect {
        for entry in self
            .back_stack
            .iter_mut()
            .chain(self.forward_stack.iter_mut())
        {
            entry.migrate(migrations);
        }
        if self.location.search().is_some() {
            self.migrate_search_results(migrations);
            return TabMigrationEffect::default();
        }
        let Some(original_directory) = self.location.directory().map(Path::to_path_buf) else {
            return TabMigrationEffect::default();
        };
        let migrated_directory = path_after_completed_migrations(&original_directory, migrations);
        let directory_was_migrated = migrated_directory != original_directory;
        let directory_tree_was_touched =
            completed_migrations_touch_directory_tree(&original_directory, migrations);
        // 移出这棵树的条目在这里和被删掉一样，只丢它们自己的子树。整棵树作废会让剩下的
        // 条目也空着等重扫，列表先闪一下「没有项目」。树本身被搬走时路径整体跟着改，不算移出。
        let departed = if directory_was_migrated {
            Vec::new()
        } else {
            completed_migrations_leaving_directory_tree(&original_directory, migrations)
                .map(Path::to_path_buf)
                .collect::<Vec<_>>()
        };
        for path in &departed {
            self.discard_unavailable_directory_subtree(path);
        }
        let paths_moved_with_tree = directory_was_migrated
            || completed_migrations_move_within_directory_tree(&original_directory, migrations);

        self.location = BrowserLocation::Directory(migrated_directory);
        let cached_tree = if paths_moved_with_tree {
            self.migrate_cached_directory_tree_paths(migrations);
            CachedTreeEffect::PathsMigrated
        } else {
            CachedTreeEffect::Kept
        };
        TabMigrationEffect {
            // 列表已经读完时没有扫描可打断；它的扫描记录和令牌还管着增量与补文件信息。
            load_interrupted: directory_was_migrated
                || (directory_tree_was_touched && self.directory_collection_phase.scan_in_flight()),
            cached_tree,
            departed,
        }
    }

    fn migrate_cached_directory_tree_paths(&mut self, migrations: &[CompletedPathMigration]) {
        // 增量已经把改名、移走写进扫描记录时这里没有路径要改，记录要留着：丢了它，
        // 这个目录下一次变化就只能整个重扫。
        if self
            .entries
            .iter()
            .any(|entry| completed_migrations_change_path(entry.path(), migrations))
        {
            detach_directory_discovery(
                self.entries.make_mut().as_mut_slice(),
                &mut self.directory_discovery,
                &mut self.directory_order_phase,
            );
            migrate_directory_entries(self.entries.make_mut().as_mut_slice(), migrations);
        }
        migrate_optional_path(&mut self.selected, migrations);
        let migrated_selection = self
            .selected_paths
            .iter()
            .map(|path| path_after_completed_migrations(path, migrations))
            .collect();
        self.selected_paths.replace(migrated_selection);
        migrate_optional_path(&mut self.selection_anchor, migrations);
        migrate_optional_path(&mut self.deepest_open_column_directory, migrations);
        migrate_optional_path(&mut self.revealed_path, migrations);
        migrate_expanded_directories(&mut self.expanded_directories, migrations);
    }

    fn invalidate_cached_directory_tree(&mut self) {
        self.entries = empty_directory_entry_snapshot();
        self.directory_discovery = None;
        self.selected = None;
        self.selected_paths.clear();
        self.selection_anchor = None;
        self.deepest_open_column_directory = None;
        self.revealed_path = None;
        cancel_and_clear_expanded_directories(&mut self.expanded_directories);
    }

    /// `unavailable_directory` 也可以是文件：没了的路径（删掉、移走、改名前的旧名）都从这里收拾。
    pub(crate) fn discard_unavailable_directory_subtree(&mut self, unavailable_directory: &Path) {
        if self
            .entries
            .iter()
            .any(|entry| entry.path().starts_with(unavailable_directory))
        {
            detach_directory_discovery(
                self.entries.make_mut().as_mut_slice(),
                &mut self.directory_discovery,
                &mut self.directory_order_phase,
            );
            self.entries
                .make_mut()
                .retain(|entry| !entry.path().starts_with(unavailable_directory));
        }
        retain_optional_path_outside_subtree(&mut self.selected, unavailable_directory);
        self.selected_paths
            .retain(|path| !path.starts_with(unavailable_directory));
        retain_optional_path_outside_subtree(&mut self.selection_anchor, unavailable_directory);
        if self
            .deepest_open_column_directory
            .as_ref()
            .is_some_and(|directory| directory.starts_with(unavailable_directory))
        {
            let current_directory = self.location.directory();
            self.deepest_open_column_directory =
                unavailable_directory.parent().and_then(|parent| {
                    let outside_column_chain = current_directory
                        .is_none_or(|current| parent == current || !parent.starts_with(current));
                    (!outside_column_chain).then(|| parent.to_path_buf())
                });
        }
        for expanded_directory in self.expanded_directories.values_mut() {
            if expanded_directory
                .entries
                .iter()
                .any(|entry| entry.path().starts_with(unavailable_directory))
            {
                detach_directory_discovery(
                    expanded_directory.entries.make_mut(),
                    &mut expanded_directory.directory_discovery,
                    &mut expanded_directory.directory_order_phase,
                );
                expanded_directory
                    .entries
                    .make_mut()
                    .retain(|entry| !entry.path().starts_with(unavailable_directory));
            }
        }
        self.expanded_directories
            .retain(|path, expanded_directory| {
                let directory_remains_available = !path.starts_with(unavailable_directory);
                if !directory_remains_available {
                    if let Some(cancellation) = expanded_directory.load_cancel.take() {
                        cancellation.cancel();
                    }
                }
                directory_remains_available
            });
    }
}

/// 窗格里路径对应的条目：先找直接条目；不在其中时找它父目录展开的那一份——列表、多栏是
/// `expanded_directories`，图标视图是交互展开的目录。都按路径直接找，与条目总数无关。
pub(crate) fn pane_entry<'a>(
    entries: &'a DirectoryEntrySnapshot,
    view_mode: BrowserViewMode,
    expanded_directories: &'a HashMap<PathBuf, ExpandedDirectory>,
    icon_expansion: Option<&'a IconGridExpansionState>,
    path: &Path,
) -> Option<&'a DirectoryEntry> {
    entries.find(path).or_else(|| match view_mode {
        BrowserViewMode::Icons => icon_expansion?.entry(path),
        BrowserViewMode::List | BrowserViewMode::Columns => {
            expanded_directories.get(path.parent()?)?.entries.find(path)
        }
    })
}

#[derive(Debug, Clone)]
pub(crate) struct ExpandedDirectory {
    pub(crate) entries: DirectoryEntrySnapshot,
    pub(crate) directory_discovery: Option<DirectoryDiscovery>,
    pub(crate) status: ExpandedDirectoryStatus,
    pub(crate) is_expanded: bool,
    pub(crate) is_collapsing: bool,
    pub(crate) animation_progress: f32,
    pub(crate) load_generation: u64,
    pub(crate) load_context: Option<DirectoryExpansionLoadContext>,
    pub(crate) load_cancel: Option<CancellationToken>,
    pub(crate) directory_order_phase: DirectoryOrderPhase,
}

#[derive(Debug, Clone)]
pub(crate) enum ExpandedDirectoryStatus {
    /// 还没有条目，第一次加载在跑。
    Loading,
    Loaded,
    /// 条目是完整的，一次替换它们的扫描在跑：照常显示旧条目，结果落地整体替换。
    Refreshing,
    Error,
    /// 当前用户没有权限读它。
    AccessDenied,
}

impl ExpandedDirectoryStatus {
    /// 有一份完整的条目可以显示（已加载，或刷新中的旧条目）。
    pub(crate) fn has_listing(&self) -> bool {
        matches!(self, Self::Loaded | Self::Refreshing)
    }

    /// 有扫描在跑：期间到达的变化要排队，落地后重放。
    pub(crate) fn scan_in_flight(&self) -> bool {
        matches!(self, Self::Loading | Self::Refreshing)
    }

    /// 要重新扫描时的状态：已有完整条目就是刷新，否则是首次加载。
    pub(crate) fn reloading(&self) -> Self {
        if self.has_listing() {
            Self::Refreshing
        } else {
            Self::Loading
        }
    }

    /// 扫描被取消、又没有新的接上：刷新退回已加载，旧条目仍然完整。
    pub(crate) fn scan_abandoned(&self) -> Self {
        match self {
            Self::Refreshing => Self::Loaded,
            other => other.clone(),
        }
    }
}

pub(crate) fn retain_direct_entry_selection(
    entries: &DirectoryEntrySnapshot,
    selected: &mut Option<PathBuf>,
    selected_paths: &mut SelectedPaths,
    selection_anchor: &mut Option<PathBuf>,
) {
    if selected.is_none() && selected_paths.is_empty() && selection_anchor.is_none() {
        return;
    }

    let is_direct = |path: &Path| entries.position(path).is_some();
    selected_paths.retain(|path| is_direct(path));
    if !selected.as_deref().is_some_and(is_direct) {
        *selected = entries
            .iter()
            .rev()
            .find(|entry| selected_paths.contains(entry.path()))
            .map(|entry| entry.path().to_path_buf());
    }
    if selection_anchor
        .as_deref()
        .is_some_and(|path| !is_direct(path))
    {
        *selection_anchor = None;
    }
}
