//! 键盘、reveal、"能选的那一串"在网格上的走法。
//!
//! 能交互的格子按面板流从上到下排成若干段（根面板的行段、交互中的展开带里的行段；组头和收起中的
//! 展开带不算）。段只有几个到几十个：按路径直接落到"第几段第几格"，上下左右、翻页、首尾都按行列
//! 算。原来每次把全部格子的几何收集一遍再逐个比路径，10 万项的目录每按一次键几毫秒。

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::path::Path;

use super::interaction_geometry::IconGridEntryGeometry;
use super::{IconGridFlowSegment, IconGridPanelLayout, IconGridRowsLayout};
use crate::icon_grid_geometry::{
    grid_gap, row_height, tile_visual_height, tile_width, ICON_GRID_CONTENT_PADDING,
};
use crate::model::DirectoryEntrySnapshot;

/// 一段能交互的行和它在内容里的位置。
#[derive(Clone, Copy)]
struct Strip<'l, 'a> {
    rows: &'l IconGridRowsLayout<'a>,
    /// 第一行（`rows.start_row`）的顶。
    top: f32,
    left: f32,
}

impl Strip<'_, '_> {
    /// 这段排的格子（段内下标）。
    fn cells(&self) -> Range<usize> {
        let column_count = self.rows.column_count;
        let cell_count = self.rows.cell_count();
        (self.rows.start_row * column_count).min(cell_count)
            ..(self.rows.end_row * column_count).min(cell_count)
    }

    /// 段内第 `row` 行的格子。
    fn row_cells(&self, row: usize) -> Range<usize> {
        let column_count = self.rows.column_count;
        let cells = self.cells();
        (row * column_count).max(cells.start)..((row + 1) * column_count).min(cells.end)
    }

    fn entries_in(&self, cells: Range<usize>) -> usize {
        let start = self.rows.span.start;
        self.rows
            .cells
            .entries_in(start + cells.start..start + cells.end)
    }

    /// 从段内 `start` 起第 `nth` 个条目格。
    fn nth_entry_from(&self, start: usize, nth: usize) -> usize {
        let span_start = self.rows.span.start;
        self.rows.cells.nth_entry_from(span_start + start, nth) - span_start
    }

    fn row_center_y(&self, row: usize, icon_edge: u32) -> f32 {
        self.row_top(row, icon_edge) + tile_visual_height(icon_edge) / 2.0
    }

    fn row_top(&self, row: usize, icon_edge: u32) -> f32 {
        self.top + row.saturating_sub(self.rows.start_row) as f32 * row_height(icon_edge)
    }

    fn center_x(&self, column: usize, icon_edge: u32) -> f32 {
        self.left
            + ICON_GRID_CONTENT_PADDING
            + column as f32 * (tile_width(icon_edge) + grid_gap(icon_edge))
            + tile_width(icon_edge) / 2.0
    }
}

/// 一个条目格：第几段的第几格（段内下标）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Spot {
    strip: usize,
    cell: usize,
}

pub(super) struct GridNavigation<'l, 'a> {
    strips: Vec<Strip<'l, 'a>>,
    icon_edge: u32,
}

impl<'l, 'a> GridNavigation<'l, 'a> {
    pub(super) fn of(root: &'l IconGridPanelLayout<'a>, icon_edge: u32) -> Self {
        let mut strips = Vec::new();
        collect_strips(root, 0.0, 0.0, &mut strips);
        Self { strips, icon_edge }
    }

    /// 这串项的身份：哪些格子、怎么分段、每行几列。两次的下标只在身份相同时才能拿来比。
    pub(super) fn identity(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        for strip in &self.strips {
            (
                std::rc::Rc::as_ptr(&strip.rows.cells) as usize,
                strip.rows.entries.revision(),
                strip.rows.span.clone(),
                strip.rows.start_row,
                strip.rows.end_row,
                strip.rows.column_count,
            )
                .hash(&mut hasher);
        }
        hasher.finish()
    }

    pub(super) fn locate(&self, path: &Path) -> Option<Spot> {
        self.strips
            .iter()
            .enumerate()
            .find_map(|(strip_index, strip)| {
                let entry_index = strip.rows.entries.position(path)?;
                let position = strip.rows.cells.position_of(entry_index)?;
                let cell = position.checked_sub(strip.rows.span.start)?;
                strip.cells().contains(&cell).then_some(Spot {
                    strip: strip_index,
                    cell,
                })
            })
    }

