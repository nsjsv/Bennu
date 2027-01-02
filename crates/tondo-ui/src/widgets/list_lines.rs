//! 列表、网格一行行排在哪：分了组时每组前面一行组名，组里的格子另起一行，行不再都一样高；没分组
//! 就是一组、没有组名那一行。网格里展开着的文件夹（[`super::weave`]）里面的也另起一行，上下空出一点垫底。按段记好从
//! 第几个条目、第几行、多高起，查第几个条目、第几行、哪一段看得见都是在段里二分，O(log 段数)，和条目数无关。长度都是
//! 逻辑像素。照片墙一段里的各行高矮、各项宽窄都不一样，在哪另问 [`super::shelves`]。

use std::ops::Range;
use std::rc::Rc;

use super::shelves::Shelves;
use super::weave::Strand;

/// 展开的那一段上面空多少（垫的底、指着文件夹的小尖都在里面）、下面空多少。
pub(super) const LEAD: f64 = 14.0;
pub(super) const TRAIL: f64 = 12.0;

#[derive(Clone)]
pub(super) struct Lines {
    columns: usize,
    /// 照片墙的各行；别的是一样大的格子。
    shelves: Option<Rc<Shelves>>,
    /// 格子那一行多高、组名那一行多高。
    row: f64,
    title: f64,
    spans: Vec<Span>,
    /// 各组从第几段起；没分组是空的。
    groups: Vec<usize>,
    bands: Vec<Band>,
    height: f64,
}

/// 组名写在哪。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Heading {
    /// 自己占一行，这么高。
    Line(f64),
    /// 写在各行旁边（[`super::course::Course::Columns`]），组和组之间空这么多。
    Beside(f64),
}

/// 连着的几行，中间没隔着别的：第一个条目、几个、排成几行，第一行（有组名的是组名那一行）是第几行、上边在哪。照片墙的第一行
/// 格子是 [`Shelves`] 里的第 `shelf` 行。
#[derive(Clone, Copy, Debug, PartialEq)]
struct Span {
    first: usize,
    count: usize,
    rows: usize,
    shelf: usize,
    line: usize,
    top: f64,
    titled: bool,
}

/// 一项占的那一格：上下边（逻辑像素）；左右边，一样大的格子按第几列算，照片墙按物理像素算（一列多宽见
/// [`super::List::layout`] 里的 `cell`）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Slot {
    pub(super) top: f64,
    pub(super) bottom: f64,
    pub(super) left: f64,
    pub(super) right: f64,
}

/// 展开着的文件夹里面占的那一段（连上下空的）：在哪一段里面、从多高到多高。
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Band {
    pub(super) strand: Strand,
    pub(super) within: Option<usize>,
    pub(super) top: f64,
    pub(super) bottom: f64,
}

impl Lines {
    /// `sizes` 是各组几个条目（空的是没分组，`count` 个条目一组），`strands` 是展开着的，按先后。
    pub(super) fn new(
        sizes: &[usize],
        count: usize,
        columns: usize,
        row: f64,
        heading: Heading,
        strands: &[Strand],
    ) -> Self {
        Self::laid(sizes, count, (columns, row), heading, strands, None)
    }

    /// 照片墙：各行由 `shelves` 排好了，一行大约 `row` 高。
    pub(super) fn shelved(
        sizes: &[usize],
        count: usize,
        row: f64,
        heading: Heading,
        shelves: Rc<Shelves>,
    ) -> Self {
        Self::laid(sizes, count, (1, row), heading, &[], Some(shelves))
    }

