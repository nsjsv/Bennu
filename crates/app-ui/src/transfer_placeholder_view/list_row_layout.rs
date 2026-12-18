//! 排好的列表行流。不借用条目：条目行只记（目录段, 下标），画哪行才现取条目，所以帧之间留得住
//! （什么时候重排见 `list_rows`）。
//!
//! 连着的、等高的、同一目录段里下标相连的条目行记成一段，不逐行记：10 万项的目录没有占位、没有展开
//! 时只有一段，重排（切视图、读完目录、目录里有变化）和条目数无关。占位、展开状态、组头、行高不同的
//! 行（搜索结果的摘要）单独成段。行号、纵坐标、条目到行都在段上二分，再在段内算出来。

use std::cell::{OnceCell, RefCell};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use file_core::DirectoryEntry;
use iced::Point;

use crate::app::panes::BrowserPaneView;
use crate::list_view::LIST_GROUP_HEADER_HEIGHT;
use crate::model::{DirectoryEntrySnapshot, FileGroupRailEntry};
use crate::transfer_placeholders::TransferPlaceholder;
use crate::visible_entries::{ListEntryHeights, VisibleEntry, VisibleEntryStatusRow};
use bennu_theme::list_rows::SelectionRunPosition;
use bennu_theme::virtual_range::VirtualRange;

#[path = "list_row_items.rs"]
mod items;
pub(crate) use items::ItemKeys;

/// 列表的一行：真实条目行、展开状态行、传输占位行与组头行交错。
///
/// 条纹相位不变量:整条行流共用一个计数器,按屏幕自上而下的顺序,
/// 条目/占位/展开状态行各消耗一个序号,只有组头行透传(它是分隔
/// chrome,不算数据行)。旧实现每个展开目录段各自从 0 起算,子段结束
/// 后根段接着旧值继续,展开处出现连续两行同色;QTreeView 的
/// alternatingRowColors 同样按可见行全局交替。
pub(crate) enum ListTransferRow<'a> {
    Entry {
        visible: VisibleEntry<'a>,
        /// 同名传输占位改为装饰挂在真实行上(图标叠加进度环),不再单独成行。
        transfer: Option<&'a TransferPlaceholder>,
        stripe_index: usize,
        /// 搜索结果里正文摘要那一行的高度；没有摘要为 0。
        snippet_height: f32,
    },
    DirectoryStatusRow {
        status: VisibleEntryStatusRow,
        depth: usize,
        height: f32,
        stripe_index: usize,
    },
    Placeholder {
        placeholder: &'a TransferPlaceholder,
        stripe_index: usize,
    },
    /// 根目录分组标题行:仅分组开启时插入文件段之前,标题是构造时本地化的成品文案。
    GroupHeader {
        title: &'a str,
        count: usize,
        height: f32,
    },
}

/// 不是条目的一行：占位和组头放旁表。
#[derive(Debug, Clone, Copy)]
enum ListRowSlot {
    Placeholder {
        placeholder: u32,
    },
    DirectoryStatus {
        status: VisibleEntryStatusRow,
        depth: u32,
    },
    GroupHeader {
        header: u32,
    },
}

#[derive(Debug, Clone, Copy)]
enum PieceRows {
    /// 一个目录段里下标 `first_index` 起连着的 `count` 个条目，每行 `row_height` 高。
    Entries {
        segment: u32,
        first_index: u32,
        count: u32,
        row_height: f32,
    },
    /// 单独一行。
    Single { slot: ListRowSlot, height: f32 },
}

/// 一段行：前面有几行、前面多高。
#[derive(Debug, Clone, Copy)]
struct ListRowPiece {
    first_row: u32,
    top: f32,
    rows: PieceRows,
}

impl ListRowPiece {
    fn len(&self) -> u32 {
        match self.rows {
            PieceRows::Entries { count, .. } => count,
            PieceRows::Single { .. } => 1,
        }
    }

