//! 网格里就地展开的文件夹：应用给的条目是压平的树（文件夹后面紧跟着它里面的），排的时候这一行先排完，展开的内容接在这一行
//! 下面，所以第几格和第几个条目不一样，还跟着一行几格变。列表里面全按格算（选中、光标、拉框、动画都是看着的先后），
//! 和应用来往时在这里换成条目。没有展开着的，两边一样，什么都不记。

use std::ops::Range;
use std::rc::Rc;

use super::lines::{Heading, Lines};
use super::{List, TITLE_HEIGHT};
use crate::selection::Selection;

/// 展开着、里面至少有一项的一个文件夹：它是第几个条目，后面紧跟着的几个（连更深的）是它里面的。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unfolded {
    pub item: usize,
    pub len: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Weave {
    /// 按一行几格排的。
    pub(super) columns: usize,
    /// 按格的先后；没有展开着的是空的。
    runs: Vec<Run>,
    /// `runs` 按条目的先后。
    by_item: Vec<usize>,
    strands: Vec<Strand>,
}

/// 连着的 `len` 个：第 `slot` 格起放的是第 `item` 个条目起的。
#[derive(Clone, Copy, Debug, PartialEq)]
struct Run {
    slot: usize,
    item: usize,
    len: usize,
}

/// 一个展开着的文件夹：它在第几格，里面的（连更深的）占哪几格。
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Strand {
    pub(super) folder: usize,
    pub(super) slots: Range<usize>,
}

/// 这一行里展开着、里面的还没排的文件夹：它在第几格，里面是哪几个条目、其中展开着的。
type Pending<'a> = Vec<(usize, Range<usize>, &'a [Unfolded])>;

impl Weave {
    /// `groups` 是各组几个条目（空的是不分组，一共 `count` 个），`unfolded` 按条目的先后，一行 `columns` 格。
    pub(super) fn new(
        groups: &[usize],
        count: usize,
        mut unfolded: &[Unfolded],
        columns: usize,
    ) -> Self {
        let mut weave = Self {
            columns,
            ..Self::default()
        };
        if unfolded.is_empty() {
            return weave;
        }
        let whole = [count];
        let groups = if groups.is_empty() { &whole } else { groups };
        let mut start = 0;
        for count in groups {
            let end = start + count;
            let (own, rest) = unfolded.split_at(unfolded.partition_point(|open| open.item < end));
            weave.lay(start..end, own, columns);
            (start, unfolded) = (end, rest);
        }
        weave.by_item = (0..weave.runs.len()).collect();
        weave.by_item.sort_by_key(|run| weave.runs[*run].item);
        weave
    }

    /// 排一层：`items` 是这一层的条目连同它们里面的，`unfolded` 是其中展开着的。
    fn lay(&mut self, items: Range<usize>, mut unfolded: &[Unfolded], columns: usize) {
        let (mut next, mut laid) = (items.start, 0usize);
        let mut pending: Pending<'_> = Vec::new();
        loop {
            // 有展开着的那一行先排完，再接它们里面的。
            let left = match pending.is_empty() {
                true => usize::MAX,
                false => laid.next_multiple_of(columns) - laid,
            };
            let ahead = unfolded.first().map(|open| open.item - next);
            match (ahead, unfolded) {
                (Some(ahead), [open, deeper @ ..]) if ahead < left => {
                    let inside = open.item + 1..open.item + 1 + open.len;
                    let (inner, rest) =
                        deeper.split_at(deeper.partition_point(|deep| deep.item < inside.end));
                    self.put(next..inside.start);
                    laid += ahead + 1;
                    next = inside.end;
                    pending.push((self.laid() - 1, inside, inner));
                    unfolded = rest;
                }
                _ => {
                    let end = items.end.min(next.saturating_add(left));
                    self.put(next..end);
                    laid += end - next;
                    next = end;
                    for (folder, inside, inner) in std::mem::take(&mut pending) {
                        let start = self.laid();
                        self.strands.push(Strand {
                            folder,
                            slots: start..start + inside.len(),
                        });
                        self.lay(inside, inner, columns);
                    }
                    if next == items.end {
                        return;
                    }
                }
            }
        }
    }

    /// 接着放这几个条目。
    fn put(&mut self, items: Range<usize>) {
        let slot = self.laid();
        if !items.is_empty() {
            self.runs.push(Run {
                slot,
                item: items.start,
                len: items.len(),
            });
        }
    }

    /// 放了几格了。
    fn laid(&self) -> usize {
        self.runs.last().map_or(0, |run| run.slot + run.len)
    }

