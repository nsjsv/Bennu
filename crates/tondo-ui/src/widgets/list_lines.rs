//! 列表、网格一行行排在哪：分了组时每组前面一行组名，组里的格子另起一行，行不再都一样高；没分组
//! 就是一组、没有组名那一行。按组记好每组从第几个条目、第几行、多高起，查第几个条目、第几行、
//! 哪一段看得见都是在组里二分，O(log 组数)，和条目数无关。长度都是逻辑像素。

use std::ops::Range;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Lines {
    columns: usize,
    /// 格子那一行多高、组名那一行多高；没分组时没有组名那一行（`titles` 是 0）。
    row: f64,
    title: f64,
    titles: usize,
    groups: Vec<Span>,
}

/// 一组：第一个条目、几个，组名那一行（没分组时是第一行格子）是第几行、上边在哪。
#[derive(Clone, Copy, Debug, PartialEq)]
struct Span {
    first: usize,
    count: usize,
    line: usize,
    top: f64,
}

impl Lines {
    /// `sizes` 是各组几个条目（空的是没分组，`count` 个条目一组）。
    pub(super) fn new(sizes: &[usize], count: usize, columns: usize, row: f64, title: f64) -> Self {
        let titles = usize::from(!sizes.is_empty());
        let whole = [count];
        let sizes = if sizes.is_empty() { &whole[..] } else { sizes };
        let (mut first, mut line, mut top) = (0, 0, 0.0);
        let groups = sizes
            .iter()
            .map(|&count| {
                let span = Span {
                    first,
                    count,
                    line,
                    top,
                };
                let rows = count.div_ceil(columns);
                first += count;
                line += titles + rows;
                top += titles as f64 * title + rows as f64 * row;
                span
            })
            .collect();
        Self {
            columns,
            row,
            title,
            titles,
            groups,
        }
    }

    pub(super) fn columns(&self) -> usize {
        self.columns
    }

    fn rows(&self, span: &Span) -> usize {
        span.count.div_ceil(self.columns)
    }

    /// 组里格子从哪儿起。
    fn items_top(&self, span: &Span) -> f64 {
        span.top + self.titles as f64 * self.title
    }

    fn end(&self, span: &Span) -> f64 {
        self.items_top(span) + self.rows(span) as f64 * self.row
    }

    pub(super) fn height(&self) -> f64 {
        self.groups.last().map_or(0.0, |span| self.end(span))
    }

    pub(super) fn line_count(&self) -> usize {
        self.groups
            .last()
            .map_or(0, |span| span.line + self.titles + self.rows(span))
    }

    fn group_of_item(&self, item: usize) -> usize {
        self.groups
            .partition_point(|span| span.first <= item)
            .saturating_sub(1)
    }

    fn group_of_line(&self, line: usize) -> usize {
        self.groups
            .partition_point(|span| span.line <= line)
            .saturating_sub(1)
    }

    /// 两个条目在不在一组里（选中的底色只在一组里连起来）。
    pub(super) fn same_group(&self, a: usize, b: usize) -> bool {
        self.group_of_item(a) == self.group_of_item(b)
    }

    /// 第 `item` 个条目：所在那一行的上边、第几行（整个列表里数）、第几列。
    pub(super) fn place(&self, item: usize) -> (f64, usize, usize) {
        let span = &self.groups[self.group_of_item(item)];
        let local = item - span.first;
        let (row, column) = (local / self.columns, local % self.columns);
        (
            self.items_top(span) + row as f64 * self.row,
            span.line + self.titles + row,
            column,
        )
    }

    /// 第 `line` 行的上下边。
    pub(super) fn line_span(&self, line: usize) -> (f64, f64) {
        let span = &self.groups[self.group_of_line(line)];
        if line < span.line + self.titles {
            return (span.top, span.top + self.title);
        }
        let top = self.items_top(span) + (line - span.line - self.titles) as f64 * self.row;
        (top, top + self.row)
    }

    /// 第 `line` 行里的条目（组名那一行没有，给一个落在那组开头的空区间）。
    pub(super) fn line_items(&self, line: usize) -> Range<usize> {
        let span = &self.groups[self.group_of_line(line)];
        if line < span.line + self.titles {
            return span.first..span.first;
        }
        let start = span.first + (line - span.line - self.titles) * self.columns;
        start..(start + self.columns).min(span.first + span.count)
    }

