//! 条目换位置会动：换排序、展开收起、列表↔网格以后，换之前、之后都看得见的条目从原来画的地方一路滑到新的
//! 地方，同时出发同时到（错开出发试过，显得慢）。另一头在看得见的地方外面的（进来的、出去的）没法一路走
//! 过去（可能在一万行外），先朝自己要去的地方走一段、淡出，再在新位置从自己来的方向走一段、淡入，要走得
//! 越远这一段越长（列表里最多三行）。中途又变了，从现在画的地方、现在的浓淡接着走。
//!
//! 条目占的那一格（选中的底色贴着它）位置、大小一起变；里面的内容一出发就按新的大小排，只走位置：列表↔
//! 网格时一行和一格差得多，内容跟着大小插值会挤变形（一行的几列挤进窄格、格子压成一行高），看着不像同一个
//! 东西挪了地方。内容里两种样子都有的（图标、名字）用 [`crate::morph`] 标上，自己一路变大小。
//!
//! 展开、收起（中间插进、拿掉连着的一段）像拉抽屉：里面的几行从上面那一行底下滑出来，和下面的行一起往下走；收起时
//! 一起原路回去，条目没了的格子留着原来的样子，缩回去才拿掉（2026-12-22 用户：「展开的效果能不能再丝滑一些」：原来插进来的
//! 等走过一半才淡入，前一半空着一块；收起时里面的马上没了）。走多远最多到看得见的底边，展开几百行也走得匀。
//!
//! 每次排版记下这一次的摆法（顺序、各行在哪、格多宽行多高、看得见哪一段）和每个条目画在哪；下次排版和
//! 新的比，排列变了才动：描述里换了显示方式（列表↔网格、行高、分组），或者看得见的位置上换了条目。只是
//! 滚动、改了宽度（拖侧栏、拖列宽、窗口变大）都不算：那些跟着就变，动起来反而拖着。后面多了条目，读目录读到一半的
//! 也不算；原来就列全了的（[`List::complete`]）才是新来的，和插在中间的一样淡入。
//!
//! 原来、现在排第几只按看得见的条目问（[`Order`]）：进来的问旧顺序它原来排第几（从哪边来），出去的问
//! 新顺序它现在排第几（往哪边去）。

use std::any::Any;
use std::collections::HashMap;
use std::hash::Hash;
use std::ops::Range;
use std::rc::Rc;

use tondo::Rect;

use super::band::NOSE;
use super::lines::Lines;
use super::trip::{Mouth, Path, Placed, Spot, Trip};
use super::weave::{Strand, Weave};
use super::List;
use crate::element::{hash_key, Key};
use crate::tree::NodeId;
use crate::widget::LayoutCx;

/// 进出的条目淡出、淡入时朝目标走要走的这么多，最多 `FARTHEST`（逻辑像素，列表里三行），最少 `NEAREST`；
/// 网格的格子高，也按像素算，不按格数。各走各的，相邻两行越挨越近：要走的按到边上算，相邻两个差一行，走的
/// 差四分之一行。
const SHARE: f64 = 0.25;
const FARTHEST: f64 = 84.0;
const NEAREST: f64 = 16.0;
/// 这次排版排列怎么变了。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Rearrangement {
    /// 只是滚动、改了宽度、接着往下读：跟着就变，不动。
    Unchanged,
    /// 换了顺序、插了删了。
    Reordered,
    /// 展开、收起。
    Folded(Fold),
    /// 换了显示方式（列表↔网格、行高、分组）：光标那一项留在原来的高度。
    Restyled,
    /// 头一次排，是整块从另一种控件换过来的（分栏换成列表）。
    Arrived,
}

/// 从第 `at` 个起插进来（`opening`）、拿掉了连着的 `len` 个，别的先后没变。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Fold {
    at: usize,
    len: usize,
    opening: bool,
}

impl Fold {
    /// 插进来的正好是网格里展开的这一段。
    pub(super) fn opened(&self, slots: &Range<usize>) -> bool {
        self.opening && *slots == (self.at..self.at + self.len)
    }

