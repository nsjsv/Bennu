//! 照片墙（[`wall`]）的一行行：每一项照自己的长宽比占地方，一行里的一样高，正好排满宽，各行的高都离要的那么高不远。
//! 一项项顺着排：前面的知道了长宽比，就不再因为后面的换地方。
//!
//! 只有换了宽、大小、长宽比、分组才重新算（O(项数)），滚动、画的时候在行里二分。横着的按物理像素记，边都落在整像素上：
//! 两张照片中间的缝一样宽。

use std::ops::Range;
use std::rc::Rc;

use super::cell::Fit;
use super::lines::{Heading, Lines};
use super::{collection, List, Rows};
use crate::element::Element;

/// 每一项四边各空多少（逻辑像素）。
const MARGIN: f32 = 4.0;
/// 再扁的全景、再长的截图也按这么宽、这么窄算，画的时候裁掉两头：不然一张占掉一整行，或者窄得看不出是什么。
const WIDEST: f32 = 3.2;
const NARROWEST: f32 = 0.45;
/// 凑不满一行的最多比要的高几倍：再高就不撑满了，右边空着。
const TALLEST: f64 = 1.35;

/// 照片墙怎么排：各项的长宽比（宽除以高），按先后。
pub(super) type Shapes = Rc<[f32]>;

/// 照什么排的：都没变就还是原来那些行。
#[derive(Clone)]
pub(super) struct Asked {
    /// 一行多宽（物理像素）。
    pub(super) width: f64,
    /// 一项连四边的空要多高（逻辑像素）。
    pub(super) height: f64,
    pub(super) scale: f64,
    pub(super) shapes: Shapes,
    /// 各组几项。
    pub(super) groups: Vec<usize>,
}

impl PartialEq for Asked {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.shapes, &other.shapes) && self.same_room(other)
    }
}

impl Asked {
    /// 除了长宽比都一样。
    fn same_room(&self, other: &Self) -> bool {
        (self.width, self.height, self.scale) == (other.width, other.height, other.scale)
            && self.groups == other.groups
    }
}

/// 两份一样长的里，第一个到最后一个不一样的是哪一段。
fn changed(before: &[f32], now: &[f32]) -> Range<usize> {
    let differs = |(before, now): (&f32, &f32)| before != now;
    let Some(first) = before.iter().zip(now).position(differs) else {
        return now.len()..now.len();
    };
    let after = before.iter().zip(now).rev().position(differs);
    first..now.len() - after.expect("有一个不一样")
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Shelf {
    first: usize,
    /// 上边离这一组第一行的上边多远、多高（逻辑像素）。
    top: f64,
    height: f64,
}

pub(super) struct Shelves {
    asked: Asked,
    shelves: Vec<Shelf>,
    /// 各组从第几行起，最后多一个是一共几行。
    groups: Vec<usize>,
    /// 各项的右边，在自己那一行里从零数（物理像素）。
    rights: Vec<u32>,
}

/// `count` 项排成照片墙：第 `i` 项的宽是高的 `shapes[i]` 倍，每行大约 `height` 高（逻辑像素，连着四边的空），正好排满宽。
/// 左右键走一项，上下键走到上一行、下一行离它最近的那一项；其余和 [`super::grid`] 一样。
pub fn wall<S: 'static>(
    height: f32,
    shapes: Rc<[f32]>,
    item: impl Fn(&S, usize) -> Element<S> + 'static,
) -> List<S> {
    let rows = Rows::Items(Rc::new(item));
    List {
        fit: Fit::Framed(MARGIN),
        shapes: Some(Rc::clone(&shapes)),
        ..collection(shapes.len(), height, Some(height), rows)
    }
}

impl<S: 'static> List<S> {
    /// 照片墙排成 `width`（物理像素）宽的各行；照着排的都没变就还是原来那些。
    pub(super) fn shelved_lines(&self, shapes: &Shapes, width: f64, scale: f64) -> Lines {
        let sizes = self.group_sizes();
        let asked = Asked {
            width,
            height: f64::from(self.row_height),
            scale,
            shapes: Rc::clone(shapes),
            groups: match sizes.is_empty() {
                true => vec![self.count],
                false => sizes.clone(),
            },
        };
        let same = self
            .lines
            .shelves()
            .filter(|shelves| shelves.asked == asked);
        let shelves = same.map(Rc::clone).unwrap_or_else(|| {
            let before = self.lines.shelves().map(Rc::as_ref);
            Rc::new(Shelves::new(asked, before))
        });
        let heading = Heading::Line(f64::from(self.title_height()));
        Lines::shelved(
            &sizes,
            self.count,
            f64::from(self.row_height),
            heading,
            shelves,
        )
    }

    /// 描述换了：照片墙照上次的宽当场重排，不等下次排版。一样大的格子第几项在哪乘出来就是，照片墙只有排过的那几项有地方，
    /// 排版之前来的按键会拿新的项去问。换成了别的看法的先排成一列，下次排版再看放得下几列。
    pub(super) fn keep_shelved(&mut self) {
        let Some(before) = self.lines.shelves() else {
            return;
        };
        self.lines = match &self.shapes {
            Some(shapes) => self.shelved_lines(shapes, before.asked.width, before.asked.scale),
            None => self.even_lines(1, Heading::Line(f64::from(self.title_height()))),
        };
    }
}