    fn row_height(&self) -> f32 {
        match self.rows {
            PieceRows::Entries { row_height, .. } => row_height,
            PieceRows::Single { height, .. } => height,
        }
    }

    fn bottom(&self) -> f32 {
        self.top + self.len() as f32 * self.row_height()
    }

    /// 段里第 `row` 行（整条行流的行号）的顶。
    fn top_of(&self, row: usize) -> f32 {
        self.top + (row - self.first_row as usize) as f32 * self.row_height()
    }
}

/// 条目行所在的目录：0 号是根层，其余是展开的子目录。
#[derive(Debug)]
struct ListRowSegment {
    directory: Option<PathBuf>,
    depth: usize,
    animation_progress: f32,
    /// 移动键、Shift 范围走得到这段的行：正在收起（及其里面）的段只是动画，不能选。
    selectable: bool,
    /// （起始下标, 行段）按下标排好：按条目下标找行只在这里二分。分组的根层按分好的顺序记（见
    /// `order`），这里的"下标"是在那个顺序里的位置。
    pieces_by_index: Vec<(u32, u32)>,
    /// 分组的根层：条目按分好组的顺序（第几位是哪个下标）和反过来（下标在第几位）。没分组时没有。
    order: Option<(Rc<[u32]>, Rc<[u32]>)>,
}

#[derive(Debug)]
struct ListGroupHeader {
    row: usize,
    /// 这一组从第几项起（Tondo 的列表里组头不算一项）。
    first_item: usize,
    title: String,
    count: usize,
}

#[derive(Debug)]
pub(crate) struct ListRowLayout {
    fingerprint: u64,
    row_height: f32,
    snippet_line_height: f32,
    pieces: Vec<ListRowPiece>,
    segments: Vec<ListRowSegment>,
    /// 能选的条目行段（行段号, 它之前有几个能选的条目），从上到下：移动键、Shift 范围、打字跳转、
    /// 操作顺序走的那一串。
    selectable_pieces: Vec<(u32, u32)>,
    selectable_count: usize,
    placeholder_rows: Vec<TransferPlaceholder>,
    /// （行号, 占位）按行号排好：挂在真实行上的同名传输占位。
    decorations: Vec<(usize, TransferPlaceholder)>,
    headers: Vec<ListGroupHeader>,
    rail: Vec<FileGroupRailEntry>,
    /// 上次换成项的选中（选中的版本号、哪几项）：[`Self::selected_items`]。
    selected_items: RefCell<Option<(u64, Rc<[Range<usize>]>)>>,
    /// [`Self::inert_items`]，第一次要时算。
    inert_items: OnceCell<Rc<[usize]>>,
}

impl ListRowLayout {
    pub(super) fn new(fingerprint: u64, row_height: f32, snippet_line_height: f32) -> Self {
        Self {
            fingerprint,
            row_height,
            snippet_line_height,
            pieces: Vec::new(),
            segments: Vec::new(),
            selectable_pieces: Vec::new(),
            selectable_count: 0,
            placeholder_rows: Vec::new(),
            decorations: Vec::new(),
            headers: Vec::new(),
            rail: Vec::new(),
            selected_items: RefCell::new(None),
            inert_items: OnceCell::new(),
        }
    }

    pub(crate) fn fingerprint(&self) -> u64 {
        self.fingerprint
    }

    pub(super) fn row_height(&self) -> f32 {
        self.row_height
    }

    pub(super) fn add_segment(
        &mut self,
        directory: Option<PathBuf>,
        depth: usize,
        animation_progress: f32,
    ) -> u32 {
        self.push_segment(directory, depth, animation_progress, true)
    }

    /// 正在收起的展开目录：行照常画（收起动画），但不在移动键走的那一串里。
    pub(super) fn add_closing_segment(
        &mut self,
        directory: PathBuf,
        depth: usize,
        animation_progress: f32,
    ) -> u32 {
        self.push_segment(Some(directory), depth, animation_progress, false)
    }