    /// 第 `index` 个是插进来的。
    pub(super) fn brings_in(&self, index: usize) -> bool {
        self.opening && (self.at..self.at + self.len).contains(&index)
    }
}

/// 往外走的条目在哪：现在排第几，或者已经没有了。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Seat {
    At(usize),
    Gone,
}

/// 条目的顺序（[`super::List::order`]）：第几个是哪个条目、某个条目排第几，都只看描述时那份顺序（应用
/// 捕获进来的），不看应用状态：旧描述里的还能回答原来的顺序。
#[derive(Clone)]
pub(super) struct Order {
    key: Rc<dyn Fn(usize) -> Key>,
    identity: Rc<dyn Fn(usize) -> Box<dyn Any>>,
    position: PositionOf,
}

/// 某个条目（应用的键，类型擦掉了）排第几。
type PositionOf = Rc<dyn Fn(&dyn Any) -> Option<usize>>;

impl Order {
    pub(super) fn new<K: Hash + 'static>(
        key_of: impl Fn(usize) -> K + 'static,
        position_of: impl Fn(&K) -> Option<usize> + 'static,
    ) -> Self {
        let key_of = Rc::new(key_of);
        let hashed = Rc::clone(&key_of);
        Self {
            key: Rc::new(move |index| hash_key(&hashed(index))),
            identity: Rc::new(move |index| Box::new(key_of(index)) as Box<dyn Any>),
            position: Rc::new(move |key| key.downcast_ref::<K>().and_then(&position_of)),
        }
    }

    pub(super) fn key(&self, index: usize) -> Key {
        (self.key)(index)
    }

    /// 换成按格算的：第几格放的是第几个条目按 `weave`。
    pub(super) fn woven(&self, weave: &Rc<Weave>) -> Self {
        let (key, identity) = (Rc::clone(&self.key), Rc::clone(&self.identity));
        let position = Rc::clone(&self.position);
        let [of_key, of_identity, of_position] = [weave, weave, weave].map(Rc::clone);
        Self {
            key: Rc::new(move |slot| key(of_key.item(slot))),
            identity: Rc::new(move |slot| identity(of_identity.item(slot))),
            position: Rc::new(move |key| position(key).map(|item| of_position.slot(item))),
        }
    }

    /// 这份顺序里第 `index` 个条目在 `other` 那份里排第几（那里没有了是 `None`）。
    fn position_in(&self, index: usize, other: &Order) -> Option<usize> {
        (other.position)(&*(self.identity)(index))
    }
}

/// 第 `index` 个条目的键：给了顺序按顺序，没给按第几个。
pub(super) fn key_at(order: Option<&Order>, index: usize) -> Key {
    order.map_or(index as Key, |order| order.key(index))
}

/// `index` 在 `from` 那份顺序里的条目在 `to` 那份（`count` 项）里排第几，没有了就没有：都没给顺序的按第几个认。
fn moved_to(
    index: usize,
    from: Option<&Order>,
    (to, count): (Option<&Order>, usize),
) -> Option<usize> {
    let now = match (from, to) {
        (Some(from), Some(to)) => from.position_in(index, to),
        (None, None) => Some(index),
        _ => None,
    };
    now.filter(|now| *now < count)
}

/// 一种摆法：顺序、各行在哪、格多宽行多高（物理像素）、看得见内容里的哪一段。
#[derive(Clone)]
pub(super) struct Arrangement {
    pub(super) order: Option<Order>,
    pub(super) lines: Lines,
    pub(super) count: usize,
    /// 列全了（[`List::complete`]）。
    pub(super) complete: bool,
    pub(super) cell: f64,
    pub(super) row: f64,
    pub(super) unit: f64,
    pub(super) view: (f64, f64),
    /// 看得见的那一段在列表里从多高开始（物理像素）：上面钉着列头时是列头的高。
    pub(super) top: f64,
    /// 横着从多远开始（物理像素）：竖着一列列排的，组名在各列上面让出来的那一条。
    pub(super) beside: f64,
}

