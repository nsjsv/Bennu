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
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use file_core::DirectoryEntry;
use file_operations::IncomingDirectory;

use super::list_row_layout::ListRowLayout;
use super::root_grouping::RootGrouping;
use super::{transfer_sort_for_expanded, transfer_sort_for_root};
use crate::app::panes::BrowserPaneView;
use crate::app::FileBrowser;
use crate::list_view::list_snippet_line_height;
use crate::model::{DirectoryEntrySnapshot, ExpandedDirectory};
use crate::root_groups::RootGroupsCache;
use crate::transfer_placeholders::{
    incoming_version, IncomingOrders, PlaceholderPlacement, TransferSortOptions, WaitingRun,
};
use crate::visible_entries::{visible_entry_status_row, ListEntryHeights};

/// 窗格上次排好的行流。
pub(crate) type ListRowCache = RefCell<Option<Rc<ListRowLayout>>>;

/// 一个目录段排成行时怎么排：条目按位置放（没分组时位置就是下标），占位插在哪几个位置前，哪几个位置的条目
/// 展开着（从小到大）。
struct SegmentRows<'a> {
    segment: u32,
    entry_at: &'a dyn Fn(usize) -> &'a DirectoryEntry,
    waiting: &'a [WaitingRun],
    expanded: Vec<usize>,
}

/// 一个显示着的目录正在传入的条目。
struct IncomingSource<'a> {
    directory: &'a Path,
    incoming: &'a IncomingDirectory,
    sort: TransferSortOptions,
}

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
    incoming: Vec<IncomingSource<'a>>,
    /// 它们排好的次序：由 `incoming` 来的，不是输入。
    incoming_orders: &'a IncomingOrders,
    heights: ListEntryHeights<'a>,
    entry_metadata_revision: u64,
}