    fn laid(
        sizes: &[usize],
        count: usize,
        (columns, row): (usize, f64),
        heading: Heading,
        strands: &[Strand],
        shelves: Option<Rc<Shelves>>,
    ) -> Self {
        let grouped = !sizes.is_empty();
        let whole = [count];
        let sizes = if grouped { sizes } else { &whole };
        let (title, apart) = match heading {
            Heading::Line(title) => (title, 0.0),
            Heading::Beside(apart) => (0.0, apart),
        };
        let mut lines = Self {
            columns,
            shelves,
            row,
            title,
            spans: Vec::with_capacity(sizes.len() + 2 * strands.len()),
            groups: Vec::new(),
            bands: Vec::with_capacity(strands.len()),
            height: 0.0,
        };
        // 还没排完的那几段，外面的在前面。
        let mut open: Vec<usize> = Vec::new();
        let (mut at, mut line) = (0, 0);
        for (group, count) in sizes.iter().enumerate() {
            let end = at + count;
            let mut titled = grouped && matches!(heading, Heading::Line(_));
            if grouped {
                if !lines.groups.is_empty() {
                    lines.height += apart;
                }
                lines.groups.push(lines.spans.len());
            }
            loop {
                if let Some(strand) = strands.get(lines.bands.len()) {
                    if strand.slots.start == at {
                        lines.bands.push(Band {
                            strand: strand.clone(),
                            within: open.last().copied(),
                            top: lines.height,
                            bottom: lines.height,
                        });
                        open.push(lines.bands.len() - 1);
                        lines.height += LEAD;
                    }
                }
                let next = strands
                    .get(lines.bands.len())
                    .map_or(end, |strand| strand.slots.start);
                let last = open
                    .last()
                    .map_or(end, |band| lines.bands[*band].strand.slots.end);
                let stop = end.min(next).min(last);
                let count = stop - at;
                let shelves = lines.shelves.as_ref().map(|shelves| shelves.rows(group));
                let span = Span {
                    first: at,
                    count,
                    rows: shelves
                        .as_ref()
                        .map_or(count.div_ceil(columns), |rows| rows.len()),
                    shelf: shelves.map_or(0, |rows| rows.start),
                    line,
                    top: lines.height,
                    titled,
                };
                lines.spans.push(span);
                line += Self::line_count_of(&span);
                lines.height = lines.end(&span);
                (at, titled) = (stop, false);
                while let Some(band) = open
                    .last()
                    .copied()
                    .filter(|band| lines.bands[*band].strand.slots.end == at)
                {
                    lines.height += TRAIL;
                    lines.bands[band].bottom = lines.height;
                    open.pop();
                }
                if at == end {
                    break;
                }
            }
        }
        lines
    }

    pub(super) fn bands(&self) -> &[Band] {
        &self.bands
    }