impl Arrangement {
    /// 第 `index` 个条目在内容里的矩形（物理像素）。
    pub(super) fn rect(&self, index: usize) -> Rect {
        let slot = self.lines.slot(index);
        Rect::from_edges(
            (slot.left * self.cell).round() as i32,
            (slot.top * self.unit).round() as i32,
            (slot.right * self.cell).round() as i32,
            (slot.bottom * self.unit).round() as i32,
        )
    }
}

impl Arrangement {
    /// 内容里的 `rect` 在看得见的那一段里的位置（左上角，物理像素）。
    fn on_screen(&self, rect: Rect) -> (f64, f64) {
        (f64::from(rect.x), f64::from(rect.y) - self.view.0)
    }
}

/// `rect` 的左上角：进出的条目一路只走位置。
fn corner(rect: Rect) -> (i32, i32) {
    (rect.x, rect.y)
}

/// 换了样子还留在屏幕上原来高度的那一项：现在排第几，上次画在内容里多高、那时看得见的从多高起（物理像素）。
pub(super) struct Anchor {
    pub(super) index: usize,
    pub(super) was_at: f64,
    pub(super) seen_from: f64,
}

/// 条目换位置的动画。
#[derive(Default)]
pub(super) struct Motion {
    /// 上次排版画在哪，看得见的和往外走的都有。
    placed: Vec<Placed>,
    trips: HashMap<Key, Trip>,
    /// 往外走的：键、在现在的顺序里排第几（按它生成、按它摆）。按子控件的先后，走完丢掉。
    pub(super) leaving: Vec<(Key, Seat)>,
    /// 抽屉这一趟走多远（物理像素）。
    drawer: i32,
    /// 上次排版的摆法。
    shown: Option<Arrangement>,
    /// 描述里换了显示方式，下次排版条目从原来的地方走过去。
    restyled: bool,
    /// 照片墙上有的项长宽比变了（刚知道它多大），还没照着排。
    reshaped: bool,
}

impl Motion {
    pub(super) fn is_settled(&self) -> bool {
        self.trips.is_empty()
    }

    /// 条目换了格（[`List::reweave`]）。
    pub(super) fn renumber(&mut self, moved: impl Fn(usize) -> usize) {
        for (_, seat) in &mut self.leaving {
            if let Seat::At(index) = seat {
                *index = moved(*index);
            }
        }
    }

    pub(super) fn step(&mut self, seconds: f64) {
        for trip in self.trips.values_mut() {
            trip.progress.step(seconds);
        }
        self.trips.retain(|_, trip| !trip.progress.is_settled());
    }

    /// `items` 这些位置上的条目这一帧画在哪（合起来的范围）、最浓的多浓、还有没有在路上的；一个都没画的
    /// 没有。
    pub(super) fn drawn_over(&self, items: &Range<usize>) -> Option<(Rect, f32, bool)> {
        self.placed
            .iter()
            .filter(|placed| matches!(placed.seat, Seat::At(index) if items.contains(&index)))
            .map(|placed| {
                let shown = placed.shown * placed.clear;
                (placed.slot, shown, self.in_flight(placed.key))
            })
            .reduce(|(area, most, moving), (rect, shown, travelling)| {
                (area.union(rect), most.max(shown), moving || travelling)
            })
    }

