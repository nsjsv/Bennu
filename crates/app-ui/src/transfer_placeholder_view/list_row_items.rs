//! Tondo 画的列表看同一份行流：组头不算一项（列表自己画组名），别的行（条目、展开文件夹的状态行、传入中的
//! 占位）一行一项。项和行、选中和项、项和条目在这里互换。

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use file_core::{DirectoryEntry, FileKind};
use tondo_ui::{Branch, Fold, Unfolded};

use super::{ListRowLayout, ListRowSegment, ListRowSlot, PieceRows};
use crate::app::panes::BrowserPaneView;
use crate::model::{DirectoryEntrySnapshot, OperationTargets, SelectedPaths};

impl ListRowLayout {
    pub(crate) fn item_count(&self) -> usize {
        self.len() - self.headers.len()
    }

    /// 第 `item` 项在第几行：前面有几个组头就往后挪几行。
    pub(crate) fn item_row(&self, item: usize) -> usize {
        item + self
            .headers
            .partition_point(|header| header.first_item <= item)
    }

    /// 各项的条目，按先后；占位、状态行没有。整份走一遍时用：一段里挨着往下数，不每项都去找它在哪一段。
    pub(crate) fn item_entries<'p>(
        &'p self,
        pane: BrowserPaneView<'p>,
    ) -> impl Iterator<Item = Option<&'p DirectoryEntry>> + 'p {
        self.pieces.iter().flat_map(move |piece| {
            let (run, items) = match piece.rows {
                PieceRows::Entries {
                    segment,
                    first_index,
                    count,
                    ..
                } => {
                    let segment = &self.segments[segment as usize];
                    let entries = self.segment_entries(pane, segment);
                    let entries = entries.expect("行流和窗格是同一份");
                    (Some((entries, &segment.order, first_index)), count)
                }
                PieceRows::Single {
                    slot: ListRowSlot::GroupHeader { .. },
                    ..
                } => (None, 0),
                PieceRows::Waiting { .. } | PieceRows::Single { .. } => (None, piece.len()),
            };
            (0..items).map(move |item| {
                let (entries, order, first) = run?;
                let position = (first + item) as usize;
                let index = match order {
                    None => position,
                    Some((order, _)) => order[position] as usize,
                };
                Some(&entries[index])
            })
        })
    }

    /// 第 `row` 行（不是组头）是第几项。
    fn row_item(&self, row: usize) -> usize {
        row - self.headers.partition_point(|header| header.row < row)
    }

    /// 分组时各组（组名、几项），加起来是全部项；没分组时是空的。根层最前面的文件夹那段没有组头，算一组
    /// `folders`。
    pub(crate) fn item_groups(&self, folders: &str) -> Vec<(String, usize)> {
        let Some(first) = self.headers.first() else {
            return Vec::new();
        };
        let mut groups = Vec::with_capacity(self.headers.len() + 1);
        if first.first_item > 0 {
            groups.push((folders.to_owned(), first.first_item));
        }
        for (index, header) in self.headers.iter().enumerate() {
            let end = self
                .headers
                .get(index + 1)
                .map_or(self.item_count(), |next| next.first_item);
            groups.push((header.title.clone(), end - header.first_item));
        }
        groups
    }

    /// 第 `item` 项在树里第几层、能不能展开。
    pub(crate) fn item_branch(&self, pane: BrowserPaneView<'_>, item: usize) -> Branch {
        let row = self.item_row(item);
        match self.row(pane, row).expect("项都在行流里") {
            super::ListTransferRow::Entry { visible, .. } => {
                let entry = visible.entry;
                let fold = match pane.location.expands_entries_in_place()
                    && entry.expands_as_directory()
                {
                    false => Fold::Leaf,
                    true => match pane.expanded_directories.contains_key(entry.path()) {
                        true => Fold::Open,
                        false => Fold::Closed,
                    },
                };
                Branch {
                    depth: visible.depth,
                    fold,
                }
            }
            super::ListTransferRow::DirectoryStatusRow { depth, .. }
            | super::ListTransferRow::Placeholder { depth, .. } => Branch {
                depth,
                fold: Fold::Leaf,
            },
            super::ListTransferRow::GroupHeader { .. } => {
                unreachable!("组头不是项")
            }
        }
    }

    /// `path` 是第几项（同一路径出现在好几段里时取最上面那行）。
    pub(crate) fn item_of_path(&self, pane: BrowserPaneView<'_>, path: &Path) -> Option<usize> {
        self.segments
            .iter()
            .filter_map(|segment| self.row_in_segment(pane, segment, path))
            .min()
            .map(|row| self.row_item(row))
    }

    /// 拖着东西停在第 `item` 项上算停在哪一项：文件夹是它自己，展开的文件夹里的别的（压缩包也是）是那个文件夹；
    /// 最外面的是它自己（它不接，放进窗格列的那个文件夹）。
    pub(crate) fn item_a_drop_lands_on(&self, pane: BrowserPaneView<'_>, item: usize) -> usize {
        let entry = self.item_entry(pane, item);
        if self.item_branch(pane, item).depth == 0 || entry.followed_kind() == FileKind::Directory {
            return item;
        }
        let folder = entry.path().parent().expect("展开的文件夹里的都有上级");
        self.item_of_path(pane, folder)
            .expect("里面的行画着，展开的那个文件夹也在行流里")
    }

    /// 选中的条目在哪几项，排好、相邻的并起来。按段扫位图（整段选的不逐项看）；分组的根层按顺序表把下标换成
    /// 位置。选中、行流都没变时用上次算好的：一次重新描述不用把几万个选中的再换一遍。
    pub(crate) fn selected_items(
        &self,
        pane: BrowserPaneView<'_>,
        selected: &SelectedPaths,
    ) -> Rc<[Range<usize>]> {
        if let Some((revision, items)) = &*self.selected_items.borrow() {
            if *revision == selected.revision() {
                return Rc::clone(items);
            }
        }
        let mut items = Vec::new();
        for segment in &self.segments {
            let entries = self
                .segment_entries(pane, segment)
                .expect("行流和窗格是同一份");
            for range in selected.ranges_in(entries) {
                match &segment.order {
                    None => self.push_position_items(segment, range, &mut items),
                    Some((_, positions)) => {
                        for index in range {
                            let position = positions[index] as usize;
                            self.push_position_items(segment, position..position + 1, &mut items);
                        }
                    }
                }
            }
        }
        items.sort_unstable_by_key(|range| range.start);
        let merged: Rc<[Range<usize>]> = items
            .into_iter()
            .fold(Vec::new(), |mut merged: Vec<Range<usize>>, range| {
                match merged.last_mut() {
                    Some(last) if last.end >= range.start => last.end = last.end.max(range.end),
                    _ => merged.push(range),
                }
                merged
            })
            .into();
        *self.selected_items.borrow_mut() = Some((selected.revision(), Rc::clone(&merged)));
        merged
    }

    /// 段里第 `positions` 这几个位置上的条目是哪几项（跨几个行段的切开）。
    fn push_position_items(
        &self,
        segment: &ListRowSegment,
        positions: Range<usize>,
        items: &mut Vec<Range<usize>>,
    ) {
        let pieces = &segment.pieces_by_index;
        let first = pieces
            .partition_point(|(first_index, _)| *first_index as usize <= positions.start)
            .saturating_sub(1);
        for &(first_index, piece) in &pieces[first..] {
            let first_index = first_index as usize;
            if first_index >= positions.end {
                break;
            }
            let piece = &self.pieces[piece as usize];
            let start = positions.start.max(first_index);
            let end = positions.end.min(first_index + piece.len() as usize);
            if start < end {
                let row = piece.first_row as usize + start - first_index;
                let item = self.row_item(row);
                items.push(item..item + end - start);
            }
        }
    }

    /// 不是条目的项（展开的文件夹下面那句状态、传入中的占位）在哪几段，从小到大：列表不让选，焦点跳过。
    pub(crate) fn inert_items(&self) -> Rc<[Range<usize>]> {
        let inert = self.inert_items.get_or_init(|| {
            self.pieces
                .iter()
                .filter(|piece| match piece.rows {
                    PieceRows::Waiting { .. }
                    | PieceRows::Single {
                        slot: ListRowSlot::DirectoryStatus { .. },
                        ..
                    } => true,
                    PieceRows::Single {
                        slot: ListRowSlot::GroupHeader { .. },
                        ..
                    }
                    | PieceRows::Entries { .. } => false,
                })
                .map(|piece| {
                    let first = self.row_item(piece.first_row as usize);
                    first..first + piece.len() as usize
                })
                .collect()
        });
        Rc::clone(inert)
    }

    /// 列表认完的选中（一段段的项）换回条目：每份快照里选了哪几段。按行段整段换，不逐项看；分组的根层
    /// 按顺序表一项项换回下标。
    pub(crate) fn chosen_entries(
        &self,
        pane: BrowserPaneView<'_>,
        items: &[Range<usize>],
    ) -> Vec<(DirectoryEntrySnapshot, Vec<Range<usize>>)> {
        let mut chosen = vec![Vec::new(); self.segments.len()];
        self.for_each_run(items, |segment, positions| {
            let ranges: &mut Vec<Range<usize>> = &mut chosen[segment];
            match &self.segments[segment].order {
                None => push_run(ranges, positions),
                Some((order, _)) => {
                    for position in positions {
                        let index = order[position] as usize;
                        push_run(ranges, index..index + 1);
                    }
                }
            }
        });
        self.segments
            .iter()
            .zip(chosen)
            .filter(|(_, ranges)| !ranges.is_empty())
            .map(|(segment, ranges)| {
                let entries = self
                    .segment_entries(pane, segment)
                    .expect("行流和窗格是同一份");
                (entries.clone(), ranges)
            })
            .collect()
    }

    /// `items` 这几段项（[`Self::selected_items`] 给的），按显示的先后。
    pub(crate) fn item_targets(
        &self,
        pane: BrowserPaneView<'_>,
        items: &[Range<usize>],
    ) -> OperationTargets {
        let mut targets = OperationTargets::default();
        self.for_each_run(items, |segment, positions| {
            let segment = &self.segments[segment];
            let listing = self
                .segment_entries(pane, segment)
                .expect("行流和窗格是同一份");
            match &segment.order {
                None => targets.push(listing, positions),
                Some((order, _)) => {
                    for index in &order[positions] {
                        let index = *index as usize;
                        targets.push(listing, index..index + 1);
                    }
                }
            }
        });
        targets
    }

    /// `path` 前面的条目和后面的条目，按显示的先后；它不在这里时两边都空着。
    pub(crate) fn entries_around(
        &self,
        pane: BrowserPaneView<'_>,
        path: &Path,
    ) -> [OperationTargets; 2] {
        let Some(item) = self.item_of_path(pane, path) else {
            return Default::default();
        };
        [0..item, item + 1..self.item_count()]
            .map(|items| self.item_targets(pane, &self.entries_among(items)))
    }

    /// `items` 里是条目的那几段：遇到不是条目的项（状态、占位）就断开。
    fn entries_among(&self, items: Range<usize>) -> Vec<Range<usize>> {
        let mut runs = Vec::new();
        let mut start = items.start;
        for inert in self.inert_items().iter() {
            if inert.start >= items.end {
                break;
            }
            if start < inert.start {
                runs.push(start..inert.start);
            }
            start = start.max(inert.end);
        }
        if start < items.end {
            runs.push(start..items.end);
        }
        runs
    }

    /// `items` 这几段项按先后落在哪几段条目里：`run` 收第几段、段里从第几个位置到第几个。
    fn for_each_run(&self, items: &[Range<usize>], mut run: impl FnMut(usize, Range<usize>)) {
        for items in items {
            let rows = self.item_row(items.start)..self.item_row(items.end - 1) + 1;
            let first = self
                .pieces
                .partition_point(|piece| ((piece.first_row + piece.len()) as usize) <= rows.start);
            let pieces = self.pieces[first..]
                .iter()
                .take_while(|piece| (piece.first_row as usize) < rows.end);
            for piece in pieces {
                let (segment, first_index) = match piece.rows {
                    PieceRows::Entries {
                        segment,
                        first_index,
                        ..
                    } => (segment as usize, first_index as usize),
                    // 一段项跨过分组时中间夹着组头。
                    PieceRows::Single {
                        slot: ListRowSlot::GroupHeader { .. },
                        ..
                    } => continue,
                    PieceRows::Waiting { .. }
                    | PieceRows::Single {
                        slot: ListRowSlot::DirectoryStatus { .. },
                        ..
                    } => unreachable!("列表不让选不是条目的项"),
                };
                let first_row = piece.first_row as usize;
                let start = rows.start.max(first_row) - first_row + first_index;
                let end = rows.end.min(first_row + piece.len() as usize) - first_row + first_index;
                run(segment, start..end);
            }
        }
    }

    /// 第 `item` 项的条目：问的都是列表认的焦点、选中、要打开要展开的，不会是只给人看的项。
    pub(crate) fn item_entry<'p>(
        &self,
        pane: BrowserPaneView<'p>,
        item: usize,
    ) -> &'p DirectoryEntry {
        let (_, entry) = self
            .entry_at(pane, self.item_row(item))
            .expect("列表不让选、不让打开不是条目的项");
        entry
    }

    pub(crate) fn item_path<'p>(&self, pane: BrowserPaneView<'p>, item: usize) -> &'p Path {
        self.item_entry(pane, item).path()
    }

    /// 第 `item` 项是条目时那个条目；只给人看的项（状态行、传入中的占位）没有：指针停在哪一项上、看得见哪些条目按它认。
    pub(crate) fn entry_shown_at<'p>(
        &self,
        pane: BrowserPaneView<'p>,
        item: usize,
    ) -> Option<&'p DirectoryEntry> {
        self.entry_at(pane, self.item_row(item))
            .map(|(_, entry)| entry)
    }

    /// 展开着、下面排着东西的文件夹：图标网格把它们里面的排到那一行下面。
    pub(crate) fn unfolded(&self) -> &[Unfolded] {
        &self.unfolded
    }

    /// 这几项在行流里从哪儿起、多高（不算表头）：状态机按它算看得见哪几行。
    pub(crate) fn items_span(&self, items: Range<usize>) -> (f32, f32) {
        let top = self.top(self.item_row(items.start));
        match items.is_empty() {
            true => (top, 0.0),
            false => (top, self.bottom(self.item_row(items.end - 1)) - top),
        }
    }
}