    /// 高度 `y` 落在第几行（在最后一行下面的算最后一行）。
    fn line_at(&self, y: f64) -> usize {
        let group = self
            .groups
            .partition_point(|span| span.top <= y)
            .saturating_sub(1);
        let span = &self.groups[group];
        let below_title = y - self.items_top(span);
        if below_title < 0.0 {
            return span.line;
        }
        let row =
            ((below_title / self.row).floor() as usize).min(self.rows(span).saturating_sub(1));
        span.line + self.titles + row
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

    /// 这几行里有组名那一行的组。
    pub(super) fn titles_in(&self, lines: &Range<usize>) -> Range<usize> {
        if lines.is_empty() || self.titles == 0 {
            return 0..0;
        }
        let first = self.group_of_line(lines.start);
        let first = first + usize::from(lines.start > self.groups[first].line);
        first..self.group_of_line(lines.end - 1) + 1
    }

    /// 第 `group` 组组名那一行的上边。
    pub(super) fn title_top(&self, group: usize) -> f64 {
        self.groups[group].top
    }

    /// 和 `top..bottom` 有重叠的每一组：组里格子的上边、第一个条目、几个。拉框按它算框住的格子。
    pub(super) fn groups_between(&self, top: f64, bottom: f64) -> Vec<(f64, usize, usize)> {
        self.groups
            .iter()
            .filter(|span| span.count > 0 && self.items_top(span) < bottom && self.end(span) > top)
            .map(|span| (self.items_top(span), span.first, span.count))
            .collect()
    }

    /// 和 `shown` 有重叠的第二、第四……行格子的上下边，每组从头数；最后一组数到 `until`。
    pub(super) fn every_other_row(&self, shown: Range<f64>, until: f64) -> Vec<(f64, f64)> {
        let last = self.groups.len() - 1;
        let mut rows = Vec::new();
        for (index, span) in self.groups.iter().enumerate() {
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

    /// 从 `item` 往上（`down` 为假）或往下走一行：同一列，那一行没这么多格就到最后一格；到了组的
    /// 头、尾接着走到上一组的最后一行、下一组的第一行（空的组跳过）。走不动是 `None`。
    pub(super) fn step_line(&self, item: usize, down: bool) -> Option<usize> {
        let (_, line, column) = self.place(item);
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
                return Some((items.start + column).min(items.end - 1));
            }
        }
    }

    /// 高度 `y` 附近那一行里第 `column` 列的条目（那一行是组名、或者格子不够时找最近的）：翻页用。
    pub(super) fn item_near(&self, y: f64, column: usize, count: usize) -> Option<usize> {
        let line = self.line_at(y.clamp(0.0, self.height()));
        let items = self.line_items(line);
        if !items.is_empty() {
            return Some((items.start + column).min(items.end - 1));
        }
        // 组名那一行：落到这组第一行，空组再往下找，到底了往上找。
        (items.start < count)
            .then_some(items.start)
            .or(count.checked_sub(1))
    }
}

#[cfg(test)]
mod tests {
    use super::Lines;

    /// 三列：一组 5 个（两行）、一组 0 个、一组 3 个（一行）；组名 10 高、格子 20 高。
    fn grouped() -> Lines {
        Lines::new(&[5, 0, 3], 8, 3, 20.0, 10.0)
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
        let lines = Lines::new(&[], 7, 3, 20.0, 10.0);
        assert_eq!(lines.line_count(), 3);
        assert_eq!(lines.height(), 60.0);
        assert_eq!(lines.place(4), (20.0, 1, 1));
        assert_eq!(lines.lines_between(10.0, 45.0), 0..3);
        assert_eq!(lines.items_in(&(1..3)), 3..7);
        assert_eq!(lines.titles_in(&(0..3)), 0..0);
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
        let lines = Lines::new(&[3, 5], 8, 1, 20.0, 10.0);
        let tops = |shown| -> Vec<f64> {
            let rows = lines.every_other_row(shown, lines.height());
            rows.into_iter().map(|(top, _)| top).collect()
        };
        assert_eq!(tops(0.0..200.0), [30.0, 100.0, 140.0]);
        assert_eq!(tops(110.0..150.0), [100.0, 140.0], "只要露出来的");
        assert_eq!(tops(31.0..70.0), [30.0]);
    }
}
