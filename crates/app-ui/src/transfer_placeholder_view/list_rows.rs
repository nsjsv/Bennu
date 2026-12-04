//! 列表的合并行流：根层条目与各展开目录的子行按显示顺序摊平，传输占位按各自
//! 目录的排序插入，分组只作用于根层。
//!
//! 行流是派生数据，按输入记住：输入的指纹没变就用上次排好的。滚动、悬停、选中、缩略图到达都不改
//! 输入，10 万个文件的目录每帧从头排一遍要十几毫秒、十几 MB 临时内存（2026-11-18 实测）。没有改成在
//! 每个改动入口作废缓存：入口散在几十个处理函数里，漏一个就显示旧内容。

use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::list_row_layout::ListRowLayout;
use super::root_grouping::RootGrouping;
use super::{transfer_sort_for_expanded, transfer_sort_for_root};
use crate::app::panes::BrowserPaneView;
use crate::app::FileBrowser;
use crate::list_view::list_snippet_line_height;
use crate::model::{DirectoryEntrySnapshot, ExpandedDirectory};
use crate::root_groups::RootGroupsCache;
use crate::transfer_placeholders::{
    merge_entries_with_placeholders, IncomingPlaceholders, MergedChunk, MergedTransferItem,
    MergedTransferItems, PlaceholderPlacement, TransferPlaceholder, TransferSortOptions,
};
use crate::visible_entries::{visible_entry_status_row, ListEntryHeights};

/// 窗格上次排好的行流。
pub(crate) type ListRowCache = RefCell<Option<Rc<ListRowLayout>>>;

/// 分好组的根层按段放时要断开的地方：挂着传输的、展开了的条目（都是 `order` 里的位置，排好）。
struct OrderedRun<'a> {
    order: &'a [u32],
    decorated: &'a [(usize, TransferPlaceholder)],
    expanded: &'a [usize],
}

/// 排一次行流时各目录的占位（只在重排时派生）。
type PlaceholdersByDirectory<'a> = HashMap<&'a Path, Vec<TransferPlaceholder>>;

/// 窗格的列表行流：输入没变就是上次那份。调用方在自己的函数里用完，期间不改模型（`row` 按下标现取条目）。
pub(crate) fn list_row_layout(
    browser: &FileBrowser,
    pane: BrowserPaneView<'_>,
    row_height: f32,
) -> Rc<ListRowLayout> {
    let sources = ListRowSources::of(browser, pane, row_height);
    let fingerprint = sources.fingerprint();
    let mut cached = pane.list_rows.borrow_mut();
    if let Some(layout) = cached
        .as_ref()
        .filter(|layout| layout.fingerprint() == fingerprint)
    {
        return Rc::clone(layout);
    }
    let layout = Rc::new(sources.build(fingerprint));
    *cached = Some(Rc::clone(&layout));
    layout
}

/// 排行流读的全部输入：只从这里建，指纹也只从这里算。
struct ListRowSources<'a> {
    root: &'a DirectoryEntrySnapshot,
    root_directory: Option<&'a Path>,
    root_sort: TransferSortOptions,
    grouping: Option<RootGrouping>,
    /// 根层条目的分组键（分组时按它分；还没算好时先不分）。
    root_groups: &'a RootGroupsCache,
    expanded: &'a HashMap<PathBuf, ExpandedDirectory>,
    /// 根目录和显示中的展开目录正在传入的条目；没有的目录不在表里。
    incoming: Vec<(&'a Path, IncomingPlaceholders<'a>)>,
    heights: ListEntryHeights<'a>,
    entry_metadata_revision: u64,
}

impl<'a> ListRowSources<'a> {
    fn of(browser: &'a FileBrowser, pane: BrowserPaneView<'a>, row_height: f32) -> Self {
        // 传输只会落进真实目录，回收站、搜索的根层没有占位。
        let shown_expanded = pane
            .expanded_directories
            .iter()
            .filter(|(_, expanded)| expanded.is_expanded || expanded.is_collapsing)
            .map(|(path, _)| path.as_path());
        let incoming = pane
            .current_directory()
            .into_iter()
            .chain(shown_expanded)
            .map(|directory| {
                (
                    directory,
                    IncomingPlaceholders::of(&browser.operation_queue, directory),
                )
            })
            .filter(|(_, incoming)| !incoming.is_empty())
            .collect();
        Self {
            root: pane.entries,
            root_directory: pane.current_directory(),
            root_sort: transfer_sort_for_root(browser),
            grouping: RootGrouping::for_pane_root(browser, pane.location),
            root_groups: pane.root_groups,
            expanded: pane.expanded_directories,
            incoming,
            heights: ListEntryHeights::at(
                pane.location,
                row_height,
                list_snippet_line_height(browser.user_config().list_view_density),
            ),
            entry_metadata_revision: browser.entry_metadata_revision,
        }
    }

