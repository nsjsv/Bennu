//! 排好的表格：各列先按最宽的那格量，放得下就照这个宽，放不下每列至少留几个字宽、剩下的按各列原来多宽分，格子里的
//! 字折行。表格这一块的字是各格连起来的（[`super::document::Block::shown_text`]），
//! 选、复制按它。

use std::ops::Range;

use tondo::{Color, FontWeight, Painter, Paragraph, Rect};

use super::document::{table_columns, table_rows, InlinePicture, Unit};
use super::insets::{make_room, settle, Inset};
use super::sheet::{shape, Shaper};
use super::styles::{inline_styles, space_keys};
use crate::theme::{Corner, TextSize, Tone};
use crate::units::Align;
use crate::widget::PaintCx;
use crate::widgets::layout::RULE_ALPHA;
use crate::widgets::text::{paint_backgrounds, paint_strikes, SpanStyle};

/// 表格格子里的字离格子边多远（左右、上下）。
pub(super) const CELL_PADDING: (f32, f32) = (10.0, 6.0);
/// 表格放不下时每列至少留几个字宽（正文字号的几倍），剩下的按各列原来的宽分。
const CELL_MIN_EMS: f32 = 4.0;

/// 表格：格子按行排（表头一行在最前），短了的行补空格子。
pub(super) struct Grid {
    cells: Vec<Cell>,
    columns: usize,
    /// 头一行是表头。
    headed: bool,
    /// 每一行的上沿、下沿（相对块的上沿）。
    rows: Vec<(f32, f32)>,
    /// 每一列的左边，最后多一个：右边（相对块的左边）。
    edges: Vec<f32>,
    /// 每格在各格连起来的字里从第几个字节开始。
    starts: Vec<usize>,
}

struct Cell {
    at: (f32, f32),
    paragraph: Paragraph,
    spans: Vec<SpanStyle>,
    insets: Vec<Inset>,
}

fn placed(pictures: &[InlinePicture]) -> impl Iterator<Item = (usize, &InlinePicture)> {
    pictures.iter().map(|picture| (picture.at, picture))
}