impl Shelves {
    /// `before` 是上次排的：只有几项的长宽比变了的话，只重排那几行和后面让开的，别的搬过来。
    pub(super) fn new(asked: Asked, before: Option<&Self>) -> Self {
        let before = before.filter(|before| before.asked.same_room(&asked));
        let kept = before.map(|before| (before, changed(&before.asked.shapes, &asked.shapes)));
        let mut shelves = Self {
            shelves: Vec::with_capacity(before.map_or(0, |before| before.shelves.len())),
            groups: Vec::with_capacity(asked.groups.len() + 1),
            rights: Vec::with_capacity(asked.shapes.len()),
            asked,
        };
        let mut first = 0;
        for count in shelves.asked.groups.clone() {
            let items = first..first + count;
            first = items.end;
            shelves.fill(items, kept.as_ref());
        }
        shelves.groups.push(shelves.shelves.len());
        shelves
    }

    /// 排一组。
    fn fill(&mut self, items: Range<usize>, kept: Option<&(&Self, Range<usize>)>) {
        let group = self.groups.len();
        self.groups.push(self.shelves.len());
        let (mut first, mut top) = (items.start, 0.0);
        if let Some((before, changed)) = kept {
            // 一行排到哪还要看后面一项，所以紧挨着变了的那一项的也重排。
            let rows = before.rows(group);
            let same = before.shelves[rows.clone()]
                .partition_point(|shelf| shelf.first < changed.start)
                .saturating_sub(1);
            let same = rows.start..rows.start + same;
            self.carry(before, same.clone(), 0.0);
            if let Some(last) = same.last() {
                (first, top) = (before.row_items(last).end, before.row_span(last).1);
            }
        }
        while first < items.end {
            if let Some((before, changed)) = kept {
                let row = before.row_of(first);
                // 变了的排完了，又从原来某一行的开头接着：后面的都和原来一样，只是高低挪了。
                if first >= changed.end && before.shelves[row].first == first {
                    let lower = top - before.shelves[row].top;
                    self.carry(before, row..before.rows(group).end, lower);
                    return;
                }
            }
            let (end, height) = self.row_from(first, items.end);
            self.shelve(first..end, height, &mut top);
            first = end;
        }
    }

    /// 原来的 `rows` 这几行搬过来，往下挪 `lower`。
    fn carry(&mut self, before: &Self, rows: Range<usize>, lower: f64) {
        let (Some(first), Some(last)) = (rows.clone().next(), rows.clone().last()) else {
            return;
        };
        let items = before.row_items(first).start..before.row_items(last).end;
        self.rights.extend_from_slice(&before.rights[items]);
        let moved = before.shelves[rows].iter().map(|shelf| Shelf {
            top: shelf.top + lower,
            ..*shelf
        });
        self.shelves.extend(moved);
    }

    /// 从第 `first` 项起的一行排到哪一项前面（最多到 `end`）、多高（物理像素，不算四边的空）：放进来以后这一行矮过了要的，
    /// 就在它前面、后面两处断开里挑高更接近的。
    fn row_from(&self, first: usize, end: usize) -> (usize, f64) {
        let wanted = self.wanted();
        let gap = 2.0 * self.margin();
        let (mut across, mut room) = (0.0, self.asked.width);
        for item in first..end {
            let without = across;
            across += shape(self.asked.shapes[item]);
            room -= gap;
            if room.max(1.0) > wanted * across {
                continue;
            }
            let without = self.photo_height(item - first, without);
            let with = self.photo_height(item + 1 - first, across);
            return match without * with < wanted * wanted {
                true => (item, without),
                false => (item + 1, with),
            };
        }
        // 剩下的几项差一点就满的撑满，差得多的照要的高排，右边空着。
        let filled = self.photo_height(end - first, across);
        match filled <= wanted * TALLEST {
            true => (end, filled),
            false => (end, wanted),
        }
    }