    /// 先解构：加了输入没算进指纹，编译不过。大块数据（条目、摘要表）只算版本号。
    fn fingerprint(&self) -> u64 {
        let Self {
            root,
            root_directory,
            root_sort,
            grouping,
            root_groups,
            expanded,
            incoming,
            heights,
            entry_metadata_revision,
        } = self;
        let mut hasher = DefaultHasher::new();
        // 分组键补到文件信息、跟着编辑改都会换号（`RootGroupKeys::version`）。
        let group_keys = grouping
            .as_ref()
            .and_then(|_| root_groups.keys_for(root).map(|keys| keys.version()));
        (
            root.revision(),
            root_directory,
            root_sort,
            grouping,
            group_keys,
            heights,
        )
            .hash(&mut hasher);
        // 条目里的文件信息补上时快照不变。插入占位（按大小、修改时间比位置）读它，只在这时算进去；
        // 否则滚动中可见行补信息会让行流一直重排。按大小、日期分组读的信息在分组键里。
        let reads_entry_metadata = !incoming.is_empty();
        reads_entry_metadata
            .then_some(*entry_metadata_revision)
            .hash(&mut hasher);
        // 两张表都按项相加，与遍历顺序无关。占位只看修订号：内容变了它就变。
        hasher.write_u64(unordered(incoming.iter().map(|(directory, incoming)| {
            let mut hasher = DefaultHasher::new();
            (directory, incoming.revision()).hash(&mut hasher);
            hasher.finish()
        })));
        hasher.write_u64(unordered(expanded.iter().map(|(path, directory)| {
            let mut hasher = DefaultHasher::new();
            (
                path,
                directory.entries.revision(),
                std::mem::discriminant(&directory.status),
                directory.is_expanded,
                directory.is_collapsing,
                directory.animation_progress.to_bits(),
                transfer_sort_for_expanded(*root_sort, directory),
            )
                .hash(&mut hasher);
            hasher.finish()
        })));
        hasher.finish()
    }

    fn build(&self, fingerprint: u64) -> ListRowLayout {
        let placeholders = self
            .incoming
            .iter()
            .map(|(directory, incoming)| (*directory, incoming.placeholders()))
            .collect();
        self.lay_out(fingerprint, &placeholders)
    }

    fn lay_out(
        &self,
        fingerprint: u64,
        placeholders: &PlaceholdersByDirectory<'_>,
    ) -> ListRowLayout {
        let mut layout = ListRowLayout::new(
            fingerprint,
            self.heights.row_height(),
            self.heights.snippet_line_height(),
        );
        let root_placeholders = placeholders_in(placeholders, self.root_directory);
        let grouped = self.grouping.as_ref().and_then(|grouping| {
            let keys = self.root_groups.keys_for(self.root)?;
            let placement = PlaceholderPlacement::new(self.root, root_placeholders, self.root_sort);
            let grouped = keys.partition(&placement, grouping.direction, grouping.language);
            Some((grouped, placement))
        });
        let Some((grouped, placement)) = grouped else {
            let root = layout.add_segment(None, 0, 1.0);
            let merged =
                merge_entries_with_placeholders(self.root, root_placeholders, self.root_sort);
            self.push_merged(&mut layout, placeholders, root, self.root, &merged);
            return layout.finish();
        };
        // 分组开启:目录(含目录占位)稳定置顶(不受 directories_first 影响),文件段按组分段,每组先输出
        // 组头行再摊平组内条目/占位行。条目按分好的顺序整段放，只在挂着传输、展开了的条目处断开。
        let root = layout
            .add_grouped_root_segment(Rc::clone(&grouped.order), Rc::clone(&grouped.positions));
        let at_position = |index: usize| grouped.positions[index] as usize;
        let mut decorated = placement
            .decorations()
            .iter()
            .map(|(index, transfer)| (at_position(*index), transfer.clone()))
            .collect::<Vec<_>>();
        decorated.sort_by_key(|(position, _)| *position);
        let expanded = self
            .expanded_positions(self.root)
            .into_iter()
            .map(at_position)
            .collect::<Vec<_>>();
        let mut expanded = expanded;
        expanded.sort_unstable();
        let run = OrderedRun {
            order: &grouped.order,
            decorated: &decorated,
            expanded: &expanded,
        };
        for section in &grouped.sections {
            if let Some(descriptor) = &section.descriptor {
                layout.push_group_header(
                    descriptor.title.clone(),
                    descriptor.index_label.clone(),
                    section.len(),
                );
            }
            let mut start = section.members.start;
            for (before, placeholder) in &section.placeholders {
                let at = section.members.start + before;
                self.push_ordered(&mut layout, placeholders, root, start..at, &run);
                layout.push_placeholder(placeholder.clone());
                start = at;
            }
            self.push_ordered(
                &mut layout,
                placeholders,
                root,
                start..section.members.end,
                &run,
            );
        }
        layout.finish()
    }