    /// 分组的根层：条目行按 `order` 里的位置放（`push_entries` 给的是位置）。
    pub(super) fn add_grouped_root_segment(
        &mut self,
        order: Rc<[u32]>,
        positions: Rc<[u32]>,
    ) -> u32 {
        let segment = self.push_segment(None, 0, 1.0, true);
        self.segments[segment as usize].order = Some((order, positions));
        segment
    }

    fn push_segment(
        &mut self,
        directory: Option<PathBuf>,
        depth: usize,
        animation_progress: f32,
        selectable: bool,
    ) -> u32 {
        self.segments.push(ListRowSegment {
            directory,
            depth,
            animation_progress,
            selectable,
            pieces_by_index: Vec::new(),
            order: None,
        });
        (self.segments.len() - 1) as u32
    }

    /// 段里的行能不能选（收起中的段里再展开的子段也不能）。
    pub(super) fn segment_is_selectable(&self, segment: u32) -> bool {
        self.segments[segment as usize].selectable
    }

    /// 段的（深度, 展开动画进度）。
    pub(super) fn segment_depth_progress(&self, segment: u32) -> (usize, f32) {
        let segment = &self.segments[segment as usize];
        (segment.depth, segment.animation_progress)
    }

    /// 一个条目行，按所在段的展开动画进度收缩（与 list_entry_row 的容器高度一致）。
    pub(super) fn push_entry(
        &mut self,
        segment: u32,
        index: usize,
        snippet_height: f32,
        transfer: Option<TransferPlaceholder>,
    ) {
        if let Some(transfer) = transfer {
            self.decorations.push((self.len(), transfer));
        }
        self.push_entries(segment, index..index + 1, snippet_height);
    }

    /// 一串下标相连、没有摘要的条目行（`indices` 可以是空的；分组的根层是 `order` 里的位置）。
    pub(super) fn push_entries(
        &mut self,
        segment: u32,
        indices: Range<usize>,
        snippet_height: f32,
    ) {
        if indices.is_empty() {
            return;
        }
        let progress = self.segments[segment as usize].animation_progress;
        let row_height = (self.row_height + snippet_height) * progress.clamp(0.0, 1.0);
        let count = indices.len() as u32;
        if let Some(ListRowPiece {
            rows:
                PieceRows::Entries {
                    segment: last_segment,
                    first_index,
                    count: last_count,
                    row_height: last_height,
                },
            ..
        }) = self.pieces.last_mut()
        {
            if *last_segment == segment
                && (*first_index + *last_count) as usize == indices.start
                && last_height.to_bits() == row_height.to_bits()
            {
                *last_count += count;
                if self.segments[segment as usize].selectable {
                    self.selectable_count += count as usize;
                }
                return;
            }
        }
        let piece = self.pieces.len() as u32;
        self.segments[segment as usize]
            .pieces_by_index
            .push((indices.start as u32, piece));
        if self.segments[segment as usize].selectable {
            self.selectable_pieces
                .push((piece, self.selectable_count as u32));
            self.selectable_count += count as usize;
        }
        self.push_piece(PieceRows::Entries {
            segment,
            first_index: indices.start as u32,
            count,
            row_height,
        });
    }

    pub(super) fn push_placeholder(&mut self, placeholder: TransferPlaceholder) {
        self.placeholder_rows.push(placeholder);
        let placeholder = (self.placeholder_rows.len() - 1) as u32;
        self.push_piece(PieceRows::Single {
            slot: ListRowSlot::Placeholder { placeholder },
            height: self.row_height,
        });
    }

    pub(super) fn push_status(&mut self, status: VisibleEntryStatusRow, depth: usize, height: f32) {
        self.push_piece(PieceRows::Single {
            slot: ListRowSlot::DirectoryStatus {
                status,
                depth: depth as u32,
            },
            height,
        });
    }

