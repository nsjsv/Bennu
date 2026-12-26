use std::collections::HashMap;
use std::path::{Path, PathBuf};

use file_core::{DirectoryEntry, SortDirection, SortField};
use tokio_util::sync::CancellationToken;

use crate::thumbnail_cache::ColumnViewport;
use file_operations::CompletedPathMigrations;

use super::path_migration::{migrate_directory_entry, migrate_path_map_keys};
use super::{BrowserLocation, ListSortPreference};

mod browser_tab;
pub(crate) use browser_tab::{AwaitedEntries, BrowserTab};
mod pane_layout;
pub(crate) use pane_layout::{BrowserPaneLayout, SplitAxis, SplitRegion};
mod load_requests;
pub(crate) use load_requests::{
    DirectoryLoadFailure, DirectoryLoadRequest, DirectoryMetadataLoadContext,
    DirectoryMetadataLoadFailure, DirectoryMetadataLoadRequest, ExpandedDirectoryLoadRequest,
};

mod entry_snapshot;
pub(crate) use entry_snapshot::{
    index_by_path, next_content_revision, path_hash, release_in_background, run_end,
    DirectoryEntrySnapshot, EditRuns, EntryEdit,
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
pub(crate) enum BrowserViewMode {
    Columns,
    List,
    Icons,
    Gallery,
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