    /// 分好组的根层一段（`order` 里的位置）：整段放，挂着传输的、展开了的条目单独放（展开的接上子行）。
    fn push_ordered(
        &self,
        layout: &mut ListRowLayout,
        placeholders: &PlaceholdersByDirectory<'_>,
        segment: u32,
        positions: std::ops::Range<usize>,
        run: &OrderedRun<'_>,
    ) {
        let in_range = |list: &[usize]| {
            let start = list.partition_point(|position| *position < positions.start);
            let end = list.partition_point(|position| *position < positions.end);
            list[start..end].to_vec()
        };
        let decorated_positions = run
            .decorated
            .iter()
            .map(|(position, _)| *position)
            .collect::<Vec<_>>();
        let mut stops = in_range(&decorated_positions);
        stops.extend(in_range(run.expanded));
        stops.sort_unstable();
        stops.dedup();
        let mut start = positions.start;
        for stop in stops {
            layout.push_entries(segment, start..stop, 0.0);
            let transfer = run
                .decorated
                .binary_search_by_key(&stop, |(position, _)| *position)
                .ok()
                .map(|found| run.decorated[found].1.clone());
            layout.push_entry(segment, stop, 0.0, transfer);
            if run.expanded.binary_search(&stop).is_ok() {
                let index = run.order[stop] as usize;
                self.push_expansion(layout, placeholders, segment, self.root[index].path());
            }
            start = stop + 1;
        }
        layout.push_entries(segment, start..positions.end, 0.0);
    }

    /// 一个目录段按块排：连着的条目整段放进去，只在展开了的条目处断开、接上它的子行。开销和占位、
    /// 展开目录的个数有关，和条目数无关。搜索结果里行高随摘要变，才逐个排。
    fn push_merged(
        &self,
        layout: &mut ListRowLayout,
        placeholders: &PlaceholdersByDirectory<'_>,
        segment: u32,
        entries: &DirectoryEntrySnapshot,
        merged: &MergedTransferItems<'_>,
    ) {
        if !self.heights.uniform() {
            for item in merged.iter() {
                self.push_item(layout, placeholders, segment, &item);
            }
            return;
        }
        let expanded = self.expanded_positions(entries);
        for chunk in merged.chunks() {
            match chunk {
                MergedChunk::Entries(range) => {
                    let mut start = range.start;
                    let first = expanded.partition_point(|position| *position < range.start);
                    for &position in expanded[first..]
                        .iter()
                        .take_while(|position| **position < range.end)
                    {
                        layout.push_entries(segment, start..position + 1, 0.0);
                        self.push_expansion(
                            layout,
                            placeholders,
                            segment,
                            entries[position].path(),
                        );
                        start = position + 1;
                    }
                    layout.push_entries(segment, start..range.end, 0.0);
                }
                MergedChunk::Decorated { index, transfer } => {
                    layout.push_entry(segment, index, 0.0, Some(transfer));
                    self.push_expansion(layout, placeholders, segment, entries[index].path());
                }
                MergedChunk::Placeholder(placeholder) => layout.push_placeholder(placeholder),
            }
        }
    }