    pub(super) fn strands(&self) -> &[Strand] {
        &self.strands
    }

    /// 第 `slot` 格是第几个条目。
    pub(super) fn item(&self, slot: usize) -> usize {
        match self.runs.partition_point(|run| run.slot <= slot) {
            0 => slot,
            after => self.runs[after - 1].item + slot - self.runs[after - 1].slot,
        }
    }

    /// 第 `item` 个条目在第几格。
    pub(super) fn slot(&self, item: usize) -> usize {
        let after = self
            .by_item
            .partition_point(|run| self.runs[*run].item <= item);
        match after {
            0 => item,
            after => {
                let run = self.runs[self.by_item[after - 1]];
                run.slot + item - run.item
            }
        }
    }

    /// 这几格是哪几段条目。
    pub(super) fn items(&self, slots: &Range<usize>) -> Vec<Range<usize>> {
        let runs = self.runs.iter().map(|run| (run.slot, run.item, run.len));
        crossed(slots, runs)
    }

    /// 选中的几格换成条目。
    pub(super) fn selection_in_items(&self, slots: &Selection) -> Selection {
        if self.runs.is_empty() {
            return slots.clone();
        }
        let items = slots.ranges().iter().flat_map(|range| self.items(range));
        Selection::new(
            items.collect(),
            slots.anchor().map(|slot| self.item(slot)),
            slots.cursor().map(|slot| self.item(slot)),
        )
    }

    /// 这几段条目在哪几段格。
    fn slots(&self, items: &[Range<usize>]) -> Vec<Range<usize>> {
        let slots = items.iter().flat_map(|range| {
            let runs = self.by_item.iter().map(|run| self.runs[*run]);
            crossed(range, runs.map(|run| (run.item, run.slot, run.len)))
        });
        slots.collect()
    }

    /// 选中的几个条目换成格。
    pub(super) fn selection_in_slots(&self, items: &Selection) -> Selection {
        if self.runs.is_empty() {
            return items.clone();
        }
        Selection::new(
            self.slots(items.ranges()),
            items.anchor().map(|item| self.slot(item)),
            items.cursor().map(|item| self.slot(item)),
        )
    }
}

/// `range` 落在各段（从哪起、换过去从哪起、几个）里的部分，换过去是哪几段。
fn crossed(
    range: &Range<usize>,
    runs: impl ExactSizeIterator<Item = (usize, usize, usize)>,
) -> Vec<Range<usize>> {
    if runs.len() == 0 {
        return vec![range.clone()];
    }
    runs.filter_map(|(from, to, len)| {
        let start = range.start.max(from);
        let end = range.end.min(from + len);
        (start < end).then(|| to + start - from..to + end - from)
    })
    .collect()
}

impl<S: 'static> List<S> {
    /// 各组几项；没分组是空的。
    pub(super) fn group_sizes(&self) -> Vec<usize> {
        self.groups.iter().map(|(_, count)| *count).collect()
    }

    /// 组名那一行多高（逻辑像素）。
    pub(super) fn title_height(&self) -> f32 {
        match self.groups.is_empty() {
            true => 0.0,
            false => TITLE_HEIGHT,
        }
    }

    /// 各项一样大，`columns` 列。
    pub(super) fn even_lines(&self, columns: usize, heading: Heading) -> Lines {
        let (sizes, row) = (self.group_sizes(), f64::from(self.row_height));
        Lines::new(
            &sizes,
            self.count,
            columns,
            row,
            heading,
            self.weave.strands(),
        )
    }

    /// 网格里就地展开着的文件夹，按条目的先后（里面的文件夹在外面的后面）：里面的条目接在它那一行下面，垫一层底，上面一个
    /// 小尖指着它。条目还是压平的树，和列表一样要给 [`List::outline`]，小箭头按它说的画。
    pub fn unfolded(mut self, folders: impl Into<Rc<[Unfolded]>>) -> Self {
        self.unfolded = folders.into();
        self
    }

    /// 一行 `columns` 格时第几格是第几个条目。
    fn woven(&self, columns: usize) -> Weave {
        let groups = self.group_sizes();
        Weave::new(&groups, self.count, &self.unfolded, columns)
    }

    /// 按条目给的（刚描述的）换成按格的，照一行 `columns` 格排。
    pub(super) fn weave(&mut self, columns: usize) {
        let weave = self.woven(columns);
        self.selection = weave.selection_in_slots(&self.selection);
        self.inert = match self.unfolded.is_empty() {
            true => Rc::clone(&self.inert_items),
            false => {
                let mut slots = weave.slots(&self.inert_items);
                slots.sort_unstable_by_key(|run| run.start);
                slots.into()
            }
        };
        self.weave = Rc::new(weave);
        self.order = self
            .item_order
            .as_ref()
            .map(|order| order.woven(&self.weave));
    }

    /// 排版时一行放得下的格数变了：条目换了格，按格记着的都跟着换。返回原来的那份；没有展开着的不用换。
    pub(super) fn reweave(&mut self, columns: usize) -> Option<Rc<Weave>> {
        if self.unfolded.is_empty() || self.weave.columns == columns {
            return None;
        }
        let was = Rc::clone(&self.weave);
        self.selection = was.selection_in_items(&self.selection);
        self.weave(columns);
        let now = Rc::clone(&self.weave);
        let moved = |slot: usize| now.slot(was.item(slot));
        self.glows.renumber(moved);
        self.motion.renumber(moved);
        self.pointed = self.pointed.map(moved);
        self.last_press = self.last_press.map(|pressed| pressed.map(moved));
        if let Some(resting) = &mut self.resting {
            resting.renumber(moved);
        }
        if let Some(gesture) = &mut self.gesture {
            gesture.renumber(moved);
        }
        Some(was)
    }

    /// 第 `slot` 格是应用给的第几个条目。
    pub(super) fn item(&self, slot: usize) -> usize {
        self.weave.item(slot)
    }
}

