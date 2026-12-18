use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use file_core::{DiscoveredDirectoryEntry, ResolvedEntryChange};
use crate::task::Task;

use super::listing_order::ListingOrder;
use super::FileBrowser;
use crate::model::{
    BrowserPane, BrowserPaneId, BrowserTab, ContextMenuState, DirectoryEntrySnapshot, EntryEdit,
    ExpandedDirectoryStatus, ListingSource, Message, SelectionEditEffect,
};

/// 目录条目增量应用唯一入口：watcher 事件与文件操作事件都汇入这里。
///
/// 增量的作用域是「所有窗格的所有标签里显示该目录的位置」：标签的当前
/// 目录与它已加载的展开目录各自独立，凡命中的都应用一次——同一目录被
/// 多个窗格显示时每份都要修正，后台标签也一样，切回时才不会看到陈旧列表。
/// 应用只把变了的条目合进显示快照（见 `DirectoryEntrySnapshot::apply_edit`），不进入 Discovering 占位、
/// 不重置未变化条目。目标正在被扫描时变化不碰旧列表，排进该标签的
/// `pending_changes`，扫描落地后按到达顺序重放（见 `replay_changes_*`）。
///
/// 返回 `None` 表示没有任何位置显示着这个目录（含 RescanRequired、discovery
/// 尚未加载），调用方退回全量重扫兜底；个别位置失败不阻塞其它位置。显示着
/// 但变化看不见（被隐藏规则滤掉、删的本来就不在列表里）是 `Unchanged`，
/// 不能当成「没法应用」去重扫——那会让一个一直被写的隐藏文件不停地整目录重扫。
impl FileBrowser {
    pub(super) fn apply_entry_changes(
        &mut self,
        directory: &Path,
        changes: &[ResolvedEntryChange],
    ) -> Option<Task<Message>> {
        if changes.is_empty() {
            return Some(Task::none());
        }
        for path in changes.iter().flat_map(changed_paths) {
            self.thumbnail_cache.forget_source(path);
        }
        if changes
            .iter()
            .any(|change| matches!(change, ResolvedEntryChange::RescanRequired))
        {
            // 一下子变了太多、整目录重读：里面的哪个都可能变了。
            self.info_panel
                .note_changed_on_disk(|shown| shown.parent() == Some(directory));
            return None;
        }
        self.info_panel.note_changed_on_disk(|shown| {
            changes
                .iter()
                .flat_map(changed_paths)
                .any(|changed| changed == shown)
        });

        let removed_paths = removed_paths(changes);
        // 全局选项提前克隆一份：遍历窗格要独占借用 self.panes。
        let base_options = self.options.clone();
        let summaries = &self.list_directory_summary_cache;
        let size_display = self.user_config.list_directory_size_display_mode;
        let mut placed_any = false;
        let mut affected_any = false;
        // summaries 需要的直接子条目数必须来自刚应用成功的位置：显示该目录
        // 但 discovery 尚未加载的标签，其列表是陈旧的，不能作为计数来源。
        let mut applied_child_count = None;
        // 只有窗格的活动标签可见，缩略图只为它们重排。
        let mut thumbnail_pane_ids: Vec<BrowserPaneId> = Vec::new();
        // 由选中派生的统计、大小需求只加减碰到的选中项（窗格只算活动标签）。
        let derivations = self.selection_derivations_before_edit();
        let mut selection_effects: HashMap<BrowserPaneId, Vec<SelectionEditEffect>> =
            HashMap::new();

        for pane in &mut self.panes {
            let active_tab_id = pane.active_tab_id;
            let load_generation = pane.directory_load_generation;
            for tab in &mut pane.tabs {
                // 每个标签按自己的点名路径决定哪些隐藏条目在列表里。
                let sort_options = tab.listing_options(&base_options);
                let order = ListingOrder::for_listing(
                    tab,
                    &sort_options,
                    summaries,
                    size_display,
                    directory,
                );
                // 窗格同一时刻只扫描活动标签；后台标签的 Discovering 只是还没
                // 加载过，切回时会整个重扫，没有扫描可等。
                let scan_generation = (tab.id == active_tab_id
                    && tab.directory_collection_phase.scan_in_flight())
                .then_some(load_generation);
                let placements = [
                    place_in_current_directory(
                        tab,
                        directory,
                        changes,
                        &removed_paths,
                        scan_generation,
                        &order,
                    ),
                    place_in_expanded_directory(tab, directory, changes, &order),
                ];
                for placement in placements.into_iter().flatten() {
                    placed_any = true;
                    if !matches!(placement, Placement::Unchanged) {
                        affected_any = true;
                    }
                    let Placement::Applied {
                        child_count,
                        edit,
                        selection,
                    } = placement
                    else {
                        continue;
                    };
                    applied_child_count.get_or_insert(child_count);
                    // 状态栏合计只加减变了的条目（它记着依据的是哪份列表，不是这份就不动）。
                    pane.directory_totals.follow_edit(&edit);
                    if tab.id == active_tab_id {
                        selection_effects
                            .entry(pane.id)
                            .or_default()
                            .push(selection);
                        if !thumbnail_pane_ids.contains(&pane.id) {
                            thumbnail_pane_ids.push(pane.id);
                        }
                    }
                }
            }
        }

        if !placed_any {
            return None;
        }
        if !affected_any {
            return Some(Task::none());
        }
        self.follow_selection_derivations(derivations, &selection_effects);
        self.release_interactions_targeting(|path| removed_paths.iter().any(|gone| gone == path));
        self.entries_replaced();

        // summaries：递归量失效重算（异步），直接子条目数用精确新值立即回填。
        self.invalidate_list_directory_summary(directory);
        if let Some(count) = applied_child_count {
            self.list_directory_summary_cache
                .remember_direct_child_count(directory.to_path_buf(), count);
        }
        // 增量重建条目会带上 discovery 已落地的元数据，缩略图缓存 key 随之
        // 漂移；重调度每个受影响面板的可见范围，否则这些面板的缩略图要等
        // hover/滚动才出现。
        tracing::debug!(
            target: "app_ui::entry_changes",
            directory = %directory.display(),
            changes = changes.len(),
            panes = thumbnail_pane_ids.len(),
            "entry changes applied; rescheduling visible thumbnails"
        );
        let visible_pane_ids = self.pane_layout.visible_pane_ids();
        let mut tasks = vec![
            self.clamp_pane_viewports(&visible_pane_ids),
            self.schedule_visible_list_directory_summaries(),
        ];
        tasks.extend(
            thumbnail_pane_ids
                .drain(..)
                .map(|pane_id| self.schedule_thumbnail_refresh_for_pane(pane_id)),
        );
        Some(Task::batch(tasks))
    }