    /// 重新描述了（应用状态变了）：上次画了、现在看得见的位置上没有了、在新顺序里还在别处的条目往外走。
    /// `visible` 是看得见的那些位置，`order` 是新的顺序，一共 `count` 个。
    pub(super) fn leavers(
        &mut self,
        visible: &Range<usize>,
        order: Option<&Order>,
        count: usize,
        fold: Option<Fold>,
    ) -> Vec<(Key, Seat)> {
        let Some(shown) = &self.shown else {
            return Vec::new();
        };
        let staying: Vec<Key> = visible.clone().map(|index| key_at(order, index)).collect();
        let leaving: Vec<(Key, Seat)> = self
            .placed
            .iter()
            .filter(|placed| !staying.contains(&placed.key))
            .filter_map(|placed| {
                let key = placed.key;
                let index = match placed.seat {
                    Seat::At(index) => index,
                    // 还在缩回去的接着走。
                    Seat::Gone => {
                        return (placed.held && self.in_flight(key)).then_some((key, Seat::Gone));
                    }
                };
                if fold.is_some_and(|fold| {
                    !fold.opening && (fold.at..fold.at + fold.len).contains(&index)
                }) {
                    // 没了的只剩原来节点里的样子；排版前的上一次描述已经拿掉了节点的，什么都不剩。
                    return placed.held.then_some((key, Seat::Gone));
                }
                let now = moved_to(index, shown.order.as_ref(), (order, count))?;
                (!visible.contains(&now)).then_some((key, Seat::At(now)))
            })
            .collect();
        for placed in &mut self.placed {
            let key = placed.key;
            placed.held =
                staying.contains(&key) || leaving.iter().any(|(leaver, _)| *leaver == key);
        }
        leaving
    }

    /// 描述里换了显示方式（列表↔网格、行高、分组）。行不再是一行压着一行，正从哪一行底下出来的不算了。
    pub(super) fn restyle(&mut self) {
        self.restyled = true;
        for trip in self.trips.values_mut() {
            trip.mouth = None;
        }
    }

    /// 照片墙上有的项长宽比变了，下次排版看得见的从原来的样子走过去。
    pub(super) fn reshape(&mut self) {
        self.reshaped = true;
    }

    /// 只是知道了照片多大，不是用户换了显示方式。
    pub(super) fn only_reshaped(&self) -> bool {
        self.reshaped && !self.restyled
    }

    /// 现在的顺序和上次画的比，是不是只插进、拿掉了连着的一段。只看看得见的位置，和一共几个无关。还没列全时，添在最后的
    /// 只有比根层深的（`nested`，展开了最后一个文件夹）才算：读目录读到一半也是在最后添。
    pub(super) fn fold(
        &self,
        order: Option<&Order>,
        count: usize,
        visible: &Range<usize>,
        nested: impl Fn(usize) -> bool,
    ) -> Option<Fold> {
        let shown = self.shown.as_ref()?;
        let (old, new) = (shown.order.as_ref()?, order?);
        if self.restyled || Rc::ptr_eq(&old.key, &new.key) || count == shown.count {
            return None;
        }
        let opening = count > shown.count;
        let (len, both) = (count.abs_diff(shown.count), count.min(shown.count));
        let differs = |index: usize| old.key(index) != new.key(index);
        let at = (visible.start..=visible.end.min(both))
            .find(|index| *index == both || differs(*index))?;
        // 看得见的第一个就变了：前面那个还一样，才是从它这里起的。
        if at == visible.start && at > 0 && differs(at - 1) {
            return None;
        }
        let whole = match (at < both, opening) {
            (true, true) => new.key(at + len) == old.key(at),
            (true, false) => old.key(at + len) == new.key(at),
            (false, true) => shown.complete || nested(at),
            (false, false) => true,
        };
        whole.then_some(Fold { at, len, opening })
    }

    /// 抽屉这一趟走多远（物理像素）。
    pub(super) fn drawer(&self) -> f64 {
        f64::from(self.drawer)
    }

    /// 上次的内容坐标换成 `next` 的要挪多少（物理像素）：列头出来、收起，为了留住光标那一项滚动位置挪了，屏幕上
    /// 还在原处。
    pub(super) fn shift(&self, next: &Arrangement) -> f64 {
        self.shown.as_ref().map_or(0.0, |shown| {
            ((shown.top - shown.view.0) - (next.top - next.view.0)).round()
        })
    }

    /// 网格里拿掉的是不是上次展开着的一段。
    pub(super) fn shuts_band(&self, fold: Fold) -> bool {
        let slots = fold.at..fold.at + fold.len;
        !fold.opening
            && self.shown.as_ref().is_some_and(|shown| {
                let mut bands = shown.lines.bands().iter();
                bands.any(|band| band.strand.slots == slots)
            })
    }