/// 接在后面；和上一段连着就并起来。
fn push_run(ranges: &mut Vec<Range<usize>>, run: Range<usize>) {
    match ranges.last_mut() {
        Some(last) if last.end == run.start => last.end = run.end,
        _ => ranges.push(run),
    }
}

/// 列表里一项是谁：换了顺序、展开收起时列表按它认出原来那一行（`tondo_ui::List::order`）。正在传进来的按落地后的
/// 路径认，落地了还是原来那一行。展开文件夹的状态行按那个文件夹认。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ItemKey {
    Entry(PathBuf),
    Status(PathBuf),
}

/// 一份行流连同各段的条目快照：列表的 `order` 只看描述时这一份，不看窗格。
pub(crate) struct ItemKeys {
    layout: Rc<ListRowLayout>,
    listings: Vec<DirectoryEntrySnapshot>,
}

impl ItemKeys {
    pub(crate) fn new(layout: Rc<ListRowLayout>, pane: BrowserPaneView<'_>) -> Self {
        let listings = layout
            .segments
            .iter()
            .map(|segment| {
                layout
                    .segment_entries(pane, segment)
                    .expect("行流和窗格是同一份")
                    .clone()
            })
            .collect();
        Self { layout, listings }
    }

    pub(crate) fn key(&self, item: usize) -> ItemKey {
        let layout = &self.layout;
        let row = layout.item_row(item);
        if let Some((segment, index)) = layout.entry_slot_number(row) {
            return ItemKey::Entry(self.listings[segment][index].path().to_path_buf());
        }
        let piece = layout.piece_of(row).expect("项都在行流里");
        match piece.rows {
            PieceRows::Waiting {
                segment,
                first_rank,
                ..
            } => {
                let rank = first_rank as usize + row - piece.first_row as usize;
                let placeholder = layout.segments[segment as usize].waiting.member(rank);
                ItemKey::Entry(placeholder.target.to_path_buf())
            }
            // 状态行紧跟在它那个文件夹的条目行后面。
            PieceRows::Single {
                slot: ListRowSlot::DirectoryStatus { .. },
                ..
            } => match self.key(item - 1) {
                ItemKey::Entry(directory) => ItemKey::Status(directory),
                ItemKey::Status(_) => unreachable!("状态行前面是它那个文件夹"),
            },
            PieceRows::Single {
                slot: ListRowSlot::GroupHeader { .. },
                ..
            }
            | PieceRows::Entries { .. } => unreachable!("组头不是项，条目行上面认过了"),
        }
    }

    pub(crate) fn position(&self, key: &ItemKey) -> Option<usize> {
        let layout = &self.layout;
        match key {
            ItemKey::Entry(path) => self.entry_item(path),
            ItemKey::Status(directory) => self
                .entry_item(directory)
                .map(|item| item + 1)
                .filter(|item| *item < layout.item_count() && self.key(*item) == *key),
        }
    }

    fn entry_item(&self, path: &Path) -> Option<usize> {
        let layout = &self.layout;
        layout
            .segments
            .iter()
            .zip(&self.listings)
            .filter_map(|(segment, entries)| {
                let listed = layout.row_in_listing(segment, entries, path);
                listed.or_else(|| layout.row_of_waiting(segment, path))
            })
            .min()
            .map(|row| layout.row_item(row))
    }
}

#[cfg(test)]
#[path = "list_row_items_tests.rs"]
mod tests;
