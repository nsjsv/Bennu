//! 拖着换位置的一排（横的、竖的都是）里各个画在哪：拖着的跟着指针、出不了这一排，别的滑开让位；放下以后都从
//! 画着的地方滑到新位置。只算沿着排的那个方向，都是物理像素、离这一排的开头多远。

use tondo::{Spring, SpringParams};

use super::reorder::{nearest, DRAG_THRESHOLD};
use crate::widget::Change;

pub(super) struct Slide {
    /// 每个排好的开头和长短。
    slots: Vec<(f32, f32)>,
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
    /// 挪开过手抖的距离，在拖了。
    dragging: bool,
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
            gap: 0.0,
            shifts: Vec::new(),
            grab: None,
            carried: None,
            lift: Spring::new(0.0, SpringParams::FADE),
            painted: (Vec::new(), 0),
        }
    }

    /// 按各个的长短排一遍，拖着的话定下谁让开。返回一共多长。
    pub(super) fn lay(&mut self, lengths: impl IntoIterator<Item = f32>, gap: f32) -> f32 {
        self.gap = gap;
        self.slots.clear();
        let mut start = 0.0;
        for length in lengths {
            self.slots.push((start, length));
            start += length + gap;
        }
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
        (start - gap).max(0.0)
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
        let offset = match self.dragging() {
            Some(grab) if grab.index == index => self.dragged_offset(&grab),
            _ => self.shifts[index].value() as f32,
        };
        self.slots[index].0 + offset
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

    pub(super) fn is_dragging(&self) -> bool {
        self.dragging().is_some()
    }

    pub(super) fn press(&mut self, index: usize, at: f64) {
        self.grab = Some(Grab {
            index,
            from: at,
            at,
            dragging: false,
        });
    }

    /// 按着的时候指针挪到了 `at`，返回要不要重排；没按着时没有。
    pub(super) fn drag(&mut self, at: f64, scale: f32) -> Option<Change> {
        let grab = self.grab.as_mut()?;
        grab.at = at;
        grab.dragging |= (at - grab.from).abs() >= DRAG_THRESHOLD * f64::from(scale);
        Some(match grab.dragging {
            true => Change::LAYOUT,
            false => Change::NONE,
        })
    }

    /// 松开：本来就没按着时没有。挪了位置时各个的位移已经按新顺序算好，调用方跟着把顺序改掉。
    pub(super) fn release(&mut self) -> Option<Released> {
        let grab = self.grab.take()?;
        if !grab.dragging {
            return Some(Released::Pressed(grab.index));
        }
        let to = self.target(&grab);
        let dragged = self.dragged_offset(&grab);
        self.carried = Some(to);
        if to == grab.index {
            self.shifts[to] = sliding_from(dragged);
            return Some(Released::Returned);
        }
        self.settle_moved(grab.index, to, dragged);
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
        self.grab.filter(|grab| grab.dragging)
    }

    /// 拖着的离排好的位置多远：跟着指针，出不了这一排。
    fn dragged_offset(&self, grab: &Grab) -> f32 {
        let (start, length) = self.slots[grab.index];
        let end = self
            .slots
            .last()
            .map_or(0.0, |(start, length)| start + length);
        ((grab.at - grab.from) as f32).clamp(-start, end - start - length)
    }

    /// 拖着的现在该落在第几个位置：放到第几个时它的开头离现在画的地方最近（[`nearest`]）。
    fn target(&self, grab: &Grab) -> usize {
        let drawn = self.slots[grab.index].0 + self.dragged_offset(grab);
        // 放到第 n 个时它的开头：前面 n 个（不算它自己）连同间隔多长。
        let mut start = 0.0;
        let mut slots = vec![(0, start)];
        let rest = self
            .slots
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != grab.index);
        for (position, (_, (_, length))) in rest.enumerate() {
            start += length + self.gap;
            slots.push((position + 1, start));
        }
        nearest(slots, drawn)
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
