use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use file_core::{
    DirectoryEntry, ResolvedEntryChange, ScanOptions, SortDirection, SortField, TrashEntry,
};
use tokio_util::sync::CancellationToken;

use crate::thumbnail_cache::ColumnViewport;
use file_operations::{
    completed_migrations_leaving_directory_tree, completed_migrations_move_within_directory_tree,
    completed_migrations_touch_directory_tree, path_after_completed_migrations,
    CompletedPathMigrations,
};

use super::path_migration::{
    cancel_and_clear_expanded_directories, migrate_directory_entry, migrate_expanded_directories,
    migrate_optional_path, migrate_path_map_keys, retain_optional_path_outside_subtree,
};
use super::{
    displayed_address_directory, BrowserLocation, FolderSorts, HistoryEntry, ListSortPreference,
    LocationReadFailure, ReadFailureReason, SearchWorkspaceState, SortedPlace, TabDropDestination,
};

mod load_requests;
pub(crate) use load_requests::{
    DirectoryLoadFailure, DirectoryLoadRequest, DirectoryMetadataLoadContext,
    DirectoryMetadataLoadFailure, DirectoryMetadataLoadRequest, ExpandedDirectoryLoadRequest,
};

mod entry_snapshot;
pub(crate) use entry_snapshot::{
    index_by_path, next_content_revision, path_hash, run_end, DirectoryEntrySnapshot, EditRuns,
    EntryEdit,
};
mod operation_targets;
pub(crate) use operation_targets::{outermost_paths, OperationTargets};