    /// 抽屉口、这一趟走多远（物理像素）：最多到看得见的底边，正好走到一行的边上，露出来的最后一行接着下面的。
    fn mouth(&self, next: &Arrangement, fold: Fold) -> (Mouth, f64) {
        let shown = self.shown.as_ref().expect("比过上次的才认得出");
        let holder = if fold.opening { next } else { shown };
        let slots = fold.at..fold.at + fold.len;
        let mut bands = holder.lines.bands().iter();
        if let Some(band) = bands.find(|band| band.strand.slots == slots) {
            let (top, bottom) = (band.top * next.unit, band.bottom * next.unit);
            let row_end = holder.lines.row_end_below(next.view.1 / next.unit) * next.unit;
            let end = row_end.max(next.view.1).min(bottom);
            // 网格的格子从底的上边里面出来，不是从小尖上面。
            let edge = top + NOSE * next.unit;
            let mouth = Mouth::Band {
                from: edge + self.shift(next),
                to: edge,
            };
            return (mouth, end - top);
        }
        let top = match fold.at < next.count {
            true => f64::from(next.rect(fold.at).y),
            false => (next.lines.height() * next.unit).round(),
        };
        let room = (next.view.1 - top).max(0.0);
        let rows = (room / next.row).ceil().min(fold.len as f64);
        let above = fold.at.checked_sub(1);
        let above = above.map(|above| key_at(next.order.as_ref(), above));
        (Mouth::Row(above), rows * next.row)
    }

    /// 还在从哪一行底下出来：排列又变了也接着躲在它底下。网格的底自己记着口走到哪（[`super::band`]），不用带着。
    fn still_under(&self, key: Key) -> Option<Mouth> {
        match self.trips.get(&key)?.mouth {
            Some(Mouth::Row(row)) => Some(Mouth::Row(row)),
            Some(Mouth::Band { .. }) | None => None,
        }
    }

    /// 排列怎么变了：描述里换了显示方式，看得见的、原来就有的位置上换了条目，或者列全了以后最后面又来了。
    pub(super) fn rearranged(
        &self,
        next: &Arrangement,
        visible: &Range<usize>,
        fold: Option<Fold>,
        rewoven: bool,
    ) -> Rearrangement {
        let Some(shown) = &self.shown else {
            return Rearrangement::Unchanged;
        };
        if self.restyled {
            return Rearrangement::Restyled;
        }
        // 只是一行放得下的格数变了。
        if rewoven {
            return Rearrangement::Unchanged;
        }
        if let Some(fold) = fold {
            return Rearrangement::Folded(fold);
        }
        let same_order = match (&shown.order, &next.order) {
            (Some(old), Some(new)) => Rc::ptr_eq(&old.key, &new.key),
            (None, None) => true,
            _ => false,
        };
        let came_last =
            shown.complete && next.count > shown.count && visible.end >= shown.count;
        let moved = !same_order
            && visible
                .clone()
                .take_while(|index| *index < shown.count)
                .any(|index| {
                    key_at(shown.order.as_ref(), index) != key_at(next.order.as_ref(), index)
                });
        // 后面又多了几张、别处的知道了多大，看着的都没动：不算。
        let reshaped = self.reshaped
            && visible
                .clone()
                .take_while(|index| *index < shown.count.min(next.count))
                .any(|index| shown.rect(index) != next.rect(index));
        match (moved || came_last, reshaped) {
            (true, _) => Rearrangement::Reordered,
            (false, true) => Rearrangement::Restyled,
            (false, false) => Rearrangement::Unchanged,
        }
    }

    fn last_placed(&self, key: Key) -> Option<&Placed> {
        self.placed.iter().find(|placed| placed.key == key)
    }

    /// 上次画了这个条目。
    pub(super) fn was_drawn(&self, key: Key) -> bool {
        self.placed.iter().any(|placed| placed.key == key)
    }