    /// 照片要多高（物理像素，不算四边的空）。
    fn wanted(&self) -> f64 {
        (self.asked.height - 2.0 * f64::from(MARGIN)) * self.asked.scale
    }

    /// `count` 项的宽一共是高的 `across` 倍，正好排满一行时多高（物理像素，不算四边的空）。一项都没有时没有上限。
    fn photo_height(&self, count: usize, across: f64) -> f64 {
        let gaps = 2.0 * self.margin() * count as f64;
        (self.asked.width - gaps).max(1.0) / across
    }

    fn margin(&self) -> f64 {
        (f64::from(MARGIN) * self.asked.scale).round()
    }

    /// 放好一行：`items` 这几项，`height` 高（物理像素，不算四边的空）。
    fn shelve(&mut self, items: Range<usize>, height: f64, top: &mut f64) {
        let height = height.min(self.wanted() * TALLEST).max(1.0);
        let (margin, scale) = (self.margin(), self.asked.scale);
        let mut right = 0.0;
        for item in items.clone() {
            right += height * shape(self.asked.shapes[item]) + 2.0 * margin;
            // 都是正的，加一半再去尾就是四舍五入：几万项里这一步不去调函数。
            self.rights.push((right + 0.5) as u32);
        }
        let height = (height.round() + 2.0 * margin) / scale;
        self.shelves.push(Shelf {
            first: items.start,
            top: *top,
            height,
        });
        *top += height;
    }

    /// 第 `group` 组是第几行到第几行。
    pub(super) fn rows(&self, group: usize) -> Range<usize> {
        self.groups[group]..self.groups[group + 1]
    }

    /// 第 `row` 行的上下边（逻辑像素，离这一组第一行的上边）。
    pub(super) fn row_span(&self, row: usize) -> (f64, f64) {
        let shelf = &self.shelves[row];
        (shelf.top, shelf.top + shelf.height)
    }

    /// 第 `row` 行的那几项。
    pub(super) fn row_items(&self, row: usize) -> Range<usize> {
        let next = self.shelves.get(row + 1);
        self.shelves[row].first..next.map_or(self.rights.len(), |next| next.first)
    }

    /// 第 `item` 项在第几行。
    pub(super) fn row_of(&self, item: usize) -> usize {
        self.shelves.partition_point(|shelf| shelf.first <= item) - 1
    }

    /// `rows` 里盖着 `y`（离这一组第一行的上边，逻辑像素）的那一行，在它们下面的算最后一行。
    pub(super) fn row_at(&self, rows: Range<usize>, y: f64) -> usize {
        let shelves = &self.shelves[rows.clone()];
        let above = shelves.partition_point(|shelf| shelf.top <= y);
        rows.start + above.saturating_sub(1)
    }

    /// 第 `item` 项的左右边（物理像素）。
    pub(super) fn across(&self, item: usize) -> (f64, f64) {
        let opens = self.shelves[self.row_of(item)].first == item;
        let left = if opens { 0 } else { self.rights[item - 1] };
        (f64::from(left), f64::from(self.rights[item]))
    }

    /// `items`（同一行的）里盖着 `x`（物理像素）的那一项；最右边一项外面的没有。
    pub(super) fn item_at(&self, items: Range<usize>, x: f64) -> Option<usize> {
        let rights = &self.rights[items.clone()];
        let item = items.start + rights.partition_point(|right| f64::from(*right) <= x);
        items.contains(&item).then_some(item)
    }
}

/// 算进一行里的长宽比。
fn shape(shape: f32) -> f64 {
    f64::from(shape.clamp(NARROWEST, WIDEST))
}

#[cfg(test)]
mod tests {
    use super::{Asked, Shelves, MARGIN, TALLEST};

    const WIDTH: f64 = 1000.0;
    const HEIGHT: f64 = 208.0;

    fn shelves(shapes: &[f32], groups: &[usize]) -> Shelves {
        relaid(None, shapes, groups)
    }

    fn relaid(before: Option<&Shelves>, shapes: &[f32], groups: &[usize]) -> Shelves {
        let asked = Asked {
            width: WIDTH,
            height: HEIGHT,
            scale: 1.0,
            shapes: shapes.into(),
            groups: groups.to_vec(),
        };
        Shelves::new(asked, before)
    }

    /// 各行的那几项。
    fn rows(shelves: &Shelves) -> Vec<std::ops::Range<usize>> {
        (0..shelves.shelves.len())
            .map(|row| shelves.row_items(row))
            .collect()
    }