    /// 组头行：索引栏条目（短标签 → 组头顶）同时记下，与渲染同一份高度。
    pub(super) fn push_group_header(&mut self, title: String, index_label: String, count: usize) {
        let row = self.len();
        self.rail.push(FileGroupRailEntry {
            index_label,
            top_offset: self.content_height(),
        });
        self.headers.push(ListGroupHeader {
            row,
            first_item: row - self.headers.len(),
            title,
            count,
        });
        let header = (self.headers.len() - 1) as u32;
        self.push_piece(PieceRows::Single {
            slot: ListRowSlot::GroupHeader { header },
            height: LIST_GROUP_HEADER_HEIGHT,
        });
    }

    fn push_piece(&mut self, rows: PieceRows) {
        let (first_row, top) = self.pieces.last().map_or((0, 0.0), |last| {
            (last.first_row + last.len(), last.bottom())
        });
        self.pieces.push(ListRowPiece {
            first_row,
            top,
            rows,
        });
    }

    /// 排完：各段按下标找行的表排好（分组会打乱段里的下标顺序）。
    pub(super) fn finish(mut self) -> Self {
        for segment in &mut self.segments {
            segment.pieces_by_index.sort_unstable();
        }
        self
    }

    pub(crate) fn len(&self) -> usize {
        self.pieces
            .last()
            .map_or(0, |last| (last.first_row + last.len()) as usize)
    }

    /// 总高:视口越界自愈的最大偏移口径,与渲染累计高度一致。
    pub(crate) fn content_height(&self) -> f32 {
        self.pieces.last().map_or(0.0, ListRowPiece::bottom)
    }

    /// 第 `row` 行所在的行段。
    fn piece_of(&self, row: usize) -> Option<&ListRowPiece> {
        let found = self
            .pieces
            .partition_point(|piece| piece.first_row as usize <= row);
        let piece = self.pieces.get(found.checked_sub(1)?)?;
        (row < (piece.first_row + piece.len()) as usize).then_some(piece)
    }

    fn top(&self, row: usize) -> f32 {
        self.piece_of(row)
            .map_or_else(|| self.content_height(), |piece| piece.top_of(row))
    }

    fn bottom(&self, row: usize) -> f32 {
        self.piece_of(row).map_or_else(
            || self.content_height(),
            |piece| piece.top_of(row) + piece.row_height(),
        )
    }

    /// 底边 `<= y` 的行有几行（行底边单调不减）。
    fn rows_with_bottom_at_or_above(&self, y: f32) -> usize {
        let full = self.pieces.partition_point(|piece| piece.bottom() <= y);
        let Some(piece) = self.pieces.get(full) else {
            return self.len();
        };
        let height = piece.row_height();
        let inside = if height <= 0.0 {
            0
        } else {
            // 段内第 k 行的底边是 top + (k+1)·h；数出底边不超过 y 的那几行。
            (((y - piece.top) / height).floor().max(0.0) as u32).min(piece.len())
        };
        (piece.first_row + inside) as usize
    }

    /// 分组索引栏条目;没分组时为空。
    pub(crate) fn rail_entries(&self) -> &[FileGroupRailEntry] {
        &self.rail
    }

    pub(crate) fn has_placeholder_rows(&self) -> bool {
        !self.placeholder_rows.is_empty()
    }