    /// 上次停在最前面。
    pub(super) fn was_at_start(&self) -> bool {
        self.shown.as_ref().is_some_and(|shown| shown.view.0 <= 0.0)
    }

    /// 换了显示方式时留在原来高度的那一项：`cursor`（看得见的话）或画得最靠上的那一项。
    pub(super) fn anchor(&self, cursor: Option<usize>, next: &Arrangement) -> Option<Anchor> {
        let shown = self.shown.as_ref()?;
        let in_view = |placed: &&Placed| f64::from(placed.slot.y) >= shown.view.0;
        let placed = cursor
            .and_then(|cursor| self.last_placed(key_at(next.order.as_ref(), cursor)))
            .filter(in_view)
            .or_else(|| {
                let in_view = self.placed.iter().filter(in_view);
                in_view.min_by_key(|placed| placed.slot.y)
            })?;
        let Seat::At(index) = placed.seat else {
            return None;
        };
        let now = moved_to(
            index,
            shown.order.as_ref(),
            (next.order.as_ref(), next.count),
        )?;
        Some(Anchor {
            index: now,
            was_at: f64::from(placed.slot.y),
            seen_from: shown.view.0,
        })
    }

    /// 排列变了：每个要画的条目（`drawn`：键、现在排第几）怎么从原来画的地方到该在的地方。
    pub(super) fn start(&mut self, next: &Arrangement, drawn: &[(Key, Seat)]) {
        (self.restyled, self.reshaped) = (false, false);
        // 条目都从屏幕上原来的地方出发，不先跳一下。
        let shift = self.shift(next) as i32;
        let Some(shown) = self.shown.take() else {
            return;
        };
        let aside = (shown.beside - next.beside) as i32;
        // 从屏幕上的 `from`（旧的摆法里）到 `to`（新的里）淡出淡入时走的那一段。在看得见的那一段外面的
        // 按到边上算：倒序时去一万行外的和去下一屏的都是走到底边，越靠上的走得越多。
        let screen = (shown.view.1 - shown.view.0, next.view.1 - next.view.0);
        let toward = |from: (f64, f64), to: (f64, f64)| {
            let (from_y, to_y) = (
                from.1.clamp(-next.row, screen.0),
                to.1.clamp(-next.row, screen.1),
            );
            let (dx, dy) = (to.0 - from.0, to_y - from_y);
            let distance = dx.hypot(dy);
            if distance < 1.0 {
                return (0, 0);
            }
            let along = (distance * SHARE).clamp(NEAREST * next.unit, FARTHEST * next.unit);
            let part = |delta: f64| (delta / distance * along).round() as i32;
            (part(dx), part(dy))
        };
        for (key, seat) in drawn {
            // 正缩回去的照走。
            let Seat::At(index) = seat else {
                continue;
            };
            let target = next.rect(*index);
            let leaving = self.leaving.iter().any(|(leaver, _)| leaver == key);
            let before = self
                .last_placed(*key)
                .map(|placed| (placed.slot.translate(aside, shift), placed.shown));
            let path = match before {
                // 原地不动的不用走（换了顺序但还在原来那一行）。
                Some((from, faded)) if !leaving && from == target && faded >= 1.0 => {
                    self.trips.remove(key);
                    continue;
                }
                Some((from, faded)) if !leaving => Path::Slide {
                    from,
                    shown: faded,
                    to: None,
                },
                Some((from, faded)) => Path::Fade {
                    from: Some((corner(from), faded)),
                    drift: toward(next.on_screen(from), next.on_screen(target)),
                    arrives: false,
                },
                // 原来没画：问旧顺序它原来排第几，从那一边来；问不到的（新插进来的）原地淡入。
                None => {
                    let shown_order = (shown.order.as_ref(), shown.count);
                    let before = moved_to(*index, next.order.as_ref(), shown_order);
                    Path::Fade {
                        from: None,
                        drift: before.map_or((0, 0), |before| {
                            toward(shown.on_screen(shown.rect(before)), next.on_screen(target))
                        }),
                        arrives: true,
                    }
                }
            };
            let trip = Trip::new(path, self.still_under(*key));
            self.trips.insert(*key, trip);
        }
        self.shown = Some(shown);
    }

