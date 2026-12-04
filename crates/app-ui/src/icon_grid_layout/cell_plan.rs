//! 图标网格排好的格子：传输占位按排序合入、根面板分组之后的顺序。格子只记下标，不借用条目，
//! 帧之间留得住；输入的指纹没变就用上次排好的（与列表行流同一做法，见 `list_rows`）。
//! 每帧只按格子数排几何（行段、展开带、组头），不再从全部条目重建格子数组。

use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::root_group_plan::{grouped_root_cells, IconGridRowsPlan};
use super::{ExpandedTransferPlaceholderIndex, IconGridPanelStatus};
use crate::model::{DirectoryEntrySnapshot, ExpandedDirectory, ExpandedDirectoryStatus};
use crate::root_groups::RootGroupsCache;
use crate::transfer_placeholder_view::root_grouping::RootGrouping;
use crate::transfer_placeholders::{
    merge_entries_with_placeholders, IncomingPlaceholders, MergedChunk, MergedTransferItems,
    PlaceholderPlacement, TransferPlaceholder, TransferSortOptions,
};

/// 一段格子：下标相连的一串条目，或一个传输占位（面板占位表里的下标）。
#[derive(Debug, Clone, Copy)]
enum CellPieceKind {
    Entries { first_index: u32, count: u32 },
    Placeholder(u32),
}

#[derive(Debug, Clone, Copy)]
struct CellPiece {
    /// 这段之前有几个格子。
    first_cell: u32,
    kind: CellPieceKind,
}

impl CellPiece {
    fn len(&self) -> u32 {
        match self.kind {
            CellPieceKind::Entries { count, .. } => count,
            CellPieceKind::Placeholder(_) => 1,
        }
    }
}

/// 一个面板排好的格子。下标相连的条目格记成一段，不逐格记：没有占位、不分组时整个目录只有一段，
/// 重排和条目数无关。占位和同名传输装饰放旁表。
#[derive(Debug, Default)]
pub(crate) struct IconGridCells {
    pieces: Vec<CellPiece>,
    placeholders: Vec<TransferPlaceholder>,
    /// （条目下标, 同名传输占位）按下标排好。
    decorations: Vec<(u32, TransferPlaceholder)>,
    /// （起始下标, 段号）按下标排好：条目下标 → 格子位置（展开锚点、键盘、reveal）在这里二分。分组的
    /// 根面板按分好的顺序记（见 `order`），这里的"下标"是在那个顺序里的位置。
    pieces_by_index: Vec<(u32, u32)>,
    /// 分组的根面板：条目按分好组的顺序（第几位是哪个下标）和反过来（下标在第几位）。
    order: Option<(Rc<[u32]>, Rc<[u32]>)>,
    /// 占位格的位置（从小到大）。占位很少：数一截格子里有几个条目、第几个条目在哪格都不用逐格看。
    placeholder_cells: Vec<u32>,
}

/// 格子里画什么：条目或传输占位。
#[derive(Debug, Clone, Copy)]
pub(crate) enum IconGridCellContent<'a> {
    /// 条目在所属目录条目里的下标（展开锚点以它为键），和同名传输占位（图标上叠进度环）。
    Entry {
        entry_index: usize,
        transfer: Option<&'a TransferPlaceholder>,
    },
    Placeholder(&'a TransferPlaceholder),
}

impl IconGridCells {
    /// 一个目录的合并流按块排（不分组的根面板、展开的子面板）。
    pub(super) fn from_merged(merged: &MergedTransferItems<'_>) -> Self {
        let mut cells = Self::default();
        for chunk in merged.chunks() {
            match chunk {
                MergedChunk::Entries(indices) => cells.push_entries(indices),
                MergedChunk::Decorated { index, transfer } => {
                    cells.decorations.push((index as u32, transfer));
                    cells.push_entries(index..index + 1);
                }
                MergedChunk::Placeholder(placeholder) => cells.push_placeholder(placeholder),
            }
        }
        cells.finish();
        cells
    }

    /// 分组的根面板：之后放的条目段给的是 `order` 里的位置。
    pub(super) fn ordered(order: Rc<[u32]>, positions: Rc<[u32]>) -> Self {
        Self {
            order: Some((order, positions)),
            ..Self::default()
        }
    }

    /// 挂在同名条目上的传输占位（按条目下标）。
    pub(super) fn decorate(&mut self, decorations: &[(usize, TransferPlaceholder)]) {
        self.decorations.extend(
            decorations
                .iter()
                .map(|(index, transfer)| (*index as u32, transfer.clone())),
        );
    }