impl Grid {
    pub(super) fn lay(
        shaper: &mut Shaper<'_>,
        (align, alignments): (Align, &[Align]),
        header: &[Unit],
        rows: &[Vec<Unit>],
        width: f32,
    ) -> Self {
        let (pad_x, pad_y) = (
            shaper.px(CELL_PADDING.0).round(),
            shaper.px(CELL_PADDING.1).round(),
        );
        let (columns, headed) = (table_columns(header, rows), !header.is_empty());
        type Styled<'a> = (
            &'a str,
            &'a [InlinePicture],
            Vec<SpanStyle>,
            Option<FontWeight>,
        );
        let styled: Vec<Styled<'_>> = table_rows(header, rows)
            .enumerate()
            .flat_map(|(row, cells)| {
                let weight = (headed && row == 0).then_some(FontWeight::Semibold);
                (0..columns).map(move |column| match cells.get(column) {
                    Some(unit) => {
                        let mut spans = inline_styles(&unit.inline, weight);
                        space_keys(&mut spans);
                        let inline = &unit.inline;
                        (inline.text.as_str(), &inline.pictures[..], spans, weight)
                    }
                    None => ("", &[][..], Vec::new(), weight),
                })
            })
            .collect();
        let natural: Vec<f32> = styled
            .iter()
            .map(|(text, pictures, spans, weight)| {
                let (mut spans, wide) = (spans.clone(), f32::INFINITY);
                make_room(shaper, &mut spans, placed(pictures), wide);
                shape(shaper, text, &spans, TextSize::Body, *weight, wide)
                    .width()
                    .ceil()
            })
            .collect();
        let mut widths = vec![0.0_f32; columns];
        for (index, width) in natural.iter().enumerate() {
            widths[index % columns] = widths[index % columns].max(width + 2.0 * pad_x);
        }
        let total: f32 = widths.iter().sum();
        if total > width {
            let least = shaper.font_px(TextSize::Body) * CELL_MIN_EMS + 2.0 * pad_x;
            let floors: Vec<f32> = widths.iter().map(|width| width.min(least)).collect();
            let spare = (width - floors.iter().sum::<f32>()).max(0.0);
            let extra: f32 = widths
                .iter()
                .zip(&floors)
                .map(|(width, floor)| width - floor)
                .sum();
            for (width, floor) in widths.iter_mut().zip(&floors) {
                let share = match extra > 0.0 {
                    true => (*width - floor) / extra * spare,
                    false => 0.0,
                };
                *width = (floor + share).floor();
            }
        }
        let mut edges = Vec::with_capacity(columns + 1);
        edges.push(align.offset(width, widths.iter().sum()).round());
        for width in &widths {
            edges.push(edges.last().copied().unwrap_or(0.0) + width);
        }
        let mut cells = Vec::with_capacity(styled.len());
        let mut row_tops = Vec::new();
        let (mut starts, mut start) = (Vec::with_capacity(styled.len()), 0);
        let mut top = 0.0;
        for row_cells in styled.chunks(columns) {
            let mut laid = Vec::with_capacity(columns);
            for (column, (cell_text, pictures, spans, weight)) in row_cells.iter().enumerate() {
                let inner = widths[column] - 2.0 * pad_x;
                let mut spans = spans.clone();
                let mut insets = make_room(shaper, &mut spans, placed(pictures), inner);
                let mut paragraph =
                    shape(shaper, cell_text, &spans, TextSize::Body, *weight, inner);
                paragraph.hug(shaper.text);
                settle(&mut insets, &paragraph);
                let align = alignments.get(column).copied().unwrap_or_default();
                let x = edges[column] + pad_x + align.offset(inner, paragraph.width()).round();
                starts.push(start);
                // 后面隔着一个制表符或换行。
                start += cell_text.len() + 1;
                laid.push(Cell {
                    at: (x, top + pad_y),
                    paragraph,
                    spans,
                    insets,
                });
            }
            let height = laid.iter().fold(0.0_f32, |tallest, cell| {
                tallest.max(cell.paragraph.height())
            });
            let bottom = (top + height + 2.0 * pad_y).ceil();
            row_tops.push((top, bottom));
            top = bottom;
            cells.extend(laid);
        }
        Grid {
            cells,
            columns,
            headed,
            rows: row_tops,
            edges,
            starts,
        }
    }

    pub(super) fn insets(&self) -> Vec<&Inset> {
        self.cells.iter().flat_map(|cell| &cell.insets).collect()
    }

    /// 每张图：它那一格在各格连起来的字里从第几个字节开始、那一格的字的左上角（相对块的左上角）。
    pub(super) fn placed_insets(&self) -> impl Iterator<Item = (usize, (i32, i32), &Inset)> {
        (self.cells.iter().zip(&self.starts)).flat_map(|(cell, start)| {
            let origin = (cell.at.0.round() as i32, cell.at.1.round() as i32);
            (cell.insets.iter()).map(move |inset| (*start, origin, inset))
        })
    }

    /// 各格连起来的字有多少字节。
    pub(super) fn len(&self) -> usize {
        let last = self.cells.len() - 1;
        self.starts[last] + self.cells[last].paragraph.text().len()
    }

    pub(super) fn height(&self) -> f32 {
        self.rows.last().map_or(0.0, |row| row.1)
    }

    /// 右边（相对块的左边）。
    pub(super) fn width(&self) -> f32 {
        self.edges[self.columns]
    }

    /// 各格连起来的字里第 `at` 个字节在第几行、第几列、格里第几个字节（表头是第 0 行）。
    pub(super) fn cell_of(&self, at: usize) -> (usize, usize, usize) {
        let (cell, inside) = self.index_of(at);
        (cell / self.columns, cell % self.columns, inside)
    }

    /// 第 `row` 行第 `column` 列的格里第 `at` 个字节在各格连起来的字里是第几个。
    pub(super) fn at_of(&self, row: usize, column: usize, at: usize) -> usize {
        let cell = (row * self.columns + column).min(self.cells.len() - 1);
        self.starts[cell] + at.min(self.cells[cell].paragraph.text().len())
    }

    fn index_of(&self, at: usize) -> (usize, usize) {
        let cell = self
            .starts
            .partition_point(|start| *start <= at)
            .saturating_sub(1);
        let len = self.cells[cell].paragraph.text().len();
        (cell, (at - self.starts[cell]).min(len))
    }

    pub(super) fn hit(&self, x: f32, y: f32) -> usize {
        let row = self
            .rows
            .partition_point(|(_, bottom)| *bottom <= y)
            .min(self.rows.len() - 1);
        let column = self
            .edges
            .partition_point(|edge| *edge <= x)
            .saturating_sub(1)
            .min(self.columns - 1);
        let index = row * self.columns + column;
        let cell = &self.cells[index];
        let inside = (y - cell.at.1).clamp(0.0, (cell.paragraph.height() - 1.0).max(0.0));
        self.starts[index] + cell.paragraph.hit(x - cell.at.0, inside)
    }

    /// 光标放在第 `at` 个字节时那一道竖线：左、上（相对块的左上角）、高。
    pub(super) fn caret(&self, at: usize) -> (f32, f32, f32) {
        let (cell, inside) = self.index_of(at);
        let cell = &self.cells[cell];
        let caret = cell.paragraph.caret(inside);
        (cell.at.0 + caret.x, cell.at.1 + caret.top, caret.height)
    }

    pub(super) fn word_at(&self, at: usize) -> Range<usize> {
        let (cell, inside) = self.index_of(at);
        let word = self.cells[cell].paragraph.word_at(inside);
        let start = self.starts[cell];
        start + word.start..start + word.end
    }

    /// 第 `at` 个字节所在的那一格。
    pub(super) fn cell_range(&self, at: usize) -> Range<usize> {
        let (cell, _) = self.index_of(at);
        let start = self.starts[cell];
        start..start + self.cells[cell].paragraph.text().len()
    }

    /// 从多高到多高（相对块的上沿）之间的几行格子是各格连起来的字里哪几个字节。
    pub(super) fn letters_in(&self, heights: Range<f32>) -> Range<usize> {
        let first = self.rows.partition_point(|row| row.1 <= heights.start);
        let next = self.rows.partition_point(|row| row.0 < heights.end);
        let start = |row: usize| {
            let start = self.starts.get(row * self.columns).copied();
            start.unwrap_or_else(|| self.len())
        };
        start(first)..start(next)
    }

    pub(super) fn rows_of(&self, range: Range<usize>, top: i32) -> Vec<Rect> {
        let mut rows = Vec::new();
        for index in self.index_of(range.start).0..self.index_of(range.end).0 + 1 {
            let (cell, start) = (&self.cells[index], self.starts[index]);
            let end = start + cell.paragraph.text().len();
            let (from, to) = (range.start.max(start), range.end.min(end));
            if from >= to {
                continue;
            }
            let at = (cell.at.0.round() as i32, top + cell.at.1.round() as i32);
            rows.extend(
                cell.paragraph
                    .spans(from - start..to - start)
                    .into_iter()
                    .map(|rect| rect.translate(at.0, at.1)),
            );
        }
        rows
    }

    /// 表头的底、行间的线、行内代码的底，按 `alpha` 淡（编辑器里换样子时淡入）。
    pub(super) fn paint_under(
        &self,
        painter: &mut Painter,
        cx: &mut PaintCx<'_>,
        at: (i32, i32),
        alpha: f32,
    ) {
        let palette = &cx.theme.palette;
        let faded = |color: Color| color.with_alpha(color.a * alpha);
        let left = at.0 + self.edges[0].round() as i32;
        let right = at.0 + self.width().round() as i32;
        if let (Some(&(top, bottom)), true) = (self.rows.first(), self.headed) {
            let head = Rect::from_edges(
                left,
                at.1 + top.round() as i32,
                right,
                at.1 + bottom.round() as i32,
            );
            let radius = cx
                .px(cx.theme.radius.of(Corner::Inner))
                .min(head.height as f32 / 2.0);
            painter.fill_rounded_rect(head, radius, faded(palette.raised));
        }
        // 行与行之间一道线（表头下面、最后一行下面不画）。
        let thickness = cx.px(1.0).round().max(1.0) as i32;
        let line = palette.outline.faded(RULE_ALPHA * alpha);
        let body = &self.rows[usize::from(self.headed)..];
        for (_, bottom) in body.iter().rev().skip(1) {
            let y = at.1 + bottom.round() as i32 - thickness / 2;
            painter.fill_rect(Rect::from_edges(left, y, right, y + thickness), line);
        }
        for cell in &self.cells {
            let origin = (
                at.0 + cell.at.0.round() as i32,
                at.1 + cell.at.1.round() as i32,
            );
            paint_backgrounds(painter, cx, &cell.spans, alpha, |range| {
                cell.paragraph
                    .spans(range)
                    .into_iter()
                    .map(|rect| rect.translate(origin.0, origin.1))
                    .collect()
            });
        }
    }

    /// 各格的字，按 `alpha` 淡。
    pub(super) fn paint_text(
        &self,
        painter: &mut Painter,
        cx: &mut PaintCx<'_>,
        at: (i32, i32),
        alpha: f32,
    ) {
        let palette = &cx.theme.palette;
        let faded = |color: Color| color.with_alpha(color.a * alpha);
        for cell in &self.cells {
            let origin = (
                at.0 + cell.at.0.round() as i32,
                at.1 + cell.at.1.round() as i32,
            );
            let colors: Vec<Color> = match cell.spans.is_empty() {
                true => vec![faded(palette.text)],
                false => cell
                    .spans
                    .iter()
                    .map(|span| faded(palette.tone(span.tone.unwrap_or(Tone::Text))))
                    .collect(),
            };
            cell.paragraph.draw_spans(painter, cx.text, origin, &colors);
            paint_strikes(painter, cx, &cell.spans, &colors, |range| {
                cell.paragraph
                    .spans(range)
                    .into_iter()
                    .map(|rect| rect.translate(origin.0, origin.1))
                    .collect()
            });
        }
    }
}