#[cfg(test)]
mod tests {
    use super::{Unfolded, Weave};
    use crate::selection::Selection;

    fn open(item: usize, len: usize) -> Unfolded {
        Unfolded { item, len }
    }

    /// 各格放的是第几个条目。
    fn laid(weave: &Weave, count: usize) -> Vec<usize> {
        (0..count).map(|slot| weave.item(slot)).collect()
    }

    /// 一行三格：第 1 个（中间那格）展开着，里面 2 个；这一行的第三格是它里面的后面那个条目。
    #[test]
    fn what_is_inside_a_folder_follows_the_whole_row_it_is_in() {
        let weave = Weave::new(&[], 8, &[open(1, 2)], 3);
        assert_eq!(laid(&weave, 8), [0, 1, 4, 2, 3, 5, 6, 7]);
        assert_eq!(weave.strands()[0].folder, 1);
        assert_eq!(weave.strands()[0].slots, 3..5);
        for item in 0..8 {
            assert_eq!(weave.item(weave.slot(item)), item);
        }
    }

    /// 同一行两个都展开、其中一个里面还有展开着的：按文件夹的先后一个接一个，深的跟在它自己那一行后面。
    #[test]
    fn folders_in_one_row_unfold_one_after_another_and_deeper_ones_inside_their_own() {
        // 0 [1 [2 3] 4 5] 6 [7 8] 9：条目 0 里面是 1..6（1 里面是 2、3），条目 6 里面是 7、8。
        let unfolded = [open(0, 5), open(1, 2), open(6, 2)];
        let weave = Weave::new(&[], 10, &unfolded, 2);
        assert_eq!(laid(&weave, 10), [0, 6, 1, 4, 2, 3, 5, 7, 8, 9]);
        let slots: Vec<_> = weave
            .strands()
            .iter()
            .map(|one| one.slots.clone())
            .collect();
        assert_eq!(slots, [2..7, 4..6, 7..9]);
        assert_eq!(
            laid(&Weave::new(&[], 10, &unfolded, 1), 10),
            Vec::from_iter(0..10)
        );
    }

    /// 分了组的每组另起一行：组里最后一行没满也接着排它展开的。
    #[test]
    fn each_group_starts_its_own_rows() {
        let weave = Weave::new(&[4, 3], 7, &[open(0, 2), open(5, 1)], 3);
        assert_eq!(laid(&weave, 7), [0, 3, 1, 2, 4, 5, 6]);
        assert_eq!(weave.strands()[1].slots, 6..7);
    }

    #[test]
    fn a_selection_comes_back_the_same_from_slots() {
        let weave = Weave::new(&[], 8, &[open(1, 2)], 3);
        let chosen = Selection::new(vec![1..5], Some(1), Some(4));
        let slots = weave.selection_in_slots(&chosen);
        assert_eq!(slots, Selection::new(vec![1..5], Some(1), Some(2)));
        // 一行里连着的两格，条目不挨着。
        let row = Selection::new(vec![1..3], Some(1), Some(2));
        assert_eq!(weave.selection_in_items(&row).ranges(), [1..2, 4..5]);
        assert_eq!(weave.selection_in_items(&slots), chosen);
    }
}
