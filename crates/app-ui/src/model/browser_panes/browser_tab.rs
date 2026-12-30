//! 一个标签：在哪、怎么看、列表、展开的文件夹、历史。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use file_core::{ResolvedEntryChange, ScanOptions, SortDirection, SortField};
use file_operations::{
    completed_migrations_leaving_directory_tree, completed_migrations_move_within_directory_tree,
    completed_migrations_touch_directory_tree, path_after_completed_migrations,
    CompletedPathMigrations,
};

use crate::model::path_migration::{
    cancel_and_clear_expanded_directories, migrate_expanded_directories, migrate_optional_path,
    retain_optional_path_outside_subtree,
};
use crate::model::{
    displayed_address_directory, BrowserLocation, FolderDisplays, HistoryEntry, ListSortPreference,
    LocationReadFailure, ReadFailureReason, RememberedPlace, SearchWorkspaceState,
    TabDropDestination,
};

use super::entry_snapshot::{DirectoryEntrySnapshot, EntryEdit};
use super::seen_places::LeftSelection;
use super::selected_paths::SelectedPaths;
use super::{
    empty_directory_entry_snapshot, retain_direct_entry_selection, BrowserViewMode,
    CachedTreeEffect, DirectoryCollectionPhase, DirectoryOrderPhase, ExpandedDirectory, SeenPlaces,
    TabMigrationEffect,
};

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
    pub(crate) seen_places: SeenPlaces,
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
    pub(super) changes: Vec<ResolvedEntryChange>,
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

    /// 地址栏写着的那个文件夹里列着的；还没读完、没读成的没有。
    pub(crate) fn whole_shown_listing(&self) -> Option<&DirectoryEntrySnapshot> {
        let directory = self.shown_directory_from(self.current_directory()?);
        let listing = match self.current_directory() == Some(directory) {
            true => &self.entries,
            false => &self.expanded_directories.get(directory)?.entries,
        };
        // 一批批填着的、没读成的不带目录。
        (listing.directory() == Some(directory)).then_some(listing)
    }

    /// 读 `directory` 时拿哪份旧列表和新的对照，选中的好跟过去：选中的指着的那份（回到看过的文件夹时，它不是显示着的），
    /// 没有就是显示着的。
    pub(crate) fn listing_to_follow(&self, directory: &Path) -> Option<DirectoryEntrySnapshot> {
        let shown = match self.current_directory() == Some(directory) {
            true => &self.entries,
            false => &self.expanded_directories.get(directory)?.entries,
        };
        let chosen_in = self.selected_paths.listing_of(directory);
        let followed = chosen_in.unwrap_or(shown);
        (!followed.is_empty()).then(|| followed.clone())
    }

    pub(crate) fn fail_to_read_here(&mut self, reason: ReadFailureReason) {
        self.read_failure = Some(LocationReadFailure {
            location: self.location.key(),
            reason,
        });
    }

    /// `directory` 那份列表跟着哪个位置的显示方式。分栏里每一栏是一个文件夹，各用自己的；列表、图标里
    /// 展开的子文件夹跟着根层：表头只有一个箭头，说的是整张列表。
    pub(crate) fn display_place(&self, directory: &Path) -> Option<RememberedPlace> {
        match self.view_mode() {
            BrowserViewMode::Columns => Some(RememberedPlace::Folder(directory.to_path_buf())),
            BrowserViewMode::List | BrowserViewMode::Icons | BrowserViewMode::Gallery => {
                RememberedPlace::of_location(&self.location)
            }
        }
    }

    /// 这个标签列 `directory` 的规则：全局的显示选项、它跟着的排序，加上本标签的点名路径。
    pub(crate) fn listing_options(
        &self,
        base: &ScanOptions,
        displays: &FolderDisplays,
        directory: &Path,
    ) -> ScanOptions {
        let default = ListSortPreference::of(base);
        let sort = self.display_place(directory);
        let sort = sort.map_or(default, |place| displays.sort_of(&place, default));
        ScanOptions {
            revealed_path: self.revealed_path.clone(),
            sort_field: sort.field,
            sort_direction: sort.direction,
            ..base.clone()
        }
    }

    /// 这个位置实际的显示方式。分栏要沿一串目录展开，回收站、搜索结果和局域网不是目录，选了
    /// 分栏也按列表显示；局域网里只有主机，没有可以放大看的，选了画廊也是。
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
            )
            | (BrowserLocation::Network(_), BrowserViewMode::Gallery) => BrowserViewMode::List,
            (_, chosen) => chosen,
        }
    }

    pub(crate) fn chosen_view_mode(&self) -> BrowserViewMode {
        self.chosen_view_mode
    }

    pub(crate) fn choose_view_mode(&mut self, view_mode: BrowserViewMode) {
        self.chosen_view_mode = view_mode;
    }

    /// 原地换一种视图。几种视图用同一份展开着的文件夹：列表、图标、画廊之间换不动它；离开分栏只留开着的那串栏，
    /// 进分栏照选中的接成一串。回收站里在列表和分栏之间换，显示不变，只记下选择。
    pub(crate) fn turn_to_view_mode(&mut self, view_mode: BrowserViewMode) {
        let was_columns = self.view_mode() == BrowserViewMode::Columns;
        self.choose_view_mode(view_mode);
        let is_columns = self.view_mode() == BrowserViewMode::Columns;
        if was_columns == is_columns {
            return;
        }
        // 上次用这种视图时滚到的地方早不作数了：照旧从头看，露出选中的。
        self.seen_places.forget(&self.location.key());
        if is_columns {
            let open = self.selected.as_deref().and_then(|selected| {
                match self.expanded_directories.contains_key(selected) {
                    true => Some(selected),
                    false => selected.parent(),
                }
            });
            self.open_columns_to(open.map(Path::to_path_buf));
        }
        let deepest = self.deepest_open_column_directory.as_deref();
        self.expanded_directories.retain(|path, expanded| {
            let open = deepest.is_some_and(|deepest| deepest.starts_with(path));
            if let (false, Some(cancellation)) = (open, &expanded.load_cancel) {
                cancellation.cancel();
            }
            open
        });
    }

    /// 分栏一直开到 `directory`；第一栏自己、不在它下面的不算。
    pub(crate) fn open_columns_to(&mut self, directory: Option<PathBuf>) {
        let first_column = self.location.directory();
        self.deepest_open_column_directory = directory.filter(|directory| {
            first_column.is_some_and(|first| directory != first && directory.starts_with(first))
        });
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

    pub(crate) fn at(id: usize, location: BrowserLocation) -> Self {
        Self {
            id,
            location,
            prepared_search: None,
            entries: empty_directory_entry_snapshot(),
            listing_source: None,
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
            seen_places: SeenPlaces::default(),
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

    /// `scan_generation` 这次扫描期间排了几个变化。
    pub(crate) fn queued_during_scan(&self, directory: &Path, scan_generation: u64) -> usize {
        let pending = self.pending_changes.get(directory);
        pending
            .filter(|pending| pending.scan_generation == scan_generation)
            .map_or(0, |pending| pending.changes.len())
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

    /// 看着的文件夹没了，改看 `landing`；它的条目等着读。
    pub(crate) fn leave_unavailable_directory(
        &mut self,
        unavailable_directory: &Path,
        landing: PathBuf,
        view_mode: BrowserViewMode,
    ) {
        self.forget_history_into(unavailable_directory, &landing);
        self.location = BrowserLocation::Directory(landing);
        self.choose_view_mode(view_mode);
        self.invalidate_cached_directory_tree();
        self.directory_collection_phase = DirectoryCollectionPhase::Discovering;
    }

    /// 看着的是 `directory` 或者它里面的文件夹。
    pub(crate) fn lies_in(&self, directory: &Path) -> bool {
        self.current_directory()
            .is_some_and(|current| current.starts_with(directory))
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

    /// 离开现在的位置：展开着的收起来，选中的清掉。是文件夹的话记下选中着什么，回来时接着选（[`Self::choose_as_before`]）。
    pub(crate) fn leave(&mut self) {
        let folder = match &self.location {
            BrowserLocation::Directory(folder) | BrowserLocation::Administrator(folder) => folder,
            // 不能后退回去的，和回去要重新搜、重新列的。
            BrowserLocation::Trash | BrowserLocation::Search(_) | BrowserLocation::Network(_) => {
                self.close_expanded_directories();
                return self.clear_selection();
            }
        };
        let in_columns = self.view_mode() == BrowserViewMode::Columns;
        let focused_column = self.selected.as_deref().and_then(Path::parent);
        let chosen_in = match focused_column.filter(|_| in_columns) {
            Some(column) => column,
            None => folder,
        };
        let directly_there = |path: &PathBuf| path.parent() == Some(chosen_in);
        let left = LeftSelection {
            focus: self.selected.clone().filter(directly_there),
            paths: self.selected_paths.put_away(chosen_in),
            anchor: self.selection_anchor.clone().filter(directly_there),
            revealed: self.revealed_path.clone(),
            open_column: self.deepest_open_column_directory.clone(),
        };
        self.seen_places.leave(self.location.key(), left);
        self.close_expanded_directories();
        self.clear_selection();
    }

    /// 回到了看过的文件夹：离开时选中的接着选着。返回分栏里那时开到哪一栏。没来过的、新去的什么都不选。
    pub(crate) fn choose_as_before(&mut self) -> Option<PathBuf> {
        let left = self.seen_places.take_selection(&self.location.key())?;
        let in_columns = self.view_mode() == BrowserViewMode::Columns;
        // 那时开着几栏，现在不用分栏看了：选中的在没展开的文件夹里，看不见的不选。
        if left.open_column.is_some() && !in_columns {
            return None;
        }
        self.selected = left.focus;
        self.selected_paths = left.paths;
        self.selection_anchor = left.anchor;
        self.revealed_path = left.revealed;
        left.open_column
    }

    /// `directory` 整个重读成了 `entries`：在它里面选中的、锚点跟到新列表，没了的（读之前就没了）去掉，和增量变化删掉
    /// 条目时一样（见 `SelectedPaths::follow_replacement`）；别的文件夹里的选择不归这次列表管。
    pub(crate) fn follow_listing_replacement(
        &mut self,
        directory: &Path,
        entries: &DirectoryEntrySnapshot,
        replacement: Option<&EntryEdit>,
    ) {
        self.selected_paths
            .follow_replacement(directory, entries, replacement);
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

    pub(super) fn migrate_completed_paths(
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

    pub(super) fn invalidate_cached_directory_tree(&mut self) {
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