    pub(super) fn geometry(&self, spot: Spot) -> IconGridEntryGeometry<'a> {
        let strip = self.strips[spot.strip];
        let column_count = strip.rows.column_count;
        let (row, column) = (spot.cell / column_count, spot.cell % column_count);
        let top = strip.row_top(row, self.icon_edge);
        IconGridEntryGeometry {
            directory: strip.rows.directory,
            entry: strip
                .rows
                .entry(spot.cell)
                .expect("a spot is always an entry cell"),
            center_x: strip.center_x(column, self.icon_edge),
            center_y: top + tile_visual_height(self.icon_edge) / 2.0,
            top,
            bottom: top + tile_visual_height(self.icon_edge),
        }
    }

    /// 能交互的条目一共几个。
    pub(super) fn len(&self) -> usize {
        self.strips
            .iter()
            .map(|strip| strip.entries_in(strip.cells()))
            .sum()
    }

    /// 从上到下第 `ordinal` 个条目。
    pub(super) fn nth(&self, mut ordinal: usize) -> Option<Spot> {
        for (strip_index, strip) in self.strips.iter().enumerate() {
            let cells = strip.cells();
            let count = strip.entries_in(cells.clone());
            if ordinal < count {
                return Some(Spot {
                    strip: strip_index,
                    cell: strip.nth_entry_from(cells.start, ordinal),
                });
            }
            ordinal -= count;
        }
        None
    }

    /// 这个条目格在哪份条目快照的第几项。
    pub(super) fn entry_of(&self, spot: Spot) -> Option<(&'a DirectoryEntrySnapshot, usize)> {
        let rows = self.strips[spot.strip].rows;
        let entry_index = rows.cells.entry_index(rows.span.start + spot.cell)?;
        Some((rows.entries, entry_index))
    }

    /// `spot` 是从上到下第几个条目。
    pub(super) fn ordinal(&self, spot: Spot) -> usize {
        let before: usize = self.strips[..spot.strip]
            .iter()
            .map(|strip| strip.entries_in(strip.cells()))
            .sum();
        let strip = self.strips[spot.strip];
        before + strip.entries_in(strip.cells().start..spot.cell)
    }

    pub(super) fn first(&self) -> Option<Spot> {
        self.nth(0)
    }

    pub(super) fn last(&self) -> Option<Spot> {
        self.len().checked_sub(1).and_then(|last| self.nth(last))
    }

    /// 前一个 / 后一个条目（跨段）；已经是第一个 / 最后一个时不动。
    pub(super) fn step(&self, spot: Spot, forward: bool) -> Spot {
        let ordinal = self.ordinal(spot);
        let target = if forward {
            ordinal + 1
        } else {
            ordinal.saturating_sub(1)
        };
        self.nth(target).unwrap_or(spot)
    }

    /// 上 / 下一行里离当前列最近的条目；那个方向没有带条目的行时没有。
    pub(super) fn vertical(&self, spot: Spot, down: bool) -> Option<Spot> {
        let (strip, row) = self.rows_from(spot, down).next()?;
        self.nearest_in_row(strip, row, self.geometry(spot).center_x)
    }

    /// 沿纵向走 `distance`（负数往上）后落到的行里离当前列最近的项：一屏之内最远的那一行；
    /// 行比一屏还高时退到紧挨着的那一行。那个方向上已经没有别的行时没有。
    pub(super) fn page(&self, spot: Spot, distance: f32) -> Option<Spot> {
        let current = self.geometry(spot);
        let moving_down = distance > 0.0;
        // 往下时 y 越大越远，往上时 y 越小越远；统一换成“沿移动方向的距离”比较。
        let along = |y: f32| if moving_down { y } else { -y };
        let target_y = current.center_y + distance;
        let mut chosen = None;
        for (strip, row) in self.rows_from(spot, moving_down) {
            let y = self.strips[strip].row_center_y(row, self.icon_edge);
            if along(y) <= along(target_y) {
                chosen = Some((strip, row));
            } else {
                chosen = chosen.or(Some((strip, row)));
                break;
            }
        }
        let (strip, row) = chosen?;
        self.nearest_in_row(strip, row, current.center_x)
    }

    /// 从 `spot` 那一行往下（或往上）依次经过的、有条目的行（段, 段内行号），不含当前行。
    fn rows_from(&self, spot: Spot, down: bool) -> impl Iterator<Item = (usize, usize)> + '_ {
        let current_row = spot.cell / self.strips[spot.strip].rows.column_count;
        let strip_rows = |strip_index: usize| {
            let rows = self.strips[strip_index].rows;
            rows.start_row..rows.end_row
        };
        let forward = (spot.strip..self.strips.len()).flat_map(move |strip| {
            let rows = strip_rows(strip);
            let start = if strip == spot.strip {
                current_row + 1
            } else {
                rows.start
            };
            (start.max(rows.start)..rows.end).map(move |row| (strip, row))
        });
        let backward = (0..=spot.strip).rev().flat_map(move |strip| {
            let rows = strip_rows(strip);
            let end = if strip == spot.strip {
                current_row
            } else {
                rows.end
            };
            (rows.start..end.min(rows.end))
                .rev()
                .map(move |row| (strip, row))
        });
        let rows: Box<dyn Iterator<Item = (usize, usize)>> = if down {
            Box::new(forward)
        } else {
            Box::new(backward)
        };
        rows.filter(move |(strip, row)| {
            let strip = self.strips[*strip];
            strip.entries_in(strip.row_cells(*row)) > 0
        })
    }

    /// 这一行里中心离 `x` 最近的条目（一样近取左边的）。
    fn nearest_in_row(&self, strip_index: usize, row: usize, x: f32) -> Option<Spot> {
        let strip = self.strips[strip_index];
        let column_count = strip.rows.column_count;
        strip
            .row_cells(row)
            .filter(|cell| strip.rows.entry(*cell).is_some())
            .min_by(|left, right| {
                let distance =
                    |cell: usize| (strip.center_x(cell % column_count, self.icon_edge) - x).abs();
                distance(*left).total_cmp(&distance(*right))
            })
            .map(|cell| Spot {
                strip: strip_index,
                cell,
            })
    }
}

fn collect_strips<'l, 'a>(
    panel: &'l IconGridPanelLayout<'a>,
    panel_top: f32,
    panel_left: f32,
    strips: &mut Vec<Strip<'l, 'a>>,
) {
    for segment in &panel.flow {
        match segment {
            IconGridFlowSegment::Rows(rows) => strips.push(Strip {
                rows,
                top: panel_top + rows.top,
                left: panel_left,
            }),
            IconGridFlowSegment::Band(band) if band.interactive => {
                collect_strips(&band.panel, panel_top + band.top, panel_left, strips);
            }
            // 组头条不是格子；收起中的展开带只是动画，都不参与交互。
            IconGridFlowSegment::GroupHeader(_) | IconGridFlowSegment::Band(_) => {}
        }
    }
}