    /// 需要监听的目录：窗格里显示着的目录，加上文件夹树展开的目录。扫描期间也监听——变化会排队
    /// 等扫描落地，拆掉订阅只会丢事件。回收站视图不走文件监听。
    pub(super) fn watched_directories(&self) -> HashSet<PathBuf> {
        self.displayed_directories()
            .chain(self.folder_tree_watched_directories())
            .collect()
    }

    /// 窗格里显示着的目录：每个可见窗格活动标签的当前目录与展开目录，加上图标展开的目录。
    pub(super) fn displayed_directories(&self) -> impl Iterator<Item = PathBuf> + '_ {
        let visible_tabs = self
            .pane_layout
            .visible_pane_ids()
            .into_iter()
            .filter_map(|pane_id| self.pane_by_id(pane_id))
            .map(BrowserPane::tab);
        visible_tabs
            .flat_map(|tab| {
                tab.current_directory()
                    .map(Path::to_path_buf)
                    .into_iter()
                    .chain(tab.expanded_directories.keys().cloned())
            })
            .chain(self.icon_grid_expansion_watch_directories())
    }

    /// 操作完成时的对账：对每个可见面板，凡显示某转移父目录的面板都必须
    /// 已反映该转移（源条目消失、目标条目可见）；没有任何面板显示该父
    /// 目录时无从核对，视为通过。任一面板对不上即要求全量兜底。
    pub(super) fn transfers_are_reflected_in_visible_directories(
        &self,
        transfers: &[(PathBuf, PathBuf)],
    ) -> bool {
        transfers.iter().all(|(source, target)| {
            self.path_hidden_in_all_displaying_panes(source)
                && self.path_shown_in_all_displaying_panes(target)
        })
    }

    /// 在任意窗格的任意标签里找路径对应的条目（按路径索引找，不逐个比）：跨面板移动的源条目可能只被
    /// 某个非活动窗格或后台标签显示，查不到会导致整批移动跳过增量、各处一起陈旧。
    pub(super) fn find_discovered_entry(&self, path: &Path) -> Option<DiscoveredDirectoryEntry> {
        self.panes
            .iter()
            .flat_map(|pane| &pane.tabs)
            .find_map(|tab| {
                listed_entry(&tab.entries, tab.listing_source.as_ref(), path).or_else(|| {
                    tab.expanded_directories.values().find_map(|expanded| {
                        listed_entry(&expanded.entries, expanded.listing_source.as_ref(), path)
                    })
                })
            })
    }

    /// 枚举显示 `directory` 的所有可见面板的条目列表（各取活动标签；
    /// 当前目录优先于展开目录，沿用单面板时代的语义）。
    fn displayed_entry_lists_across_panes<'a>(
        &'a self,
        directory: &Path,
    ) -> Vec<&'a DirectoryEntrySnapshot> {
        self.pane_layout
            .visible_pane_ids()
            .into_iter()
            .filter_map(|pane_id| self.pane_by_id(pane_id))
            .filter_map(|pane| {
                let tab = pane.tab();
                if tab.current_directory() == Some(directory) {
                    Some(&tab.entries)
                } else {
                    tab.expanded_directories
                        .get(directory)
                        .filter(|expanded| {
                            matches!(expanded.status, ExpandedDirectoryStatus::Loaded)
                        })
                        .map(|expanded| &expanded.entries)
                }
            })
            .collect()
    }

    /// 「源条目必须消失」逐面板核对；空列表 = 没有任何面板显示该目录，
    /// 无从核对视为通过，避免误判触发全量。
    fn path_hidden_in_all_displaying_panes(&self, path: &Path) -> bool {
        let Some(parent) = path.parent() else {
            return false;
        };
        let lists = self.displayed_entry_lists_across_panes(parent);
        lists.is_empty() || lists.iter().all(|entries| entries.position(path).is_none())
    }

    /// 「目标条目必须可见」逐面板核对；空列表同上视为通过。
    fn path_shown_in_all_displaying_panes(&self, path: &Path) -> bool {
        let Some(parent) = path.parent() else {
            return false;
        };
        let lists = self.displayed_entry_lists_across_panes(parent);
        lists.is_empty() || lists.iter().all(|entries| entries.position(path).is_some())
    }
}