mod selected_paths;
pub(crate) use selected_paths::{
    SelectedItem, SelectedPaths, SelectionChange, SelectionEditEffect, SelectionMark,
};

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

    pub(crate) fn sort(self) -> ListSortPreference {
        match self {
            Self::Ready { field, direction }
            | Self::WaitingForMetadata {
                field, direction, ..
            } => ListSortPreference { field, direction },
        }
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

#[derive(Debug, Clone)]
pub(crate) struct DirectoryLoadingPlaceholder {
    pub(crate) entries: Vec<DirectoryLoadingPlaceholderEntry>,
}

#[derive(Debug, Clone)]
pub(crate) struct DirectoryLoadingPlaceholderEntry {
    pub(crate) entry: DirectoryEntry,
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
    /// 状态栏上次算的当前目录统计（同上，见 `directory_file_totals`）。
    pub(crate) directory_totals: crate::directory_totals::DirectoryTotalsCache,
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
            directory_totals: Default::default(),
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
        self.tab_mut().listing_source = None;
    }

    /// 窗格不再要任何回信了（收掉、退出程序）：它和它各标签在途的读取都取消。
    pub(crate) fn stop_reading(&mut self) {
        let root = self.directory_load_cancel.take();
        let expanded = self
            .tabs
            .iter_mut()
            .flat_map(|tab| tab.expanded_directories.values_mut())
            .filter_map(|expanded| expanded.load_cancel.take());
        for cancellation in root.into_iter().chain(expanded) {
            cancellation.cancel();
        }
    }

    pub(crate) fn migrate_completed_paths(&mut self, migrations: &CompletedPathMigrations) {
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
        tab.listing_source = None;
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
        self.tab_mut().directory_collection_phase = DirectoryCollectionPhase::Ready;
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
    /// 筛选条开着、还没有东西可搜的那次搜索：先选着条件，看着的还是 `location` 里的文件；打了字、选了筛选就成了
    /// `location`。去了别处就没了。
    pub(crate) prepared_search: Option<Box<SearchWorkspaceState>>,
    pub(crate) entries: DirectoryEntrySnapshot,
    pub(crate) listing_source: Option<crate::model::ListingSource>,
    pub(crate) trash_entries: Vec<TrashEntry>,
    pub(crate) read_failure: Option<LocationReadFailure>,
    pub(crate) selected: Option<PathBuf>,
    pub(crate) selected_paths: SelectedPaths,
    pub(crate) selection_anchor: Option<PathBuf>,
    /// 等的时候用户自己选了别的就不等了（见 `focus_on`）：抢过来的话，接着按删除键删的是它们。
    pub(crate) awaited: Option<AwaitedEntries>,
    pub(crate) deepest_open_column_directory: Option<PathBuf>,
    /// 用户点名要去的路径（地址栏、定位找到的文件），见 `ScanOptions::revealed_path`。
    /// 一直留到离开这棵目录树：在栏里点到别处时，上一级栏里那个隐藏条目还在，点得回去。
    pub(crate) revealed_path: Option<PathBuf>,
    /// 就地展开着的文件夹、多栏开着的栏：在里面就是展开着，收起就拿掉。
    pub(crate) expanded_directories: HashMap<PathBuf, ExpandedDirectory>,
    /// 用户给这个标签选的视图，会话保存的也是它；实际显示方式见 `view_mode()`。
    chosen_view_mode: BrowserViewMode,
    pub(crate) back_stack: Vec<HistoryEntry>,
    pub(crate) forward_stack: Vec<HistoryEntry>,
    pub(crate) directory_collection_phase: DirectoryCollectionPhase,
    pub(crate) directory_order_phase: DirectoryOrderPhase,
    /// 目录 → 它正在被扫描时到达、还没落到列表上的变化。
    pub(crate) pending_changes: HashMap<PathBuf, PendingDirectoryChanges>,
    /// 根层条目的分组键（分组显示时用；跟着列表编辑走）。
    pub(crate) root_groups: crate::root_groups::RootGroupsCache,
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

/// 刚做出来的，等列表列出来了要拿它们怎么办。
#[derive(Debug, Clone)]
pub(crate) enum AwaitedEntries {
    Select(Arc<[PathBuf]>),
    Rename(PathBuf),
}

impl BrowserTab {
    /// 筛选条说的那次搜索：正在搜的，或者还没搜、先选着条件的。
    pub(crate) fn open_search(&self) -> Option<&SearchWorkspaceState> {
        self.location.search().or(self.prepared_search.as_deref())
    }

    /// 正在看的真实目录；回收站没有。
    pub(crate) fn current_directory(&self) -> Option<&Path> {
        self.location.directory()
    }

    /// 从 `directory` 看进去，地址栏写着的那个文件夹：分栏里是最深开着的那一栏，别的看法就是它自己。
    pub(crate) fn shown_directory_from<'a>(&'a self, directory: &'a Path) -> &'a Path {
        displayed_address_directory(
            directory,
            self.view_mode(),
            self.deepest_open_column_directory.as_ref(),
        )
    }

    /// 列出来的就是这里全部的东西：读完了，刷新着的也算（照旧显示原来完整的那一份）。搜索结果边找边添、滚到哪读到哪，
    /// 不算。
    pub(crate) fn lists_everything(&self) -> bool {
        self.location.search().is_none() && !self.directory_collection_phase.is_discovering()
    }

    /// 分栏里 `directory` 那一栏列全了没有。
    pub(crate) fn lists_everything_in(&self, directory: &Path) -> bool {
        match self.current_directory() == Some(directory) {
            true => self.lists_everything(),
            false => {
                let opened = self.expanded_directories.get(directory);
                opened.is_some_and(|opened| opened.status.has_listing())
            }
        }
    }

    pub(crate) fn fail_to_read_here(&mut self, reason: ReadFailureReason) {
        self.read_failure = Some(LocationReadFailure {
            location: self.location.key(),
            reason,
        });
    }

    /// `directory` 那份列表跟着哪个位置的排序。分栏里每一栏是一个文件夹，各用自己的；列表、图标里
    /// 展开的子文件夹跟着根层：表头只有一个箭头，说的是整张列表。
    pub(crate) fn sorted_place(&self, directory: &Path) -> Option<SortedPlace> {
        match self.view_mode() {
            BrowserViewMode::Columns => Some(SortedPlace::Folder(directory.to_path_buf())),
            BrowserViewMode::List | BrowserViewMode::Icons => {
                SortedPlace::of_location(&self.location)
            }
        }
    }

    /// 这个标签列 `directory` 的规则：全局的显示选项、它跟着的排序，加上本标签的点名路径。
    pub(crate) fn listing_options(
        &self,
        base: &ScanOptions,
        sorts: &FolderSorts,
        directory: &Path,
    ) -> ScanOptions {
        ScanOptions {
            revealed_path: self.revealed_path.clone(),
            ..sorts.scan_options(self.sorted_place(directory).as_ref(), base)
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
                self.shown_directory_from(directory).to_path_buf(),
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
            prepared_search: None,
            entries: empty_directory_entry_snapshot(),
            listing_source: None,
            trash_entries: Vec::new(),
            read_failure: None,
            selected: None,
            selected_paths: SelectedPaths::default(),
            selection_anchor: None,
            awaited: None,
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
            root_groups: Default::default(),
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

    /// 收起一个就地展开的文件夹：它的条目不留着，再展开重读。里面选中的不再选着，看不见的不能还被删掉、复制走。
    /// 它下面展开着的那几层照旧，再展开时还是原样。
    pub(crate) fn close_expanded_directory(&mut self, directory: &Path) {
        if let Some(cancellation) = self
            .expanded_directories
            .remove(directory)
            .and_then(|closed| closed.load_cancel)
        {
            cancellation.cancel();
        }
        self.selected_paths.forget_inside(directory);
        for focused in [&mut self.selected, &mut self.selection_anchor] {
            if focused.as_deref() != Some(directory) {
                retain_optional_path_outside_subtree(focused, directory);
            }
        }
    }

    /// 用户把焦点放到 `focus` 上（没有就是哪个都不在）。
    pub(crate) fn focus_on(&mut self, focus: Option<PathBuf>) {
        self.selected = focus;
        self.awaited = None;
    }

    pub(crate) fn clear_selection(&mut self) {
        self.focus_on(None);
        self.selected_paths.clear();
        self.selection_anchor = None;
    }

    /// `directory` 的列表整个换成新读到的之后：在这个目录里选中、新列表里却没有的（读之前就
    /// 没了）不再选着，和增量变化删掉条目时一样；子文件夹里的选择不归这次列表管。
    /// 当前目录整个重读成了 `self.entries`：选中、锚点跟到新列表，没了的去掉（见
    /// `SelectedPaths::follow_replacement`）。
    pub(crate) fn follow_listing_replacement(
        &mut self,
        directory: &Path,
        replacement: Option<&EntryEdit>,
    ) {
        self.selected_paths
            .follow_replacement(directory, &self.entries, replacement);
        let entries = &self.entries;
        let missing =
            |path: &Path| path.parent() == Some(directory) && entries.position(path).is_none();
        if self.selected.as_deref().is_some_and(missing) {
            self.selected = None;
        }
        if self.selection_anchor.as_deref().is_some_and(missing) {
            self.selection_anchor = None;
        }
    }

    /// 只保留仍是主列表直接条目的选择。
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
        migrations: &CompletedPathMigrations,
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
            self.migrate_cached_directory_tree_paths(&original_directory, migrations);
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

    /// 树里的路径跟着改名、移动走。列表里被搬走的条目原地换路径，扫描记录照留：下一次变化还能增量。
    /// 增量已经把改名、移走合进列表时这里没有条目要换。只碰被搬走的那些，和列表、选中多大无关。
    fn migrate_cached_directory_tree_paths(
        &mut self,
        original_directory: &Path,
        migrations: &CompletedPathMigrations,
    ) {
        let listed_directory = self
            .entries
            .directory()
            .map_or_else(|| original_directory.to_path_buf(), Path::to_path_buf);
        if let Some(edit) = self.entries.relocate(&listed_directory, migrations) {
            self.root_groups.follow_edit(&self.entries, &edit);
            self.selected_paths.follow_edit(&self.entries, &edit);
        }
        for edit in migrate_expanded_directories(&mut self.expanded_directories, migrations) {
            if let Some(expanded) = self
                .expanded_directories
                .values()
                .find(|expanded| expanded.entries.revision() == edit.new_revision)
            {
                self.selected_paths.follow_edit(&expanded.entries, &edit);
            }
        }
        migrate_optional_path(&mut self.selected, migrations);
        self.selected_paths.migrate(migrations);
        migrate_optional_path(&mut self.selection_anchor, migrations);
        migrate_optional_path(&mut self.deepest_open_column_directory, migrations);
        migrate_optional_path(&mut self.revealed_path, migrations);
    }

    fn invalidate_cached_directory_tree(&mut self) {
        self.entries = empty_directory_entry_snapshot();
        self.listing_source = None;
        self.selected = None;
        self.selected_paths.clear();
        self.selection_anchor = None;
        self.deepest_open_column_directory = None;
        self.revealed_path = None;
        cancel_and_clear_expanded_directories(&mut self.expanded_directories);
    }

    /// `unavailable_directory` 也可以是文件：没了的路径（删掉、移走、改名前的旧名）都从这里收拾。
    /// 只碰它自己和它下面的东西：列表里按目录判断、按索引拿掉，选中只看那一段（见 `forget_subtree`）。
    pub(crate) fn discard_unavailable_directory_subtree(&mut self, unavailable_directory: &Path) {
        if let Some(edit) = drop_subtree_from(&mut self.entries, unavailable_directory) {
            self.root_groups.follow_edit(&self.entries, &edit);
            self.selected_paths.follow_edit(&self.entries, &edit);
        }
        retain_optional_path_outside_subtree(&mut self.selected, unavailable_directory);
        self.selected_paths.forget_subtree(unavailable_directory);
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
        for expanded_directory in self.expanded_directories.values_mut() {
            if let Some(edit) =
                drop_subtree_from(&mut expanded_directory.entries, unavailable_directory)
            {
                self.selected_paths
                    .follow_edit(&expanded_directory.entries, &edit);
            }
        }
    }
}

/// 从一份列表里拿掉 `root` 和它下面的条目。知道列表是哪个目录的：目录在 `root` 下面就全拿掉，`root`
/// 是它的直接子项就按索引拿掉这一项，否则不碰。不知道目录的（搜索结果）才逐项看。
fn drop_subtree_from(entries: &mut DirectoryEntrySnapshot, root: &Path) -> Option<EntryEdit> {
    match entries.directory() {
        Some(directory) if directory.starts_with(root) => {
            let directory = directory.to_path_buf();
            (!entries.is_empty()).then(|| {
                *entries = empty_directory_entry_snapshot().in_directory(&directory);
            });
            None
        }
        Some(directory) if root.parent() == Some(directory) => entries.remove_path(root),
        Some(_) => None,
        None => {
            if entries.iter().any(|entry| entry.path().starts_with(root)) {
                entries
                    .make_mut()
                    .retain(|entry| !entry.path().starts_with(root));
            }
            None
        }
    }
}

/// 窗格里路径对应的条目：先找直接条目，不在其中时找它父目录展开的那一份。都按路径直接找，与条目总数无关。
pub(crate) fn pane_entry<'a>(
    entries: &'a DirectoryEntrySnapshot,
    expanded_directories: &'a HashMap<PathBuf, ExpandedDirectory>,
    path: &Path,
) -> Option<&'a DirectoryEntry> {
    entries
        .find(path)
        .or_else(|| expanded_directories.get(path.parent()?)?.entries.find(path))
}

#[derive(Debug, Clone)]
pub(crate) struct ExpandedDirectory {
    pub(crate) entries: DirectoryEntrySnapshot,
    pub(crate) listing_source: Option<crate::model::ListingSource>,
    pub(crate) status: ExpandedDirectoryStatus,
    pub(crate) load_generation: u64,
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
    selected_paths.retain_outside(entries, is_direct);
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
