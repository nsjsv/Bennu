//! 列表、网格里选中了哪些。应用存着它、每次描述带给列表；列表按点击、框选、方向键算出新的交回
//! 应用（[`crate::List::on_select`]）。

use std::iter;
use std::ops::Range;
use std::rc::Rc;

/// 选中的条目（下标），以及 Shift 连选从哪个起（`anchor`）、键盘焦点在哪个（`cursor`）。
///
/// 选中的存成排好、不相交也不挨着的一串区间，共享着：全选 10 万个是一个区间，描述里带来带去
/// 不复制；查一个选没选中是二分。
#[derive(Clone, Debug, Default)]
pub struct Selection {
    ranges: Rc<[Range<usize>]>,
    anchor: Option<usize>,
    cursor: Option<usize>,
}

impl PartialEq for Selection {
    fn eq(&self, other: &Self) -> bool {
        (Rc::ptr_eq(&self.ranges, &other.ranges) || self.ranges == other.ranges)
            && self.anchor == other.anchor
            && self.cursor == other.cursor
    }
}

impl Selection {
    /// 只选中 `index`，连选和键盘都从它开始。
    pub fn only(index: usize) -> Self {
        Self::span(index, index)
    }

    /// 应用按自己存的样子交回来：选中的几段（不用排好，挨着的会并起来）、连选起点、键盘焦点。
    pub fn new(ranges: Vec<Range<usize>>, anchor: Option<usize>, cursor: Option<usize>) -> Self {
        Self {
            ranges: normalized(ranges),
            anchor,
            cursor,
        }
    }

    /// `count` 个全选；连选、键盘焦点留在原来的地方。
    pub fn all(&self, count: usize) -> Self {
        Self {
            ranges: normalized(iter::once(0..count).collect()),
            ..self.clone()
        }
    }

    pub fn contains(&self, index: usize) -> bool {
        let after = self.ranges.partition_point(|range| range.end <= index);
        self.ranges
            .get(after)
            .is_some_and(|range| range.start <= index)
    }

    /// 选中了几个。
    pub fn len(&self) -> usize {
        self.ranges.iter().map(ExactSizeIterator::len).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    /// 选中的那几段，从小到大。
    pub fn ranges(&self) -> &[Range<usize>] {
        &self.ranges
    }

    /// 选中的下标，从小到大。
    pub fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.ranges.iter().flat_map(Clone::clone)
    }

    /// Shift 连选从哪个起。
    pub fn anchor(&self) -> Option<usize> {
        self.anchor
    }

    /// 键盘焦点在哪个：方向键从这里走。
    pub fn cursor(&self) -> Option<usize> {
        self.cursor
    }

    /// 从 `anchor` 连到 `to`（两头都算），焦点在 `to`。
    pub(crate) fn span(anchor: usize, to: usize) -> Self {
        Self {
            ranges: normalized(iter::once(anchor.min(to)..anchor.max(to) + 1).collect()),
            anchor: Some(anchor),
            cursor: Some(to),
        }
    }

    /// 框住的那几段。没有连选起点和焦点：拉框时焦点不跟着指针跑，免得和自动滚打架。
    pub(crate) fn area(ranges: Vec<Range<usize>>) -> Self {
        Self {
            ranges: normalized(ranges),
            anchor: None,
            cursor: None,
        }
    }

    /// 去掉 `items`（从小到大）那几段。连选起点、焦点不动：它们只落在能选的项上。
    pub(crate) fn without(&self, items: &[Range<usize>]) -> Self {
        let mut ranges = Vec::with_capacity(self.ranges.len());
        for range in self.ranges.iter() {
            let first = items.partition_point(|run| run.end <= range.start);
            let mut start = range.start;
            for run in (items[first..].iter()).take_while(|run| run.start < range.end) {
                if start < run.start {
                    ranges.push(start..run.start);
                }
                start = run.end;
            }
            if start < range.end {
                ranges.push(start..range.end);
            }
        }
        Self {
            ranges: ranges.into(),
            anchor: self.anchor,
            cursor: self.cursor,
        }
    }

    /// 原来选中的加上 `more` 选中的；连选起点、焦点用 `more` 的，它没有（框选）就留着原来的。
    pub(crate) fn union(&self, more: &Selection) -> Self {
        Self {
            ranges: normalized(
                self.ranges
                    .iter()
                    .chain(more.ranges.iter())
                    .cloned()
                    .collect(),
            ),
            anchor: more.anchor.or(self.anchor),
            cursor: more.cursor.or(self.cursor),
        }
    }