/// 有列表来源（读完了、能补信息）的列表里 `path` 的条目。
fn listed_entry(
    entries: &DirectoryEntrySnapshot,
    source: Option<&ListingSource>,
    path: &Path,
) -> Option<DiscoveredDirectoryEntry> {
    source?;
    entries.find(path).map(DiscoveredDirectoryEntry::from)
}

/// 这条变化之后，这些路径上的文件不再是原来那个了。
fn changed_paths(change: &ResolvedEntryChange) -> Vec<&Path> {
    match change {
        ResolvedEntryChange::Added(entry) | ResolvedEntryChange::ContentChanged(entry) => {
            vec![entry.path()]
        }
        ResolvedEntryChange::Removed { path } => vec![path],
        ResolvedEntryChange::Renamed { from, to } => vec![from, to.path()],
        ResolvedEntryChange::RescanRequired => Vec::new(),
    }
}

fn removed_paths(changes: &[ResolvedEntryChange]) -> Vec<PathBuf> {
    changes
        .iter()
        .filter_map(|change| match change {
            ResolvedEntryChange::Removed { path } => Some(path.clone()),
            ResolvedEntryChange::Renamed { from, .. } => Some(from.clone()),
            _ => None,
        })
        .collect()
}

/// 一份变化在某个标签里的去向。
impl FileBrowser {
    /// 右键菜单、重命名所指的条目没了就收起它们，别的交互不动。磁盘上的变化
    /// 不是用户操作，不能像手动刷新那样把手上的东西全清掉。
    pub(super) fn release_interactions_targeting(&mut self, vanished: impl Fn(&Path) -> bool) {
        if matches!(
            &self.context_menu,
            Some(ContextMenuState::FileArea(menu)) if menu.target.as_deref().is_some_and(&vanished)
        ) {
            self.context_menu = None;
        }
        if self.renaming.as_deref().is_some_and(&vanished) {
            self.renaming = None;
        }
    }