    /// 一串条目（下标，或分组时在分好的顺序里的位置）。
    pub(super) fn push_entries(&mut self, indices: Range<usize>) {
        if indices.is_empty() {
            return;
        }
        let count = indices.len() as u32;
        if let Some(CellPiece {
            kind:
                CellPieceKind::Entries {
                    first_index,
                    count: last_count,
                },
            ..
        }) = self.pieces.last_mut()
        {
            if (*first_index + *last_count) as usize == indices.start {
                *last_count += count;
                return;
            }
        }
        self.pieces_by_index
            .push((indices.start as u32, self.pieces.len() as u32));
        self.push_piece(CellPieceKind::Entries {
            first_index: indices.start as u32,
            count,
        });
    }

    pub(super) fn push_placeholder(&mut self, placeholder: TransferPlaceholder) {
        self.placeholders.push(placeholder);
        self.placeholder_cells.push(self.len() as u32);
        self.push_piece(CellPieceKind::Placeholder(
            (self.placeholders.len() - 1) as u32,
        ));
    }

    fn push_piece(&mut self, kind: CellPieceKind) {
        let first_cell = self.len() as u32;
        self.pieces.push(CellPiece { first_cell, kind });
    }

    /// 排完：装饰、按下标找格子的表排好（分组会打乱下标顺序）。
    pub(super) fn finish(&mut self) {
        self.decorations
            .sort_by_key(|(entry_index, _)| *entry_index);
        self.pieces_by_index.sort_unstable();
    }

    pub(crate) fn len(&self) -> usize {
        self.pieces
            .last()
            .map_or(0, |last| (last.first_cell + last.len()) as usize)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.pieces.is_empty()
    }

    fn piece_of(&self, position: usize) -> Option<&CellPiece> {
        let found = self
            .pieces
            .partition_point(|piece| piece.first_cell as usize <= position);
        let piece = self.pieces.get(found.checked_sub(1)?)?;
        (position < (piece.first_cell + piece.len()) as usize).then_some(piece)
    }

    /// 第 `position` 个格子。
    pub(crate) fn content(&self, position: usize) -> Option<IconGridCellContent<'_>> {
        let piece = self.piece_of(position)?;
        Some(match piece.kind {
            CellPieceKind::Entries { first_index, .. } => {
                let entry_index = self
                    .index_at(first_index as usize + position - piece.first_cell as usize)?
                    as u32;
                IconGridCellContent::Entry {
                    entry_index: entry_index as usize,
                    transfer: self
                        .decorations
                        .binary_search_by_key(&entry_index, |(decorated, _)| *decorated)
                        .ok()
                        .map(|found| &self.decorations[found].1),
                }
            }
            CellPieceKind::Placeholder(placeholder) => {
                IconGridCellContent::Placeholder(&self.placeholders[placeholder as usize])
            }
        })
    }

    /// 第 `position` 个格子的条目下标；占位格没有。
    pub(crate) fn entry_index(&self, position: usize) -> Option<usize> {
        let piece = self.piece_of(position)?;
        match piece.kind {
            CellPieceKind::Entries { first_index, .. } => {
                self.index_at(first_index as usize + position - piece.first_cell as usize)
            }
            CellPieceKind::Placeholder(_) => None,
        }
    }

    /// 条目段里的第 `slot` 个（分组时是分好的顺序里的位置）是哪个条目下标。
    fn index_at(&self, slot: usize) -> Option<usize> {
        match &self.order {
            Some((order, _)) => order.get(slot).map(|index| *index as usize),
            None => Some(slot),
        }
    }

    /// `cells` 这一截里的条目格数（占位格不算）。
    pub(crate) fn entries_in(&self, cells: Range<usize>) -> usize {
        let placeholders_before = |position: usize| {
            self.placeholder_cells
                .partition_point(|placeholder| (*placeholder as usize) < position)
        };
        cells.len() - (placeholders_before(cells.end) - placeholders_before(cells.start))
    }

    /// 从 `start` 起第 `nth` 个条目格（从 0 数）的位置。
    pub(crate) fn nth_entry_from(&self, start: usize, nth: usize) -> usize {
        let mut position = start + nth;
        let first = self
            .placeholder_cells
            .partition_point(|placeholder| (*placeholder as usize) < start);
        for placeholder in &self.placeholder_cells[first..] {
            if *placeholder as usize > position {
                break;
            }
            position += 1;
        }
        position
    }

    /// 条目下标 → 格子位置。
    pub(crate) fn position_of(&self, entry_index: usize) -> Option<usize> {
        let index = match &self.order {
            Some((_, positions)) => *positions.get(entry_index)?,
            None => u32::try_from(entry_index).ok()?,
        };
        let found = self
            .pieces_by_index
            .partition_point(|(first_index, _)| *first_index <= index);
        let (first_index, piece) = *self.pieces_by_index.get(found.checked_sub(1)?)?;
        let piece = &self.pieces[piece as usize];
        let offset = index - first_index;
        (offset < piece.len()).then(|| (piece.first_cell + offset) as usize)
    }
}