    /// 这份条目里展开着（含正在收起）的目录在第几项，从小到大。
    fn expanded_positions(&self, entries: &DirectoryEntrySnapshot) -> Vec<usize> {
        let mut positions = self
            .expanded
            .iter()
            .filter(|(_, expanded)| expanded.is_expanded || expanded.is_collapsing)
            .filter_map(|(path, _)| entries.position(path))
            .collect::<Vec<_>>();
        positions.sort_unstable();
        positions
    }

    /// 单个合并项:条目行后紧跟其展开子行,占位行直接入流。
    fn push_item(
        &self,
        layout: &mut ListRowLayout,
        placeholders: &PlaceholdersByDirectory<'_>,
        segment: u32,
        item: &MergedTransferItem<'_>,
    ) {
        match item {
            MergedTransferItem::Entry {
                entry,
                index,
                transfer,
            } => {
                layout.push_entry(
                    segment,
                    *index,
                    self.heights.snippet_height(entry),
                    transfer.clone(),
                );
                self.push_expansion(layout, placeholders, segment, entry.path());
            }
            // 占位行参与条纹交替。被同名真实条目替换时序号 1:1 传承,行相位不跳变;
            // 仅取消且未落地时后续行移一次相位,与任何普通行增删一致。
            MergedTransferItem::Placeholder(placeholder) => {
                layout.push_placeholder(placeholder.clone())
            }
        }
    }

    /// 展开目录的状态行与子行:折叠中仍显示,Loading 不暴露子条目,Error/空目录显示状态行;
    /// 刷新中照常显示旧条目,结果落地整体替换(磁盘变化触发的重扫不闪)。
    fn push_expansion(
        &self,
        layout: &mut ListRowLayout,
        placeholders: &PlaceholdersByDirectory<'_>,
        parent: u32,
        path: &Path,
    ) {
        let Some(expanded) = self
            .expanded
            .get(path)
            .filter(|expanded| expanded.is_expanded || expanded.is_collapsing)
        else {
            return;
        };
        let (depth, progress) = layout.segment_depth_progress(parent);
        let expansion_progress = expanded.animation_progress.clamp(0.0, 1.0);
        if let Some(status) = visible_entry_status_row(expanded) {
            layout.push_status(status, depth + 1, layout.row_height() * expansion_progress);
        }
        if !expanded.status.has_listing() {
            return;
        }
        let children = if expanded.is_expanded
            && !expanded.is_collapsing
            && layout.segment_is_selectable(parent)
        {
            layout.add_segment(
                Some(path.to_path_buf()),
                depth + 1,
                progress * expansion_progress,
            )
        } else {
            layout.add_closing_segment(path.to_path_buf(), depth + 1, progress * expansion_progress)
        };
        let merged = merge_entries_with_placeholders(
            &expanded.entries,
            placeholders_in(placeholders, Some(path)),
            transfer_sort_for_expanded(self.root_sort, expanded),
        );
        self.push_merged(layout, placeholders, children, &expanded.entries, &merged);
    }
}

fn placeholders_in<'p>(
    placeholders: &'p PlaceholdersByDirectory<'_>,
    directory: Option<&Path>,
) -> &'p [TransferPlaceholder] {
    directory
        .and_then(|directory| placeholders.get(directory))
        .map_or(&[], Vec::as_slice)
}

fn unordered(hashes: impl Iterator<Item = u64>) -> u64 {
    hashes.fold(0, u64::wrapping_add)
}

/// 测试用：根目录的占位直接给，不用拼操作队列任务；其余输入照常从窗格取。
#[cfg(test)]
pub(super) fn list_row_layout_with_root_placeholders(
    browser: &FileBrowser,
    pane: BrowserPaneView<'_>,
    row_height: f32,
    placeholders: Vec<TransferPlaceholder>,
) -> ListRowLayout {
    let sources = ListRowSources::of(browser, pane, row_height);
    let by_directory = sources
        .root_directory
        .map(|directory| (directory, placeholders))
        .into_iter()
        .collect();
    sources.lay_out(0, &by_directory)
}