    /// 第 `item` 格在里面的是第几段，从最里面的往外。
    pub(super) fn bands_around(&self, item: usize) -> impl Iterator<Item = usize> + '_ {
        let innermost = self
            .bands
            .iter()
            .rposition(|band| band.strand.slots.contains(&item));
        std::iter::successors(innermost, |band| self.bands[*band].within)
    }

    /// 高度 `y` 在哪一段展开的里（最里面的那一段，上下空的也算）。
    pub(super) fn band_at(&self, y: f64) -> Option<&Band> {
        self.bands
            .iter()
            .rfind(|band| (band.top..band.bottom).contains(&y))
    }

    pub(super) fn row_height(&self) -> f64 {
        self.row
    }

    pub(super) fn columns(&self) -> usize {
        self.columns
    }

    pub(super) fn shelves(&self) -> Option<&Rc<Shelves>> {
        self.shelves.as_ref()
    }

    fn line_count_of(span: &Span) -> usize {
        usize::from(span.titled) + span.rows
    }

    /// 段里格子从哪儿起。
    fn items_top(&self, span: &Span) -> f64 {
        span.top + if span.titled { self.title } else { 0.0 }
    }

    /// 段里第一行格子是第几行。
    fn items_line(&self, span: &Span) -> usize {
        span.line + usize::from(span.titled)
    }

    fn end(&self, span: &Span) -> f64 {
        self.items_top(span)
            + match &self.shelves {
                None => span.rows as f64 * self.row,
                Some(_) if span.rows == 0 => 0.0,
                Some(shelves) => shelves.row_span(span.shelf + span.rows - 1).1,
            }
    }

    pub(super) fn height(&self) -> f64 {
        self.height
    }

    pub(super) fn line_count(&self) -> usize {
        self.spans
            .last()
            .map_or(0, |span| span.line + Self::line_count_of(span))
    }

    fn span_of_item(&self, item: usize) -> usize {
        self.spans
            .partition_point(|span| span.first <= item)
            .saturating_sub(1)
    }

    fn span_of_line(&self, line: usize) -> usize {
        self.spans
            .partition_point(|span| span.line <= line)
            .saturating_sub(1)
    }

    /// 两个条目在不在一段里（选中的底色只在一段里连起来）。
    pub(super) fn same_span(&self, a: usize, b: usize) -> bool {
        self.span_of_item(a) == self.span_of_item(b)
    }

    /// 第 `item` 个条目：所在那一行的上边、第几行（整个列表里数）、第几列。
    pub(super) fn place(&self, item: usize) -> (f64, usize, usize) {
        let span = &self.spans[self.span_of_item(item)];
        if let Some(shelves) = &self.shelves {
            let row = shelves.row_of(item);
            return (
                self.items_top(span) + shelves.row_span(row).0,
                self.items_line(span) + row - span.shelf,
                item - shelves.row_items(row).start,
            );
        }
        let local = item - span.first;
        let (row, column) = (local / self.columns, local % self.columns);
        (
            self.items_top(span) + row as f64 * self.row,
            self.items_line(span) + row,
            column,
        )
    }

    /// 第 `item` 个条目占的那一格。
    pub(super) fn slot(&self, item: usize) -> Slot {
        let (top, line, column) = self.place(item);
        let (bottom, left, right) = match &self.shelves {
            None => (top + self.row, column as f64, column as f64 + 1.0),
            Some(shelves) => {
                let (left, right) = shelves.across(item);
                (self.line_span(line).1, left, right)
            }
        };
        Slot {
            top,
            bottom,
            left,
            right,
        }
    }

    /// 第 `line` 行的上下边。
    pub(super) fn line_span(&self, line: usize) -> (f64, f64) {
        let span = &self.spans[self.span_of_line(line)];
        if line < self.items_line(span) {
            return (span.top, span.top + self.title);
        }
        if let Some(shelves) = &self.shelves {
            let (top, bottom) = shelves.row_span(span.shelf + line - self.items_line(span));
            let above = self.items_top(span);
            return (above + top, above + bottom);
        }
        let top = self.items_top(span) + (line - self.items_line(span)) as f64 * self.row;
        (top, top + self.row)
    }

    /// 第 `line` 行里的条目（组名那一行没有，给一个落在那组开头的空区间）。
    pub(super) fn line_items(&self, line: usize) -> Range<usize> {
        let span = &self.spans[self.span_of_line(line)];
        if line < self.items_line(span) {
            return span.first..span.first;
        }
        if let Some(shelves) = &self.shelves {
            return shelves.row_items(span.shelf + line - self.items_line(span));
        }
        let start = span.first + (line - self.items_line(span)) * self.columns;
        start..(start + self.columns).min(span.first + span.count)
    }

    /// 高度 `y` 落在第几行（在两段中间空着的、最后一行下面的算上面那一行）。
    fn line_at(&self, y: f64) -> usize {
        let span = self
            .spans
            .partition_point(|span| span.top <= y)
            .saturating_sub(1);
        let span = &self.spans[span];
        let below_title = y - self.items_top(span);
        if below_title < 0.0 {
            return span.line;
        }
        let row = match &self.shelves {
            None => ((below_title / self.row).floor() as usize).min(span.rows.saturating_sub(1)),
            Some(_) if span.rows == 0 => 0,
            Some(shelves) => {
                shelves.row_at(span.shelf..span.shelf + span.rows, below_title) - span.shelf
            }
        };
        self.items_line(span) + row
    }

    /// 从 `y` 往下数，头一个行的下边。
    pub(super) fn row_end_below(&self, y: f64) -> f64 {
        self.line_span(self.line_at(y)).1
    }

    /// 和 `top..bottom` 有重叠的那几行。
    pub(super) fn lines_between(&self, top: f64, bottom: f64) -> Range<usize> {
        let count = self.line_count();
        if count == 0 || bottom <= top || top >= self.height() {
            return 0..0;
        }
        self.line_at(top.max(0.0))..(self.line_at(bottom - 1e-6) + 1).min(count)
    }

    /// 这几行里的条目。
    pub(super) fn items_in(&self, lines: &Range<usize>) -> Range<usize> {
        if lines.is_empty() {
            return 0..0;
        }
        self.line_items(lines.start).start..self.line_items(lines.end - 1).end
    }

    /// 这几行里有组名那一行（组名写在旁边的是头一行）的组。
    pub(super) fn titles_in(&self, lines: &Range<usize>) -> Range<usize> {
        let before = |line: usize| {
            self.groups
                .partition_point(|span| self.spans[*span].line < line)
        };
        before(lines.start)..before(lines.end)
    }

    /// 第 `group` 组从哪儿起：组名那一行的上边。
    pub(super) fn title_top(&self, group: usize) -> f64 {
        self.spans[self.groups[group]].top
    }

    /// 和 `top..bottom` 有重叠的每一段：段里格子的上边、第一个条目、几个。拉框按它算框住的格子。
    pub(super) fn spans_between(&self, top: f64, bottom: f64) -> Vec<(f64, usize, usize)> {
        self.spans
            .iter()
            .filter(|span| span.count > 0 && self.items_top(span) < bottom && self.end(span) > top)
            .map(|span| (self.items_top(span), span.first, span.count))
            .collect()
    }

    /// 和 `shown` 有重叠的第二、第四……行格子的上下边，每组从头数；最后一组数到 `until`。
    pub(super) fn every_other_row(&self, shown: Range<f64>, until: f64) -> Vec<(f64, f64)> {
        let last = self.spans.len() - 1;
        let mut rows = Vec::new();
        for (index, span) in self.spans.iter().enumerate() {
            let top = self.items_top(span);
            let end = match index == last {
                true => until,
                false => self.end(span),
            };
            let end = end.min(shown.end);
            // 从露出来的第一条起，不从头数过来。
            let hidden = ((shown.start - top) / (2.0 * self.row) - 1.0)
                .ceil()
                .max(0.0);
            let mut stripe = top + (2.0 * hidden + 1.0) * self.row;
            while stripe < end {
                rows.push((stripe, stripe + self.row));
                stripe += 2.0 * self.row;
            }
        }
        rows
    }

    /// `items`（一行的，不是空的）里和 `item` 同一列的，没这么多格就是最后一格；照片墙是正对着它中间的。
    fn in_line_with(&self, item: usize, items: Range<usize>) -> usize {
        match &self.shelves {
            None => (items.start + self.place(item).2).min(items.end - 1),
            Some(shelves) => {
                let (left, right) = shelves.across(item);
                let last = items.end - 1;
                let under = shelves.item_at(items, (left + right) / 2.0);
                under.unwrap_or(last)
            }
        }
    }

    /// 第 `line` 行里盖着 `x`（同 [`Slot::left`] 的算法）的条目。
    pub(super) fn item_at(&self, line: usize, x: f64) -> Option<usize> {
        let items = self.line_items(line);
        match &self.shelves {
            None => Some(items.start + x.floor() as usize).filter(|item| items.contains(item)),
            Some(shelves) => shelves.item_at(items, x),
        }
    }

    /// 从 `item` 往上（`down` 为假）或往下走一行（[`Self::in_line_with`]）；到了组的头、尾接着走到上一组的最后一行、下一组
    /// 的第一行（空的组跳过）。走不动是 `None`。
    pub(super) fn step_line(&self, item: usize, down: bool) -> Option<usize> {
        let (_, line, _) = self.place(item);
        let mut next = line;
        loop {
            next = match down {
                true => next + 1,
                false => next.checked_sub(1)?,
            };
            if next >= self.line_count() {
                return None;
            }
            let items = self.line_items(next);
            if !items.is_empty() {
                return Some(self.in_line_with(item, items));
            }
        }
    }

    /// 高度 `y` 附近那一行里和 `item` 在一条竖线上的条目（那一行是组名、或者格子不够时找最近的）：翻页用。
    pub(super) fn item_near(&self, y: f64, item: usize, count: usize) -> Option<usize> {
        let line = self.line_at(y.clamp(0.0, self.height()));
        let items = self.line_items(line);
        if !items.is_empty() {
            return Some(self.in_line_with(item, items));
        }
        // 组名那一行：落到这组第一行，空组再往下找，到底了往上找。
        (items.start < count)
            .then_some(items.start)
            .or(count.checked_sub(1))
    }
}