    /// 第 `row` 行，条目现从 `pane` 取。
    pub(crate) fn row<'r>(
        &'r self,
        pane: BrowserPaneView<'r>,
        row: usize,
    ) -> Option<ListTransferRow<'r>> {
        let stripe_index = row - self.headers.partition_point(|header| header.row < row);
        let piece = self.piece_of(row)?;
        Some(match piece.rows {
            PieceRows::Entries { .. } => {
                let (segment, entry) = self.entry_at(pane, row)?;
                ListTransferRow::Entry {
                    visible: VisibleEntry {
                        entry,
                        depth: segment.depth,
                        animation_progress: segment.animation_progress,
                    },
                    transfer: self
                        .decorations
                        .binary_search_by_key(&row, |(decorated, _)| *decorated)
                        .ok()
                        .map(|found| &self.decorations[found].1),
                    stripe_index,
                    snippet_height: ListEntryHeights::at(
                        pane.location,
                        self.row_height,
                        self.snippet_line_height,
                    )
                    .snippet_height(entry),
                }
            }
            PieceRows::Single { slot, height } => match slot {
                ListRowSlot::Placeholder { placeholder } => ListTransferRow::Placeholder {
                    placeholder: &self.placeholder_rows[placeholder as usize],
                    stripe_index,
                },
                ListRowSlot::DirectoryStatus { status, depth } => {
                    ListTransferRow::DirectoryStatusRow {
                        status,
                        depth: depth as usize,
                        height,
                        stripe_index,
                    }
                }
                ListRowSlot::GroupHeader { header } => {
                    let header = &self.headers[header as usize];
                    ListTransferRow::GroupHeader {
                        title: &header.title,
                        count: header.count,
                        height: LIST_GROUP_HEADER_HEIGHT,
                    }
                }
            },
        })
    }

    fn segment_entries<'p>(
        &self,
        pane: BrowserPaneView<'p>,
        segment: &ListRowSegment,
    ) -> Option<&'p DirectoryEntrySnapshot> {
        match &segment.directory {
            None => Some(pane.entries),
            Some(directory) => pane
                .expanded_directories
                .get(directory)
                .map(|expanded| &expanded.entries),
        }
    }

    /// 第 `row` 行是条目行时：（所在段, 段里第几个条目）。
    fn entry_slot(&self, row: usize) -> Option<(&ListRowSegment, usize)> {
        let (segment, index) = self.entry_slot_number(row)?;
        Some((&self.segments[segment], index))
    }

    /// 第 `row` 行是条目行时：（第几段, 段里第几个条目）。
    fn entry_slot_number(&self, row: usize) -> Option<(usize, usize)> {
        let piece = self.piece_of(row)?;
        let PieceRows::Entries {
            segment,
            first_index,
            ..
        } = piece.rows
        else {
            return None;
        };
        let position = first_index as usize + row - piece.first_row as usize;
        let index = match &self.segments[segment as usize].order {
            Some((order, _)) => *order.get(position)? as usize,
            None => position,
        };
        Some((segment as usize, index))
    }

    fn entry_at<'p>(
        &self,
        pane: BrowserPaneView<'p>,
        row: usize,
    ) -> Option<(&ListRowSegment, &'p DirectoryEntry)> {
        let (segment, index) = self.entry_slot(row)?;
        let entry = self.segment_entries(pane, segment)?.get(index)?;
        Some((segment, entry))
    }

    /// 范围里的条目行（行号, 条目）；占位、状态行、组头不是条目。按可见行调度的（缩略图、文件信息、
    /// 文件夹摘要、换目录时的加载占位）都从这里取，调度的行和画出来的是同一批。
    pub(crate) fn entries_in<'p>(
        &'p self,
        pane: BrowserPaneView<'p>,
        rows: Range<usize>,
    ) -> impl Iterator<Item = (usize, VisibleEntry<'p>)> + 'p {
        rows.filter_map(move |row| {
            let (segment, entry) = self.entry_at(pane, row)?;
            Some((
                row,
                VisibleEntry {
                    entry,
                    depth: segment.depth,
                    animation_progress: segment.animation_progress,
                },
            ))
        })
    }

    /// 虚拟范围:视口上下各多排 `overscan_rows` 行。
    pub(crate) fn range_for_viewport(
        &self,
        header_height: f32,
        viewport_offset: f32,
        viewport_height: f32,
        overscan_rows: usize,
    ) -> VirtualRange {
        if self.row_height <= f32::EPSILON || viewport_height <= f32::EPSILON {
            return VirtualRange::empty();
        }
        let viewport_top = viewport_offset.max(0.0);
        let overscan_height = overscan_rows as f32 * self.row_height;
        let top = (viewport_top - header_height - overscan_height).max(0.0);
        let bottom = (viewport_top + viewport_height - header_height).max(0.0) + overscan_height;
        // 与窗口相交的行（底边在 top 之下、顶边在 bottom 之上）是连续的一段；
        // 高度为 0 的行（折叠到底）落在窗口里也算。
        let start = self.rows_with_bottom_at_or_above(top);
        let len = self.len();
        let end = if len == 0 || bottom <= 0.0 {
            0
        } else {
            // 顶边 < bottom 的行数：第 r 行的顶是第 r-1 行的底，第 0 行的顶是 0。
            (1 + self.rows_with_top_below(bottom)).min(len)
        };
        let total = self.content_height();
        if start >= end {
            return VirtualRange {
                start: len,
                end: len,
                before_height: total,
                after_height: 0.0,
            };
        }
        VirtualRange {
            start,
            end,
            before_height: self.top(start),
            after_height: (total - self.bottom(end - 1)).max(0.0),
        }
    }

    /// 前 `len - 1` 行里底边 `< y` 的有几行（原来按 `bottoms[..len-1]` 二分）。
    fn rows_with_top_below(&self, y: f32) -> usize {
        let len = self.len();
        if len <= 1 {
            return 0;
        }
        let full = self.pieces.partition_point(|piece| piece.bottom() < y);
        let counted = match self.pieces.get(full) {
            None => len,
            Some(piece) => {
                let height = piece.row_height();
                let inside = if height <= 0.0 {
                    // 底边都是 top：top < y 时整段都算。
                    if piece.top < y {
                        piece.len()
                    } else {
                        0
                    }
                } else {
                    // 段内第 k 行底边 top + (k+1)·h < y。
                    let rows = ((y - piece.top) / height).ceil() - 1.0;
                    (rows.max(0.0) as u32).min(piece.len())
                };
                (piece.first_row + inside) as usize
            }
        };
        counted.min(len - 1)
    }

    /// 还没有视口时先排前 `initial_rows` 行。
    pub(crate) fn initial_range(&self, initial_rows: usize) -> VirtualRange {
        if self.row_height <= f32::EPSILON || initial_rows == 0 {
            return VirtualRange::empty();
        }
        let end = initial_rows.min(self.len());
        VirtualRange {
            start: 0,
            end,
            before_height: 0.0,
            after_height: (self.content_height() - self.top(end)).max(0.0),
        }
    }

    /// 条目行的纵向位置（顶, 高），含表头留量:reveal/键盘跟随与渲染同一份行流,占位行与
    /// 展开状态行都计入。同一路径在多段里出现（搜索结果里展开的目录）时取最上面那行。
    pub(crate) fn vertical_bounds(
        &self,
        pane: BrowserPaneView<'_>,
        path: &Path,
        header_height: f32,
    ) -> Option<(f32, f32)> {
        let row = self
            .segments
            .iter()
            .filter_map(|segment| self.row_in_segment(pane, segment, path))
            .min()?;
        let top = self.top(row);
        Some((header_height + top, self.bottom(row) - top))
    }

    /// `path` 在这一段里的行。
    fn row_in_segment(
        &self,
        pane: BrowserPaneView<'_>,
        segment: &ListRowSegment,
        path: &Path,
    ) -> Option<usize> {
        self.row_in_listing(segment, self.segment_entries(pane, segment)?, path)
    }

    /// `path` 在这一段（条目是 `entries`）里的行。
    fn row_in_listing(
        &self,
        segment: &ListRowSegment,
        entries: &DirectoryEntrySnapshot,
        path: &Path,
    ) -> Option<usize> {
        let index = entries.position(path)?;
        let index = match &segment.order {
            Some((_, positions)) => *positions.get(index)?,
            None => index as u32,
        };
        let found = segment
            .pieces_by_index
            .partition_point(|(first_index, _)| *first_index <= index);
        let (first_index, piece) = *segment.pieces_by_index.get(found.checked_sub(1)?)?;
        let piece = &self.pieces[piece as usize];
        let offset = index - first_index;
        (offset < piece.len()).then(|| (piece.first_row + offset) as usize)
    }

    /// 能选的条目有几个。
    pub(crate) fn selectable_len(&self) -> usize {
        self.selectable_count
    }

    /// 第 `position` 个能选的条目所在的行。
    fn selectable_row(&self, position: usize) -> Option<usize> {
        if position >= self.selectable_count {
            return None;
        }
        let found = self
            .selectable_pieces
            .partition_point(|(_, before)| *before as usize <= position);
        let (piece, before) = self.selectable_pieces[found.checked_sub(1)?];
        Some(self.pieces[piece as usize].first_row as usize + position - before as usize)
    }

    /// 第 `position` 个能选的条目。
    pub(crate) fn selectable_path<'p>(
        &self,
        pane: BrowserPaneView<'p>,
        position: usize,
    ) -> Option<&'p Path> {
        let row = self.selectable_row(position)?;
        self.entry_at(pane, row).map(|(_, entry)| entry.path())
    }

    /// 第 `position` 个能选的条目在哪份条目快照的第几项。
    pub(crate) fn selectable_entry<'p>(
        &self,
        pane: BrowserPaneView<'p>,
        position: usize,
    ) -> Option<(&'p DirectoryEntrySnapshot, usize)> {
        let (segment, index) = self.entry_slot(self.selectable_row(position)?)?;
        Some((self.segment_entries(pane, segment)?, index))
    }

    /// `path` 是第几个能选的条目（同一路径出现在多段里时取最上面能选的那行）。
    pub(crate) fn selectable_position(
        &self,
        pane: BrowserPaneView<'_>,
        path: &Path,
    ) -> Option<usize> {
        self.segments
            .iter()
            .filter(|segment| segment.selectable)
            .filter_map(|segment| self.row_in_segment(pane, segment, path))
            .filter_map(|row| {
                let found = self.selectable_pieces.partition_point(|(piece, _)| {
                    self.pieces[*piece as usize].first_row as usize <= row
                });
                let (piece, before) = self.selectable_pieces[found.checked_sub(1)?];
                let piece = &self.pieces[piece as usize];
                let offset = row - piece.first_row as usize;
                (offset < piece.len() as usize).then_some(before as usize + offset)
            })
            .min()
    }

    /// 光标落点 → 条目路径:与虚拟范围/reveal 用同一份高度。组头/状态行/占位行不是条目,
    /// 落在表尾空白同样为 None。
    pub(crate) fn entry_path_at<'p>(
        &self,
        pane: BrowserPaneView<'p>,
        header_height: f32,
        point: Point,
    ) -> Option<&'p Path> {
        if self.row_height <= f32::EPSILON {
            return None;
        }
        let y = point.y - header_height;
        let row = self.rows_with_bottom_at_or_above(y);
        if row >= self.len() || y < self.top(row) {
            return None;
        }
        self.entry_at(pane, row).map(|(_, entry)| entry.path())
    }

    /// 选中连排位置:邻居行只在相邻真实条目同被选中时延续连排;占位与状态行天然断开。
    pub(crate) fn selection_run_position(
        &self,
        pane: BrowserPaneView<'_>,
        row: usize,
        selected_paths: &crate::model::SelectedPaths,
    ) -> Option<SelectionRunPosition> {
        let selected = |row: usize| {
            self.entry_at(pane, row)
                .is_some_and(|(_, entry)| selected_paths.contains(entry.path()))
        };
        if !selected(row) {
            return None;
        }
        Some(SelectionRunPosition::from_neighbors(
            row.checked_sub(1).is_some_and(selected),
            selected(row + 1),
        ))
    }
}