    /// 一次扫描结果整体替换了 `directory` 的列表：右键菜单、重命名所指的条目里，
    /// 位于该目录却不在新列表里的就是没了；其它目录里的目标与这次结果无关。
    pub(super) fn interaction_targets_missing_from(
        &self,
        directory: &Path,
        listed: &DirectoryEntrySnapshot,
    ) -> Vec<PathBuf> {
        let menu_target = match &self.context_menu {
            Some(ContextMenuState::FileArea(menu)) => menu.target.as_deref(),
            _ => None,
        };
        [menu_target, self.renaming.as_deref()]
            .into_iter()
            .flatten()
            .filter(|target| {
                target.parent() == Some(directory) && listed.position(target).is_none()
            })
            .map(Path::to_path_buf)
            .collect()
    }
}

pub(super) enum Placement {
    /// 已落到列表上；`child_count` 是应用后的直接子条目数（供摘要缓存回填），`edit` 是列表怎么变的，
    /// `selection` 是碰到的选中项。
    Applied {
        child_count: usize,
        edit: EntryEdit,
        selection: SelectionEditEffect,
    },
    /// 这里显示着该目录，但这批变化在列表上看不见。
    Unchanged,
    /// 目标正在扫描，已排队，落地后重放。
    Queued,
}

/// `scan_generation` 为 `Some` 表示该标签的当前目录正在被扫描：扫描读到的
/// 是启动那一刻的磁盘状态，此时直接改旧列表会被落地的结果覆盖，所以排队。
/// 回收站视图的列表来自回收站快照而非文件系统 discovery，不走增量。
fn place_in_current_directory(
    tab: &mut BrowserTab,
    directory: &Path,
    changes: &[ResolvedEntryChange],
    removed_paths: &[PathBuf],
    scan_generation: Option<u64>,
    order: &ListingOrder,
) -> Option<Placement> {
    if tab.current_directory() != Some(directory) {
        return None;
    }
    if let Some(scan_generation) = scan_generation {
        tab.queue_changes_during_scan(directory, scan_generation, changes);
        return Some(Placement::Queued);
    }
    apply_to_current_directory(tab, changes, removed_paths, order)
}

/// 标签里已加载的展开目录（列视图父列、侧栏树、图标展开共用）；重新加载
/// 中的展开目录同样排队。
fn place_in_expanded_directory(
    tab: &mut BrowserTab,
    directory: &Path,
    changes: &[ResolvedEntryChange],
    order: &ListingOrder,
) -> Option<Placement> {
    let expanded = tab.expanded_directories.get(directory)?;
    if expanded.status.scan_in_flight() {
        let scan_generation = expanded.load_generation;
        tab.queue_changes_during_scan(directory, scan_generation, changes);
        return Some(Placement::Queued);
    }
    apply_to_expanded_directory(tab, directory, changes, order)
}

/// 当前目录扫描落地后，把它进行期间排队的变化按到达顺序重放到结果上。
/// 与直接应用走同一个函数，增量语义完全一致。按读目录时的顺序放（见 `ListingOrder::as_scanned`）。
pub(super) fn replay_changes_queued_during_current_scan(
    tab: &mut BrowserTab,
    scan_generation: u64,
    sort_options: &file_core::ScanOptions,
) {
    let Some(directory) = tab.current_directory().map(Path::to_path_buf) else {
        return;
    };
    let changes = tab.take_changes_queued_during_scan(&directory, scan_generation);
    if !changes.is_empty() {
        apply_to_current_directory(
            tab,
            &changes,
            &removed_paths(&changes),
            &ListingOrder::as_scanned(sort_options),
        );
    }
}

