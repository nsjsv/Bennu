//! 拖着换位置的一排（横的、竖的都是）里各个画在哪：拖着的跟着指针、出不了这一排，别的滑开让位；放下以后都从
//! 画着的地方滑到新位置。只算沿着排的那个方向，都是物理像素、离这一排的开头多远。

use tondo::{Spring, SpringParams};

use super::reorder::DRAG_THRESHOLD;
use crate::element::Key;
use crate::widget::Change;

pub(super) struct Slide {
    /// 每个排好的开头和长短。
    slots: Vec<(f32, f32)>,
    /// 各个的 key（[`Self::arrange_keyed`] 给的；没给过是空的）：应用自己换了先后时认得出谁是谁。
    keys: Vec<Key>,
    gap: f32,
    /// 每个画在离排好的位置多远：让位、放下时顺着滑。
    shifts: Vec<Spring>,
    grab: Option<Grab>,
    /// 浮起来的是第几个：拖着的那个，放下后它落位、卡片淡掉的这一会儿还是它。
    carried: Option<usize>,
    /// 底下的卡片浮起来了几成。
    lift: Spring,
    painted: (Vec<i32>, i32),
}

/// 按住的那一个。
#[derive(Clone, Copy, Debug)]
struct Grab {
    index: usize,
    /// 按下时、现在指针在哪。
    from: f64,
    at: f64,
    stage: Stage,
}

/// 按住以后走到了哪一步。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    /// 还没挪过手抖的距离。
    Pressed,
    Dragging,
    /// 指针不沿着这一排走了：它回自己的位置上，别的不让位。
    Held,
}

/// 按住的松开了。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Released {
    /// 没拖开过：只是点了一下。
    Pressed(usize),
    /// 拖开了又放回原处。
    Returned,
    /// 从第几个挪到第几个（挪好以后的序号）。
    Moved { from: usize, to: usize },
}

impl Slide {
    pub(super) fn new() -> Self {
        Self {
            slots: Vec::new(),
            keys: Vec::new(),
            gap: 0.0,
            shifts: Vec::new(),
            grab: None,
            carried: None,
            lift: Spring::new(0.0, SpringParams::FADE),
            painted: (Vec::new(), 0),
        }
    }

    /// 按各个的长短一个挨一个排一遍。返回一共多长。
    pub(super) fn lay(&mut self, lengths: impl IntoIterator<Item = f32>, gap: f32) -> f32 {
        let mut start = 0.0;
        let after = |length: f32| {
            let slot = (start, length);
            start += length + gap;
            slot
        };
        self.arrange(lengths.into_iter().map(after).collect(), gap);
        (start - gap).max(0.0)
    }

    /// 同 [`Self::arrange`]，各个是 `keys`：不是拖的、应用自己换了先后（别处的东西插进来、从中间挪走）时，还在的从画着的
    /// 地方滑到新位置。
    pub(super) fn arrange_keyed(&mut self, keys: Vec<Key>, slots: Vec<(f32, f32)>, gap: f32) {
        let drawn: Vec<(Key, f32)> = (self.keys.iter().enumerate())
            .map(|(index, key)| (*key, self.drawn(index)))
            .collect();
        let stayed = |order: &[Key], others: &[Key]| -> Vec<Key> {
            let both = order.iter().filter(|key| others.contains(key));
            both.copied().collect()
        };
        let rearranged = stayed(&self.keys, &keys) != stayed(&keys, &self.keys);
        self.arrange(slots, gap);
        if rearranged && self.grab.is_none() {
            for (index, key) in keys.iter().enumerate() {
                if let Some((_, was)) = drawn.iter().find(|(before, _)| before == key) {
                    self.shifts[index] = sliding_from(was - self.slots[index].0);
                }
            }
        }
        self.keys = keys;
    }

    /// 各个就排在 `slots`（开头、长短），一个挨一个隔 `gap`；正撑开、收着的旁边隔得不一样。拖着的话定下谁让开。
    pub(super) fn arrange(&mut self, slots: Vec<(f32, f32)>, gap: f32) {
        self.gap = gap;
        self.slots = slots;
        let count = self.slots.len();
        self.shifts
            .resize(count, Spring::new(0.0, SpringParams::MOTION));
        // 按着的时候少了几个，按着的那个可能已经没了。
        self.grab = self.grab.filter(|grab| grab.index < count);
        self.carried = self.carried.filter(|index| *index < count);
        let dragging = self.dragging();
        if let Some(grab) = dragging {
            self.carried = Some(grab.index);
            let target = self.target(&grab);
            for index in 0..count {
                let distance = self.yield_distance(grab.index, target, index);
                self.shifts[index].set_target(f64::from(distance));
            }
        }
        self.lift
            .set_target(f64::from(u8::from(dragging.is_some())));
        if dragging.is_none() && self.lift.is_settled() {
            self.carried = None;
        }
    }

    pub(super) fn count(&self) -> usize {
        self.slots.len()
    }