/// 一段格子（根面板分组时每组是一截）在 `IconGridCells` 里的范围。
pub(crate) type IconGridCellSpan = Range<usize>;

/// 排好的根面板与展开子面板的格子。
#[derive(Debug)]
pub(crate) struct IconGridCellPlan {
    fingerprint: u64,
    pub(super) root: Rc<IconGridCells>,
    pub(super) root_rows: IconGridRowsPlan,
    pub(super) root_status: IconGridPanelStatus,
    /// 显示中的展开目录 → 它的格子和状态。
    pub(super) children: HashMap<PathBuf, (Rc<IconGridCells>, IconGridPanelStatus)>,
}

/// 窗格上次排好的格子。
pub(crate) type IconGridCellCache = RefCell<Option<Rc<IconGridCellPlan>>>;

/// 排格子读的全部输入（指纹另外要根层条目快照的版本号，见 `icon_grid_cell_plan`）。
pub(crate) struct IconGridCellInputs<'a> {
    pub(crate) root: &'a DirectoryEntrySnapshot,
    pub(crate) root_incoming: IncomingPlaceholders<'a>,
    pub(crate) root_sort: TransferSortOptions,
    pub(crate) grouping: Option<&'a RootGrouping>,
    /// 根层条目的分组键（分组时按它分；还没算好时先不分）。
    pub(crate) root_groups: &'a RootGroupsCache,
    /// 显示中的展开目录。
    pub(crate) children: Vec<(&'a Path, &'a ExpandedDirectory)>,
    /// 显示中的展开目录正在传入的条目和该目录的排序；没有的目录不在表里。
    pub(crate) expanded_incoming: Vec<(&'a Path, IncomingPlaceholders<'a>, TransferSortOptions)>,
}