#[cfg(test)]
mod tests {
    use super::{Heading, Lines, LEAD, TRAIL};
    use crate::widgets::list::weave::{Unfolded, Weave};

    /// 三列：一组 5 个（两行）、一组 0 个、一组 3 个（一行）；组名 10 高、格子 20 高。
    fn grouped() -> Lines {
        Lines::new(&[5, 0, 3], 8, 3, 20.0, Heading::Line(10.0), &[])
    }

    #[test]
    fn groups_start_on_new_lines_after_their_titles() {
        let lines = grouped();
        // 行：0 组名、1 格（0..3）、2 格（3..5）、3 空组的组名、4 组名、5 格（5..8）。
        assert_eq!(lines.line_count(), 6);
        assert_eq!(lines.height(), 10.0 + 40.0 + 10.0 + 10.0 + 20.0);
        assert_eq!(lines.place(4), (30.0, 2, 1));
        assert_eq!(
            lines.place(5),
            (70.0, 5, 0),
            "下一组另起一行，前面隔两行组名"
        );
        assert_eq!(lines.line_items(3), 5..5, "组名那一行没有条目");
        assert_eq!(lines.lines_between(25.0, 65.0), 1..5);
        assert_eq!(lines.items_in(&(1..5)), 0..5);
        assert_eq!(lines.titles_in(&(1..5)), 1..3);
        assert_eq!(lines.titles_in(&(0..2)), 0..1);
    }