/// 标签当前目录的主列表；没有列表来源（还没加载到可应用状态）时为 `None`。
fn apply_to_current_directory(
    tab: &mut BrowserTab,
    changes: &[ResolvedEntryChange],
    removed_paths: &[PathBuf],
    order: &ListingOrder,
) -> Option<Placement> {
    let source = tab.listing_source.as_mut()?;
    let Some(edit) = edit_listing(&mut tab.entries, source, changes, order) else {
        return Some(Placement::Unchanged);
    };
    let child_count = tab.entries.len();
    tab.root_groups.follow_edit(&tab.entries, &edit);
    let selection = tab.selected_paths.follow_edit(&tab.entries, &edit);
    forget_removed_paths(tab, removed_paths);
    Some(Placement::Applied {
        child_count,
        edit,
        selection,
    })
}

/// 展开目录（多栏的父栏、侧栏树、图标展开）的列表；扫描落地后也用它重放排队的变化。
pub(super) fn apply_to_expanded_directory(
    tab: &mut BrowserTab,
    directory: &Path,
    changes: &[ResolvedEntryChange],
    order: &ListingOrder,
) -> Option<Placement> {
    let expanded = tab.expanded_directories.get_mut(directory)?;
    let source = expanded.listing_source.as_mut()?;
    let Some(edit) = edit_listing(&mut expanded.entries, source, changes, order) else {
        return Some(Placement::Unchanged);
    };
    let child_count = expanded.entries.len();
    let selection = tab.selected_paths.follow_edit(&expanded.entries, &edit);
    forget_removed_paths(tab, &removed_paths(changes));
    Some(Placement::Applied {
        child_count,
        edit,
        selection,
    })
}

/// 列表上没了的路径（删掉的、改名前的旧名）带走它们在标签里的一切：选择、锚点、多栏链（面包屑）、
/// 它下面的展开目录。和自己的移动任务完成时（`migrate_completed_paths`）同一个收拾函数。列表要先
/// 更新：收拾时列表里还有这些路径，会当成整棵树作废。
fn forget_removed_paths(tab: &mut BrowserTab, removed_paths: &[PathBuf]) {
    for path in removed_paths {
        tab.discard_unavailable_directory_subtree(path);
    }
}

/// 把一批变化合进一个列表：按到达顺序折成"每个路径最后是什么"，新条目编号后一次合进快照。
/// 只碰变了的条目，开销和列表长短无关（见 `DirectoryEntrySnapshot::apply_edit`）。比较函数和整表
/// 排序是同一个（`ListingOrder`），合进来的顺序和重排一遍一样。列表上什么都没变时返回 `None`。
fn edit_listing(
    entries: &mut DirectoryEntrySnapshot,
    source: &mut ListingSource,
    changes: &[ResolvedEntryChange],
    order: &ListingOrder,
) -> Option<EntryEdit> {
    let mut latest = HashMap::new();
    for change in changes {
        let (gone, arrived) = match change {
            ResolvedEntryChange::Added(entry) | ResolvedEntryChange::ContentChanged(entry) => {
                (None, Some(entry))
            }
            ResolvedEntryChange::Renamed { from, to } => (Some(from), Some(to)),
            ResolvedEntryChange::Removed { path } => (Some(path), None),
            ResolvedEntryChange::RescanRequired => (None, None),
        };
        if let Some(path) = gone {
            latest.insert(path.clone(), None);
        }
        if let Some(entry) = arrived.filter(|entry| order.options().includes_path(entry.path())) {
            latest.insert(
                entry.path().to_path_buf(),
                Some(source.number(entry.display_entry())),
            );
        }
    }
    entries.apply_edit(latest, |left, right| order.compare(left, right))
}

#[cfg(test)]
mod departed_tests;
#[cfg(test)]
mod tests;