    /// 拉开、推回抽屉：里面的、下面的都走一样远。
    pub(super) fn start_fold(&mut self, next: &Arrangement, drawn: &[(Key, Seat)], fold: Fold) {
        let moved = self.shift(next) as i32;
        let (mouth, by) = self.mouth(next, fold);
        let shown = self.shown.take().expect("比过上次的才认得出");
        self.drawer = by.round() as i32;
        let by = self.drawer;
        // 在这一段的上面、里面、下面。同一部分的行走得一样：没画过的（从看得见的外面来的）跟着挨着的那一行，半路上掉头时
        // 才接得上。
        let end = if fold.opening {
            fold.at + fold.len
        } else {
            fold.at
        };
        let part = |index: usize| (index >= fold.at, index >= end);
        let mut beside: Option<((bool, bool), i32)> = None;
        for (key, seat) in drawn {
            let leaving = self.leaving.iter().any(|(leaver, _)| leaver == key);
            // 往外走的走到原来停着的地方再过去这一趟那么远：半路上又变了的和别的行还是一起到。
            let away = |was: usize, by: i32| Some(shown.rect(was).translate(0, moved + by));
            let (from, faded, to, mouth) = match (*seat, self.last_placed(*key)) {
                // 上一次收起的，还在缩回去：照走。
                (Seat::Gone, None) => continue,
                (Seat::Gone, Some(before)) => match before.seat {
                    Seat::Gone => continue,
                    Seat::At(was) => (before.slot, before.shown, away(was, -by), Some(mouth)),
                },
                (Seat::At(index), Some(before)) => {
                    let to = match before.seat {
                        // 推出了看得见的底边。
                        Seat::At(was) if leaving => away(was, by),
                        Seat::At(_) | Seat::Gone => None,
                    };
                    let mouth = match fold.brings_in(index) {
                        true => Some(mouth),
                        false => self.still_under(*key),
                    };
                    beside = Some((part(index), before.slot.y - next.rect(index).y));
                    (before.slot, before.shown, to, mouth)
                }
                (Seat::At(index), None) => {
                    let whole = if fold.opening { -by } else { by };
                    let along = beside
                        .filter(|(beside, _)| *beside == part(index))
                        .map_or(whole, |(_, along)| along);
                    let mouth = fold.brings_in(index).then_some(mouth);
                    (next.rect(index).translate(0, along), 1.0, None, mouth)
                }
            };
            let from = from.translate(0, moved);
            let stays = matches!(*seat, Seat::At(index) if !leaving && from == next.rect(index));
            if stays && faded >= 1.0 {
                self.trips.remove(key);
                continue;
            }
            let path = Path::Slide {
                from,
                shown: faded,
                to,
            };
            self.trips.insert(*key, Trip::new(path, mouth));
        }
        self.shown = Some(shown);
    }

    /// 键为 `key` 的条目这一帧占哪一格、画多浓（[`Trip::spot`]）：`target` 是它该在的地方。里面的内容按 `target` 的
    /// 大小排，摆在这一格的左上角。
    fn now(&self, key: Key, target: Rect, edges: &HashMap<Key, i32>) -> Spot {
        self.trips
            .get(&key)
            .map_or(Spot::resting(target), |trip| trip.spot(target, edges))
    }

    pub(super) fn in_flight(&self, key: Key) -> bool {
        self.trips.contains_key(&key)
    }
}