impl IconGridCellInputs<'_> {
    /// 占位只在重排时派生。
    fn build(&self, fingerprint: u64) -> IconGridCellPlan {
        let expanded = self
            .expanded_incoming
            .iter()
            .map(|(path, incoming, sort)| (path.to_path_buf(), (incoming.placeholders(), *sort)))
            .collect();
        self.lay_out(fingerprint, &self.root_incoming.placeholders(), &expanded)
    }

    pub(crate) fn lay_out(
        &self,
        fingerprint: u64,
        root_placeholders: &[TransferPlaceholder],
        expanded_placeholders: &ExpandedTransferPlaceholderIndex,
    ) -> IconGridCellPlan {
        let (root, root_rows) = self.root_cells(root_placeholders);
        // 分组开启时根单元格只含置顶目录,文件组也可能非空——两者皆空才算空态。
        let root_status = if root.is_empty() {
            IconGridPanelStatus::Empty
        } else {
            IconGridPanelStatus::Loaded
        };
        let children = self
            .children
            .iter()
            .map(|(path, directory)| {
                (
                    path.to_path_buf(),
                    self.child_cells(expanded_placeholders, path, directory),
                )
            })
            .collect();
        IconGridCellPlan {
            fingerprint,
            root: Rc::new(root),
            root_rows,
            root_status,
            children,
        }
    }

    /// 根面板的格子：分组开启、分组键算好了按组分（文件夹置顶，每组一截）；否则照合并流平铺。
    fn root_cells(
        &self,
        root_placeholders: &[TransferPlaceholder],
    ) -> (IconGridCells, IconGridRowsPlan) {
        let grouped = self.grouping.and_then(|grouping| {
            let keys = self.root_groups.keys_for(self.root)?;
            let placement = PlaceholderPlacement::new(self.root, root_placeholders, self.root_sort);
            let grouped = keys.partition(&placement, grouping.direction, grouping.language);
            Some((grouped, placement))
        });
        match grouped {
            Some((grouped, placement)) => grouped_root_cells(&grouped, &placement),
            None => {
                let merged =
                    merge_entries_with_placeholders(self.root, root_placeholders, self.root_sort);
                (IconGridCells::from_merged(&merged), IconGridRowsPlan::Full)
            }
        }
    }

    /// 展开子面板与根面板同一规则:目标为该目录的传入占位按该目录的排序合入;
    /// 空目录但有占位时按有内容渲染,顶掉空态。刷新中照常显示旧条目。
    fn child_cells(
        &self,
        expanded_placeholders: &ExpandedTransferPlaceholderIndex,
        path: &Path,
        directory: &ExpandedDirectory,
    ) -> (Rc<IconGridCells>, IconGridPanelStatus) {
        match directory.status {
            ExpandedDirectoryStatus::Loading => (Rc::default(), IconGridPanelStatus::Loading),
            ExpandedDirectoryStatus::Error | ExpandedDirectoryStatus::AccessDenied => {
                (Rc::default(), IconGridPanelStatus::Error)
            }
            ExpandedDirectoryStatus::Loaded | ExpandedDirectoryStatus::Refreshing => {
                let (placeholders, sort) = expanded_placeholders
                    .get(path)
                    .map(|(placeholders, sort)| (placeholders.as_slice(), *sort))
                    .unwrap_or((&[], self.root_sort));
                let merged =
                    merge_entries_with_placeholders(&directory.entries, placeholders, sort);
                let cells = IconGridCells::from_merged(&merged);
                let status = if cells.is_empty() {
                    IconGridPanelStatus::Empty
                } else {
                    IconGridPanelStatus::Loaded
                };
                (Rc::new(cells), status)
            }
        }
    }

    /// 先解构：加了输入没算进指纹，编译不过。条目只算版本号；文件信息补上时快照不变，
    /// 只有分组读它或要插占位（按大小、修改时间比位置）时才算进去。
    fn fingerprint(&self, root_revision: u64, entry_metadata_revision: u64) -> u64 {
        let Self {
            root,
            root_incoming,
            root_sort,
            grouping,
            root_groups,
            children,
            expanded_incoming,
        } = self;
        let mut hasher = DefaultHasher::new();
        // 分组键补到文件信息、跟着编辑改都会换号。
        let group_keys =
            grouping.and_then(|_| root_groups.keys_for(root).map(|keys| keys.version()));
        // 占位只看修订号：内容变了它就变。
        (
            root_revision,
            root_sort,
            grouping,
            group_keys,
            root_incoming.revision(),
        )
            .hash(&mut hasher);
        let reads_entry_metadata = !root_incoming.is_empty() || !expanded_incoming.is_empty();
        reads_entry_metadata
            .then_some(entry_metadata_revision)
            .hash(&mut hasher);
        // 两张表都按项相加，与遍历顺序无关。
        hasher.write_u64(unordered(children.iter().map(|(path, directory)| {
            let mut hasher = DefaultHasher::new();
            (
                path,
                directory.entries.revision(),
                std::mem::discriminant(&directory.status),
            )
                .hash(&mut hasher);
            hasher.finish()
        })));
        hasher.write_u64(unordered(expanded_incoming.iter().map(
            |(path, incoming, sort)| {
                let mut hasher = DefaultHasher::new();
                (path, incoming.revision(), sort).hash(&mut hasher);
                hasher.finish()
            },
        )));
        hasher.finish()
    }
}

/// 窗格排好的格子：输入没变就是上次那份。
pub(crate) fn icon_grid_cell_plan(
    cache: &IconGridCellCache,
    inputs: &IconGridCellInputs<'_>,
    root_revision: u64,
    entry_metadata_revision: u64,
) -> Rc<IconGridCellPlan> {
    let fingerprint = inputs.fingerprint(root_revision, entry_metadata_revision);
    let mut cached = cache.borrow_mut();
    if let Some(plan) = cached
        .as_ref()
        .filter(|plan| plan.fingerprint == fingerprint)
    {
        return Rc::clone(plan);
    }
    let plan = Rc::new(inputs.build(fingerprint));
    *cached = Some(Rc::clone(&plan));
    plan
}

fn unordered(hashes: impl Iterator<Item = u64>) -> u64 {
    hashes.fold(0, u64::wrapping_add)
}