    /// 第 `index` 个排在哪、多长：不算正在滑的、拖着的。
    pub(super) fn slot(&self, index: usize) -> (f32, f32) {
        self.slots[index]
    }

    /// 第 `index` 个画在哪。
    pub(super) fn drawn(&self, index: usize) -> f32 {
        let dragged = match self.dragging() {
            Some(grab) if grab.index == index => self.dragged_offset(&grab),
            _ => 0.0,
        };
        self.slots[index].0 + dragged + self.shifts[index].value() as f32
    }

    /// 画着的地方盖着 `at` 的是第几个。
    pub(super) fn index_at(&self, at: f32) -> Option<usize> {
        (0..self.slots.len()).find(|index| {
            let start = self.drawn(*index);
            (start..start + self.slots[*index].1).contains(&at)
        })
    }

    /// 没浮起来的各个画着的开头和结尾。
    pub(super) fn resting(&self) -> impl Iterator<Item = (f32, f32)> + '_ {
        (0..self.slots.len())
            .filter(|index| self.carried != Some(*index))
            .map(|index| {
                let start = self.drawn(index);
                (start, start + self.slots[index].1)
            })
    }

    pub(super) fn carried(&self) -> Option<usize> {
        self.carried
    }

    /// 浮起来了几成（0..1）。
    pub(super) fn lift(&self) -> f32 {
        self.lift.value().clamp(0.0, 1.0) as f32
    }

    /// 在滑、在浮起：排版时才定下的，要有人推。
    pub(super) fn is_moving(&self) -> bool {
        !self.lift.is_settled() || self.shifts.iter().any(|shift| !shift.is_settled())
    }

    pub(super) fn press(&mut self, index: usize, at: f64) {
        self.grab = Some(Grab {
            index,
            from: at,
            at,
            stage: Stage::Pressed,
        });
    }

    /// 按着第几个。
    pub(super) fn grabbed(&self) -> Option<usize> {
        self.grab.map(|grab| grab.index)
    }

    /// 按着的时候指针挪到了 `at`，返回要不要重排；没按着时没有。停着的（[`Self::hold_back`]）接着拖，从现在画的地方
    /// 滑到指针底下。
    pub(super) fn drag(&mut self, at: f64, scale: f32) -> Option<Change> {
        let grab = self.grab.as_mut()?;
        grab.at = at;
        let moved = (at - grab.from).abs() >= DRAG_THRESHOLD * f64::from(scale);
        match grab.stage {
            Stage::Pressed if !moved => return Some(Change::NONE),
            Stage::Pressed | Stage::Dragging => grab.stage = Stage::Dragging,
            Stage::Held => {
                grab.stage = Stage::Dragging;
                let grab = *grab;
                let behind = self.shifts[grab.index].value() as f32;
                self.shifts[grab.index] = sliding_from(behind - self.dragged_offset(&grab));
            }
        }
        Some(Change::LAYOUT)
    }

    /// 还按着，但指针不沿着这一排走了：它滑回自己的位置，别的也都回来，松手不换顺序。
    pub(super) fn hold_back(&mut self) -> Option<Change> {
        let grab = self.grab?;
        if grab.stage != Stage::Held {
            let left = self.drawn(grab.index) - self.slots[grab.index].0;
            self.shifts[grab.index] = sliding_from(left);
            for shift in &mut self.shifts {
                shift.set_target(0.0);
            }
            self.grab = Some(Grab {
                stage: Stage::Held,
                ..grab
            });
        }
        Some(Change::LAYOUT)
    }

    /// 不拖了，还按着也不再跟：都滑回自己的位置。没拖开过时不算，返回假。
    pub(super) fn cancel(&mut self) -> bool {
        if (self.grab).is_none_or(|grab| grab.stage == Stage::Pressed) {
            return false;
        }
        self.hold_back();
        self.grab = None;
        true
    }

    /// 松开：本来就没按着时没有。挪了位置时各个的位移已经按新顺序算好，调用方跟着把顺序改掉。
    pub(super) fn release(&mut self) -> Option<Released> {
        let grab = self.grab?;
        let left = self.drawn(grab.index) - self.slots[grab.index].0;
        self.grab = None;
        match grab.stage {
            Stage::Pressed => return Some(Released::Pressed(grab.index)),
            Stage::Held => return Some(Released::Returned),
            Stage::Dragging => {}
        }
        let to = self.target(&grab);
        self.carried = Some(to);
        if to == grab.index {
            self.shifts[to] = sliding_from(left);
            return Some(Released::Returned);
        }
        self.settle_moved(grab.index, to, left);
        Some(Released::Moved {
            from: grab.index,
            to,
        })
    }

    /// 推进动画：要不要重排、还在不在动。
    pub(super) fn step(&mut self, seconds: f64) -> (Change, bool) {
        for shift in &mut self.shifts {
            shift.step(seconds);
        }
        self.lift.step(seconds);
        let painted = (
            self.shifts
                .iter()
                .map(|shift| shift.value().round() as i32)
                .collect(),
            (self.lift.value() * 255.0).round() as i32,
        );
        let change = Change::layout_if(&self.painted, &painted);
        self.painted = painted;
        (change, self.is_moving())
    }

    fn dragging(&self) -> Option<Grab> {
        self.grab.filter(|grab| grab.stage == Stage::Dragging)
    }

    /// 指针把拖着的带离排好的位置多远：出不了这一排。
    fn dragged_offset(&self, grab: &Grab) -> f32 {
        let (start, length) = self.slots[grab.index];
        let end = self
            .slots
            .last()
            .map_or(0.0, |(start, length)| start + length);
        ((grab.at - grab.from) as f32).clamp(-start, end - start - length)
    }

    /// 拖着的现在该落在第几个位置：盖住了旁边那个，盖住的有两个里短的那个的一半，就和它换。只看一半自己的话，很宽的
    /// 那个（列表的名称列）要拖过它大半才换得过去。
    fn target(&self, grab: &Grab) -> usize {
        let (start, length) = self.slots[grab.index];
        let start = start + self.dragged_offset(grab);
        let end = start + length;
        let half = |other: f32| other.min(length) / 2.0;
        let before = self.slots[..grab.index]
            .iter()
            .rposition(|(left, other)| start >= left + other - half(*other))
            .map_or(0, |passed_by| passed_by + 1);
        let after = self.slots[grab.index + 1..]
            .iter()
            .take_while(|(left, other)| end > left + half(*other))
            .count();
        before + after
    }

    /// 拖着第 `dragged` 个、它要落在 `target` 时，第 `index` 个该让开多远。
    fn yield_distance(&self, dragged: usize, target: usize, index: usize) -> f32 {
        let step = self.slots[dragged].1 + self.gap;
        if dragged < target && (dragged + 1..=target).contains(&index) {
            -step
        } else if target < dragged && (target..dragged).contains(&index) {
            step
        } else {
            0.0
        }
    }

    /// 第 `from` 个挪到了 `to`：各个的位移换成按新顺序算，从现在画的地方滑到新位置。
    fn settle_moved(&mut self, from: usize, to: usize, dragged: f32) {
        let mut placed: Vec<(f32, f32)> = self
            .slots
            .iter()
            .zip(&self.shifts)
            .map(|((start, length), shift)| (start + shift.value() as f32, *length))
            .collect();
        placed[from].0 = self.slots[from].0 + dragged;
        let moved = placed.remove(from);
        placed.insert(to, moved);
        // 列头不给 key。
        if !self.keys.is_empty() {
            let key = self.keys.remove(from);
            self.keys.insert(to, key);
        }
        let mut start = 0.0;
        for (index, (drawn, length)) in placed.into_iter().enumerate() {
            self.shifts[index] = sliding_from(drawn - start);
            self.slots[index] = (start, length);
            start += length + self.gap;
        }
    }
}