    #[test]
    fn every_full_row_reaches_both_edges_and_keeps_each_picture_in_its_own_shape() {
        let shapes: Vec<f32> = (0..200)
            .map(|index| [1.5, 0.67, 1.0, 1.78, 2.4, 0.56][index * 7 % 6])
            .collect();
        let wall = shelves(&shapes, &[shapes.len()]);
        let rows = rows(&wall);
        let (_, full) = rows.split_last().expect("有好几行");
        for (row, items) in full.iter().enumerate() {
            let (top, bottom) = wall.row_span(row);
            let height = bottom - top - 2.0 * f64::from(MARGIN);
            assert!((150.0..270.0).contains(&height), "第 {row} 行高 {height}");
            assert_eq!(wall.across(items.end - 1).1, WIDTH, "第 {row} 行排满了");
            for item in items.clone() {
                let (left, right) = wall.across(item);
                let width = right - left - 2.0 * f64::from(MARGIN);
                let off = width - height * f64::from(shapes[item]);
                assert!(off.abs() < 2.0, "第 {item} 项宽差了 {off}");
            }
        }
        assert_eq!(rows.iter().map(|row| row.len()).sum::<usize>(), 200);
    }

    /// 后面的才知道长宽比，前面的不跟着动。
    #[test]
    fn what_comes_later_never_moves_what_is_above() {
        let mut shapes = vec![1.5_f32; 60];
        let before = shelves(&shapes, &[60]);
        shapes[40..].fill(0.6);
        let after = shelves(&shapes, &[60]);
        let whole = before.row_of(38);
        for row in 0..whole {
            assert_eq!(before.row_items(row), after.row_items(row));
            assert_eq!(before.row_span(row), after.row_span(row));
        }
    }

    /// 只重排变了的那几行，和从头排的一样。
    #[test]
    fn laying_only_what_changed_ends_up_like_laying_everything() {
        let some = [1.5, 0.67, 1.0, 1.78, 2.4, 0.56, 3.1];
        let mut shapes: Vec<f32> = (0..400).map(|index| some[index * 5 % 7]).collect();
        for groups in [&[400][..], &[3, 190, 0, 207], &[1; 400]] {
            let mut before = shelves(&shapes, groups);
            for (round, changed) in [0..1, 399..400, 2..5, 150..250, 192..194, 0..400, 7..7]
                .into_iter()
                .enumerate()
            {
                for item in changed.clone() {
                    shapes[item] = some[(item + round) % 7];
                }
                let after = relaid(Some(&before), &shapes, groups);
                let afresh = shelves(&shapes, groups);
                assert_eq!(
                    after.shelves,
                    afresh.shelves,
                    "{changed:?} {}",
                    groups.len()
                );
                assert_eq!(after.groups, afresh.groups);
                assert_eq!(after.rights, afresh.rights);
                before = after;
            }
        }
    }

    /// 凑不满一行的照要的高排，不拉得老高；每组另起一行。
    #[test]
    fn a_few_leftovers_are_not_blown_up_to_fill_the_row() {
        let wall = shelves(&[1.0, 1.0, 1.5], &[2, 1]);
        assert_eq!(rows(&wall), [0..2, 2..3]);
        assert_eq!((wall.rows(0), wall.rows(1)), (0..1, 1..2));
        assert_eq!(wall.row_span(0), (0.0, HEIGHT));
        assert_eq!(wall.row_span(1), (0.0, HEIGHT), "每组从零数");
        assert_eq!(wall.across(1), (208.0, 416.0));
    }

    /// 一长条全景自己占一行也不会矮成一条线，窄长的截图不会高得占满屏。
    #[test]
    fn extreme_shapes_are_reined_in() {
        let wall = shelves(&[40.0, 0.01, 40.0, 1.0], &[4]);
        for row in 0..wall.shelves.len() {
            let (top, bottom) = wall.row_span(row);
            let height = bottom - top;
            assert!(height > 120.0 && height <= HEIGHT * TALLEST, "{height}");
        }
        assert!(wall.rights.iter().all(|right| f64::from(*right) <= WIDTH));
    }

    #[test]
    fn a_point_finds_the_picture_under_it() {
        let wall = shelves(&[1.0, 1.0, 1.5], &[3]);
        assert_eq!(wall.item_at(0..3, 0.0), Some(0));
        assert_eq!(wall.item_at(0..3, 208.0), Some(1));
        assert_eq!(wall.item_at(0..3, 900.0), None);
        assert_eq!(wall.row_at(0..1, 5000.0), 0);
    }
}