    #[test]
    fn plain_lists_are_one_group_without_a_title_line() {
        let lines = Lines::new(&[], 7, 3, 20.0, Heading::Line(10.0), &[]);
        assert_eq!(lines.line_count(), 3);
        assert_eq!(lines.height(), 60.0);
        assert_eq!(lines.place(4), (20.0, 1, 1));
        assert_eq!(lines.lines_between(10.0, 45.0), 0..3);
        assert_eq!(lines.items_in(&(1..3)), 3..7);
        assert_eq!(lines.titles_in(&(0..3)), 0..0);
    }

    #[test]
    fn groups_named_beside_their_lines_take_no_line_for_the_name() {
        let lines = Lines::new(&[5, 3], 8, 3, 20.0, Heading::Beside(6.0), &[]);
        // 行：0、1 是头一组（0..3、3..5），2 是第二组（5..8），中间空 6。
        assert_eq!(lines.line_count(), 3);
        assert_eq!(lines.place(5), (46.0, 2, 0));
        assert_eq!(lines.height(), 66.0);
        assert_eq!(lines.title_top(1), 46.0);
        assert_eq!(lines.titles_in(&(0..2)), 0..1);
        assert_eq!(lines.titles_in(&(1..3)), 1..2, "头一行滚出去了，组名也走");
        assert_eq!(lines.step_line(4, true), Some(6));
    }

    #[test]
    fn stepping_up_and_down_keeps_the_column_across_groups() {
        let lines = grouped();
        assert_eq!(lines.step_line(1, true), Some(4));
        assert_eq!(
            lines.step_line(2, true),
            Some(4),
            "下一行不够三格，落到最后一格"
        );
        assert_eq!(lines.step_line(4, true), Some(6), "跳过空组到下一组同一列");
        assert_eq!(lines.step_line(7, false), Some(4), "上一组最后一行只有两格");
        assert_eq!(lines.step_line(6, true), None);
        assert_eq!(lines.step_line(0, false), None);
        assert_eq!(
            lines.item_near(65.0, 2, 8),
            Some(5),
            "落在组名上的到这组第一个"
        );
        assert_eq!(lines.item_near(500.0, 1, 8), Some(6));
    }

    #[test]
    fn stripes_restart_in_each_group_and_end_with_the_last_row() {
        // 一组三行、一组五行：组名 10 高、行 20 高。
        let lines = Lines::new(&[3, 5], 8, 1, 20.0, Heading::Line(10.0), &[]);
        let tops = |shown| -> Vec<f64> {
            let rows = lines.every_other_row(shown, lines.height());
            rows.into_iter().map(|(top, _)| top).collect()
        };
        assert_eq!(tops(0.0..200.0), [30.0, 100.0, 140.0]);
        assert_eq!(tops(110.0..150.0), [100.0, 140.0], "只要露出来的");
        assert_eq!(tops(31.0..70.0), [30.0]);
    }
    /// 三列、行 20 高：第一行中间那个展开着（里面 4 个，第一个又展开着，里面 1 个）。
    #[test]
    fn unfolded_folders_take_rows_of_their_own_with_room_around_them() {
        let open = |item, len| Unfolded { item, len };
        let weave = Weave::new(&[], 10, &[open(1, 5), open(2, 1)], 3);
        let lines = Lines::new(&[], 10, 3, 20.0, Heading::Line(0.0), weave.strands());
        // 行：0 根层（0..3）、1 外面那段（3..6）、2 里面那段（6..7）、3 外面那段剩下的（7..8）、4 根层（8..10）。
        let inner = 20.0 + LEAD + 20.0;
        assert_eq!(lines.place(3), (20.0 + LEAD, 1, 0));
        assert_eq!(lines.place(6), (inner + LEAD, 2, 0));
        assert_eq!(lines.place(7), (inner + LEAD + 20.0 + TRAIL, 3, 0));
        let after = inner + LEAD + 20.0 + TRAIL + 20.0 + TRAIL;
        assert_eq!(lines.place(9), (after, 4, 1));
        assert_eq!(lines.height(), after + 20.0);
        let [outer, deeper] = lines.bands() else {
            panic!("两段：{:?}", lines.bands());
        };
        assert_eq!((outer.top, outer.bottom), (20.0, after));
        assert_eq!(deeper.within, Some(0));
        assert_eq!(lines.bands_around(6).count(), 2);
        assert_eq!(lines.bands_around(8).count(), 0);
        assert_eq!(lines.band_at(inner + 1.0), Some(deeper));
        assert_eq!(lines.step_line(1, true), Some(4), "往下走进展开的里面");
        assert_eq!(lines.step_line(8, false), Some(7), "往上走回来");
        assert_eq!(lines.row_end_below(25.0), 20.0, "空着的地方算上面那一行");
    }
}