/// 从离排好的位置 `offset` 远的地方滑回去。
fn sliding_from(offset: f32) -> Spring {
    let mut shift = Spring::new(f64::from(offset), SpringParams::MOTION);
    shift.set_target(0.0);
    shift
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 窄的拖到很宽的旁边，盖住自己的一半就换；宽的拖到窄的旁边，盖住窄的一半就换。
    #[test]
    fn a_neighbour_gives_way_once_half_of_the_shorter_one_is_covered() {
        let dragged = |from: usize, by: f64| {
            let mut slide = Slide::new();
            slide.lay([1000.0, 100.0], 0.0);
            slide.press(from, 500.0);
            slide.drag(500.0 + by, 1.0);
            slide.release()
        };
        let moved = |from, to| Some(Released::Moved { from, to });
        assert_eq!(dragged(1, -45.0), Some(Released::Returned));
        assert_eq!(dragged(1, -55.0), moved(1, 0));
        assert_eq!(dragged(0, 45.0), Some(Released::Returned));
        assert_eq!(dragged(0, 55.0), moved(0, 1));
    }

    /// 指针拉出这一排、又拉回来：它从画着的地方滑回去、滑过来，不跳。
    #[test]
    fn being_held_back_and_dragged_on_starts_from_where_it_is_drawn() {
        let mut slide = Slide::new();
        slide.lay([100.0, 100.0, 100.0], 0.0);
        slide.press(0, 50.0);
        slide.drag(110.0, 1.0);
        assert_eq!(slide.drawn(0), 60.0);
        slide.hold_back();
        assert_eq!(slide.drawn(0), 60.0);
        for _ in 0..600 {
            slide.step(1.0 / 60.0);
        }
        assert_eq!(slide.drawn(0), 0.0);
        slide.drag(130.0, 1.0);
        assert_eq!(slide.drawn(0), 0.0);
        slide.hold_back();
        assert_eq!(slide.release(), Some(Released::Returned));
    }
}