impl<S: 'static> List<S> {
    /// 东西都列在这儿了，不是读到一半：往后再添在最后面的是新来的，看得见就淡进来。
    pub fn complete(mut self) -> Self {
        self.complete = true;
        self
    }

    /// 是不是展开、收起了一段（[`Motion::fold`]）。分了组的列表不算：组名跟着变，不是一起走一样远。网格里插进、拿掉的正好是
    /// 展开的那一段才算：别的一多一少，后面的要重新换行。
    pub(super) fn fold(&self, app: &S) -> Option<Fold> {
        let outline = self.outline.as_ref()?;
        if self.cell_width.is_none() && !self.groups.is_empty() {
            return None;
        }
        let fold = self
            .motion
            .fold(self.order.as_ref(), self.count, &self.items, |index| {
                (outline.shape)(app, self.weave.item(index)).depth > 0
            })?;
        let opens = |strand: &Strand| fold.opened(&strand.slots);
        let whole = self.cell_width.is_none()
            || self.weave.strands().iter().any(opens)
            || self.motion.shuts_band(fold);
        whole.then_some(fold)
    }

    /// 摆看得见的条目（`items`）和往外走的（`leavers`）：在路上的按这一趟走到哪摆，别的照常；记下这一次的
    /// 摆法、每个条目画在哪。
    pub(super) fn place_items(
        &mut self,
        cx: &mut LayoutCx<'_, S>,
        items: &[NodeId],
        leavers: &[NodeId],
        next: &Arrangement,
        origin: (f64, f64),
    ) {
        let (motion, course) = (&self.motion, self.course);
        let mut placed: Vec<Placed> = Vec::with_capacity(items.len() + leavers.len());
        // 这一帧里前面那一行的底边；它自己也缩在别的行底下时是它那个口。
        let mut edges: HashMap<Key, i32> = HashMap::new();
        // 内容按该在的地方的大小排，摆在这一格的左上角。
        let put = |cx: &mut LayoutCx<'_, S>, child: NodeId, slot: Rect, target: Rect| {
            let at = (f64::from(slot.x) + origin.0, f64::from(slot.y) + origin.1);
            let size = (f64::from(target.width), f64::from(target.height));
            course.seat(cx, child, at, size);
            cx.detour(child, course.turn((slot.x - target.x, slot.y - target.y)));
        };
        for (index, child) in self.items.clone().zip(items) {
            let key = key_at(self.order.as_ref(), index);
            let target = next.rect(index);
            if motion.in_flight(key) {
                let spot = motion.now(key, target, &edges);
                put(cx, *child, spot.slot, target);
                cx.fade(*child, spot.shown * spot.clear);
                let above = self.bands.mouth(next, index).unwrap_or(f64::MIN);
                let hidden = (above - f64::from(spot.slot.y)).max(0.0).round() as i32;
                cx.cut(*child, spot.cut.max(hidden));
                edges.insert(key, spot.edge);
                placed.push(spot.placed(key, Seat::At(index)));
                continue;
            }
            if !motion.is_settled() {
                edges.insert(key, target.bottom());
            }
            // 不在路上的照原来那样按小数摆（网格的格宽不是整数）。
            let slot = self.lines.slot(index);
            let at = (
                slot.left * next.cell + origin.0,
                slot.top * next.unit + origin.1,
            );
            let size = (
                (slot.right - slot.left) * next.cell,
                (slot.bottom - slot.top) * next.unit,
            );
            course.seat(cx, *child, at, size);
            cx.detour(*child, (0, 0));
            cx.fade(*child, 1.0);
            cx.cut(*child, 0);
            placed.push(Spot::resting(target).placed(key, Seat::At(index)));
        }
        for ((key, seat), child) in motion.leaving.iter().zip(leavers) {
            let target = match seat {
                Seat::At(index) => next.rect(*index),
                // 没了的只看这一趟走到哪，大小照原来的。
                Seat::Gone => {
                    let placed = motion.last_placed(*key);
                    placed.expect("正缩回去的上次画过").slot
                }
            };
            let spot = motion.now(*key, target, &edges);
            put(cx, *child, spot.slot, target);
            cx.fade(*child, spot.shown * spot.clear);
            cx.cut(*child, spot.cut);
            edges.insert(*key, spot.edge);
            placed.push(spot.placed(*key, *seat));
        }
        self.motion.shown = Some(next.clone());
        self.motion.reshaped = false;
        self.motion.placed = placed;
        if !self.motion.is_settled() {
            cx.animate();
        }
    }
}