impl<'a> ListRowSources<'a> {
    fn of(browser: &'a FileBrowser, pane: BrowserPaneView<'a>, row_height: f32) -> Self {
        // 传输只会落进真实目录，回收站、搜索的根层没有占位。
        let root_sort = transfer_sort_for_root(browser, pane.location);
        let shown_expanded = (pane.expanded_directories.iter()).map(|(directory, expanded)| {
            let sort = transfer_sort_for_expanded(root_sort, expanded);
            (directory.as_path(), sort)
        });
        let root = (pane.current_directory()).map(|directory| (directory, root_sort));
        let incoming = root
            .into_iter()
            .chain(shown_expanded)
            .filter_map(|(directory, sort)| {
                Some(IncomingSource {
                    directory,
                    incoming: browser.operation_queue.incoming(directory)?,
                    sort,
                })
            })
            .collect();
        Self {
            root: pane.entries,
            root_directory: pane.current_directory(),
            root_sort,
            grouping: RootGrouping::for_pane_root(browser, pane.location),
            root_groups: pane.root_groups,
            expanded: pane.expanded_directories,
            incoming,
            incoming_orders: &browser.incoming_orders,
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
            incoming_orders: _,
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
        // 条目里的文件信息补上时快照不变。按大小、修改时间排时占位和条目比位置要读它，只在这时算进去；
        // 否则滚动中可见行补信息会让行流一直重排。按大小、日期分组读的信息在分组键里。
        let reads_entry_metadata =
            (incoming.iter()).any(|source| source.sort.field.needs_filesystem_metadata());
        reads_entry_metadata
            .then_some(*entry_metadata_revision)
            .hash(&mut hasher);
        // 两张表都按项相加，与遍历顺序无关。
        hasher.write_u64(unordered(incoming.iter().map(|source| {
            let mut hasher = DefaultHasher::new();
            (source.directory, incoming_version(source.incoming)).hash(&mut hasher);
            hasher.finish()
        })));
        hasher.write_u64(unordered(expanded.iter().map(|(path, directory)| {
            let mut hasher = DefaultHasher::new();
            (
                path,
                directory.entries.revision(),
                std::mem::discriminant(&directory.status),
                transfer_sort_for_expanded(*root_sort, directory),
            )
                .hash(&mut hasher);
            hasher.finish()
        })));
        hasher.finish()
    }

    fn build(&self, fingerprint: u64) -> ListRowLayout {
        let mut layout = ListRowLayout::new(fingerprint, self.heights.row_height());
        let placement = self.placement(&mut layout, self.root_directory, self.root);
        let keys = (self.grouping.as_ref())
            .and_then(|grouping| Some((grouping, self.root_groups.keys_for(self.root)?)));
        let Some((grouping, keys)) = keys else {
            let root = layout.add_segment(None, 0, placement.waiting.clone());
            self.push_directory(&mut layout, root, self.root, &placement);
            return layout.finish();
        };
        // 分组开启：文件夹（连同要来的文件夹）稳定置顶（不受 directories_first 影响），文件段按组分段，每组先输出组头行
        // 再排组内的。条目按分好的顺序整段放。
        let grouped = keys.partition(&placement, grouping.direction, grouping.language);
        let root = layout.add_segment(None, 0, grouped.waiting);
        layout.order_segment(
            root,
            Rc::clone(&grouped.order),
            Rc::clone(&grouped.positions),
        );
        let mut expanded = self.expanded_positions(self.root);
        for index in &mut expanded {
            *index = grouped.positions[*index] as usize;
        }
        expanded.sort_unstable();
        let mut rows = SegmentRows {
            segment: root,
            entry_at: &|position| &self.root[grouped.order[position] as usize],
            waiting: &[],
            expanded,
        };
        for section in &grouped.sections {
            if let Some(descriptor) = &section.descriptor {
                layout.push_group_header(descriptor.title.clone(), descriptor.index_label.clone());
            }
            rows.waiting = &section.waiting;
            self.push_rows(&mut layout, &rows, section.members.clone());
        }
        layout.finish()
    }

    /// 正在传进 `directory` 的占位落在 `entries` 的哪里。行流留着它：列表变了从它挪过去，不从头归并。
    fn placement(
        &self,
        layout: &mut ListRowLayout,
        directory: Option<&Path>,
        entries: &DirectoryEntrySnapshot,
    ) -> Rc<PlaceholderPlacement> {
        let source = (self.incoming.iter()).find(|source| Some(source.directory) == directory);
        let Some(source) = source else {
            return Rc::default();
        };
        let placement = self.incoming_orders.placement(
            source.directory,
            source.incoming,
            entries,
            self.entry_metadata_revision,
            source.sort,
        );
        layout.keep_placement(Rc::clone(&placement));
        placement
    }

    /// 一个没分组的目录。
    fn push_directory(
        &self,
        layout: &mut ListRowLayout,
        segment: u32,
        entries: &DirectoryEntrySnapshot,
        placement: &PlaceholderPlacement,
    ) {
        let rows = SegmentRows {
            segment,
            entry_at: &|index| &entries[index],
            waiting: &placement.runs,
            expanded: self.expanded_positions(entries),
        };
        self.push_rows(layout, &rows, 0..entries.len());
    }

    /// 目录段的一段（`positions`）：占位插在各自的位置前面。开销和占位分成几段、展开着几个目录有关，和条目数无关。
    fn push_rows(
        &self,
        layout: &mut ListRowLayout,
        rows: &SegmentRows<'_>,
        positions: Range<usize>,
    ) {
        let mut start = positions.start;
        for run in rows.waiting {
            self.push_entries(layout, rows, start..run.before_entry);
            layout.push_waiting(rows.segment, run.ranks.clone());
            start = run.before_entry;
        }
        self.push_entries(layout, rows, start..positions.end);
    }

    /// 连着的条目整段放进去，只在展开了的条目处断开、接上它的子行。
    fn push_entries(
        &self,
        layout: &mut ListRowLayout,
        rows: &SegmentRows<'_>,
        positions: Range<usize>,
    ) {
        let first = (rows.expanded).partition_point(|position| *position < positions.start);
        let mut start = positions.start;
        for &folder in (rows.expanded[first..].iter()).take_while(|at| **at < positions.end) {
            self.push_plain_entries(layout, rows, start..folder + 1);
            self.push_expansion(layout, rows.segment, (rows.entry_at)(folder).path());
            start = folder + 1;
        }
        self.push_plain_entries(layout, rows, start..positions.end);
    }

    /// 搜索结果里行高随摘要变，才逐个放。
    fn push_plain_entries(
        &self,
        layout: &mut ListRowLayout,
        rows: &SegmentRows<'_>,
        positions: Range<usize>,
    ) {
        if self.heights.uniform() {
            layout.push_entries(rows.segment, positions, 0.0);
            return;
        }
        for position in positions {
            let snippet = self.heights.snippet_height((rows.entry_at)(position));
            layout.push_entries(rows.segment, position..position + 1, snippet);
        }
    }

    /// 这份条目里展开着的目录在第几项，从小到大。
    fn expanded_positions(&self, entries: &DirectoryEntrySnapshot) -> Vec<usize> {
        let mut positions = self
            .expanded
            .keys()
            .filter_map(|path| entries.position(path))
            .collect::<Vec<_>>();
        positions.sort_unstable();
        positions
    }

    /// 展开目录的状态行与子行:Loading 不暴露子条目,Error/空目录显示状态行;
    /// 刷新中照常显示旧条目,结果落地整体替换(磁盘变化触发的重扫不闪)。
    fn push_expansion(&self, layout: &mut ListRowLayout, parent: u32, path: &Path) {
        let Some(expanded) = self.expanded.get(path) else {
            return;
        };
        let folder = layout.item_count() - 1;
        let depth = layout.segment_depth(parent) + 1;
        if let Some(status) = visible_entry_status_row(expanded) {
            layout.push_status(status, depth, layout.row_height());
        }
        if expanded.status.has_listing() {
            let placement = self.placement(layout, Some(path), &expanded.entries);
            let children =
                layout.add_segment(Some(path.to_path_buf()), depth, placement.waiting.clone());
            self.push_directory(layout, children, &expanded.entries, &placement);
        }
        layout.close_unfolded(folder);
    }
}

fn unordered(hashes: impl Iterator<Item = u64>) -> u64 {
    hashes.fold(0, u64::wrapping_add)
}