    /// 切换 `index` 选没选中（Ctrl 点），连选、焦点都到它。
    pub(crate) fn toggled(&self, index: usize) -> Self {
        let ranges = if self.contains(index) {
            self.ranges
                .iter()
                .flat_map(|range| match range.contains(&index) {
                    true => [range.start..index, index + 1..range.end],
                    false => [range.clone(), 0..0],
                })
                .collect()
        } else {
            self.ranges
                .iter()
                .cloned()
                .chain(iter::once(index..index + 1))
                .collect()
        };
        Self {
            ranges: normalized(ranges),
            anchor: Some(index),
            cursor: Some(index),
        }
    }

    /// 选中的不变，连选起点和焦点都到 `index`（按在已经选中的一个上）。
    pub(crate) fn focused_on(&self, index: usize) -> Self {
        Self {
            anchor: Some(index),
            cursor: Some(index),
            ..self.clone()
        }
    }

    /// 选中的不变，只把焦点挪到 `index`（Ctrl+方向键）。
    pub(crate) fn with_cursor(&self, index: usize) -> Self {
        Self {
            cursor: Some(index),
            ..self.clone()
        }
    }
}

/// 排好、去掉空的、重叠和挨着的并成一段。
fn normalized(mut ranges: Vec<Range<usize>>) -> Rc<[Range<usize>]> {
    ranges.retain(|range| !range.is_empty());
    ranges.sort_unstable_by_key(|range| range.start);
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for range in ranges {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    merged.into()
}

#[cfg(test)]
// 断言里要比的就是「只有一段」的区间列表，不是想写一个范围。
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::*;

    fn ranges(selection: &Selection) -> Vec<Range<usize>> {
        selection.ranges().to_vec()
    }

    #[test]
    fn only_and_span_select_one_stretch_both_ways() {
        let one = Selection::only(4);
        assert_eq!(ranges(&one), [4..5]);
        assert_eq!((one.anchor(), one.cursor()), (Some(4), Some(4)));
        let back = Selection::span(7, 3);
        assert_eq!(ranges(&back), [3..8]);
        assert_eq!((back.anchor(), back.cursor()), (Some(7), Some(3)));
    }

    #[test]
    fn toggling_adds_removes_and_splits() {
        let selection = Selection::span(2, 6).toggled(4);
        assert_eq!(ranges(&selection), [2..4, 5..7]);
        assert_eq!((selection.anchor(), selection.cursor()), (Some(4), Some(4)));
        let selection = selection.toggled(4);
        assert_eq!(ranges(&selection), [2..7], "加回来和两边并成一段");
        let selection = selection.toggled(2).toggled(6);
        assert_eq!(ranges(&selection), [3..6]);
        assert_eq!(ranges(&selection.toggled(10)), [3..6, 10..11]);
    }

    #[test]
    fn union_merges_overlapping_and_touching_stretches() {
        let base = Selection::only(1).union(&Selection::area(vec![10..12, 0..3, 20..21]));
        assert_eq!(ranges(&base), [0..3, 10..12, 20..21]);
        assert_eq!(
            (base.anchor(), base.cursor()),
            (Some(1), Some(1)),
            "框选不动焦点"
        );
        let more = Selection::span(14, 11).union(&Selection::area(vec![3..5]));
        let both = base.union(&more);
        assert_eq!(ranges(&both), [0..5, 10..15, 20..21]);
        assert_eq!((both.anchor(), both.cursor()), (Some(14), Some(11)));
        assert_eq!(both.len(), 11);
        assert_eq!(both.iter().take(6).collect::<Vec<_>>(), [0, 1, 2, 3, 4, 10]);
    }

    #[test]
    fn contains_finds_every_selected_index_and_nothing_else() {
        let selection = Selection::area(vec![0..3, 10..12, 20..21]);
        let found: Vec<usize> = (0..25).filter(|&index| selection.contains(index)).collect();
        assert_eq!(found, [0, 1, 2, 10, 11, 20]);
        assert!(!Selection::default().contains(0));
    }

    #[test]
    fn select_all_is_one_stretch_and_keeps_the_cursor() {
        let all = Selection::only(5).with_cursor(8).all(100_000);
        assert_eq!(ranges(&all), [0..100_000]);
        assert_eq!((all.anchor(), all.cursor()), (Some(5), Some(8)));
        assert_eq!(all.len(), 100_000);
        assert!(Selection::default().all(0).is_empty());
    }
}
