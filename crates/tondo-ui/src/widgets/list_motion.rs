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
//! 滚动、改了宽度（拖侧栏、拖列宽、窗口变大）、后面多了条目（读目录读到一半）都不算：那些跟着就变，动起来
//! 反而拖着。
//!
//! 原来、现在排第几只按看得见的条目问（[`Order`]）：进来的问旧顺序它原来排第几（从哪边来），出去的问
//! 新顺序它现在排第几（往哪边去）。

use std::any::Any;
use std::collections::HashMap;
use std::hash::Hash;
use std::ops::Range;
use std::rc::Rc;

use tondo::{Rect, Spring, SpringParams};

use super::band::NOSE;
use super::lines::Lines;
use super::weave::{Strand, Weave};
use super::List;
use crate::element::{hash_key, Key};
use crate::tree::NodeId;
use crate::units::Constraints;
use crate::widget::LayoutCx;

/// 进出的条目淡出、淡入时朝目标走要走的这么多，最多 `FARTHEST`（逻辑像素，列表里三行），最少 `NEAREST`；
/// 网格的格子高，也按像素算，不按格数。各走各的，相邻两行越挨越近：要走的按到边上算，相邻两个差一行，走的
/// 差四分之一行。
const SHARE: f64 = 0.25;
const FARTHEST: f64 = 84.0;
const NEAREST: f64 = 16.0;
/// 淡出在这一趟的前一半（按弹簧的进度，前一半走得快），淡入在后一半。
const HALFWAY: f64 = 0.5;
/// 淡入走到这么多就满了，位置接着走完：弹簧越走越慢，最后一成拖得最长，那段里淡的那一点看不出，却每帧都
/// 要把淡着的条目整块重画（展开文件夹时 4K 一帧多画 5 百万像素，2026-12-15 量）。
const FADED: f64 = 0.9;
/// 抽屉里的一行缩到上面那一行底下几成高就完全看不见：两行的字不叠在一起。
const TUCKED: f64 = 0.5;

/// 这次排版排列怎么变了。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Rearrangement {
    /// 只是滚动、改了宽度、后面多了条目：跟着就变，不动。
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

/// `index` 在 `from` 那份顺序里的条目在 `to` 那份里排第几：都没给顺序的按第几个认。
fn moved_to(index: usize, from: Option<&Order>, to: Option<&Order>) -> Option<usize> {
    match (from, to) {
        (Some(from), Some(to)) => from.position_in(index, to),
        (None, None) => Some(index),
        _ => None,
    }
}

/// 一种摆法：顺序、各行在哪、格多宽行多高（物理像素）、看得见内容里的哪一段。
#[derive(Clone)]
pub(super) struct Arrangement {
    pub(super) order: Option<Order>,
    pub(super) lines: Lines,
    pub(super) count: usize,
    pub(super) cell: f64,
    pub(super) row: f64,
    pub(super) unit: f64,
    pub(super) view: (f64, f64),
    /// 看得见的那一段在列表里从多高开始（物理像素）：上面钉着列头时是列头的高。
    pub(super) top: f64,
}

impl Arrangement {
    /// 第 `index` 个条目在内容里的矩形（物理像素）。
    pub(super) fn rect(&self, index: usize) -> Rect {
        let (top, _, column) = self.lines.place(index);
        let (left, top) = (column as f64 * self.cell, top * self.unit);
        Rect::from_edges(
            left.round() as i32,
            top.round() as i32,
            (left + self.cell).round() as i32,
            (top + self.row).round() as i32,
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

/// 一个条目这一趟怎么走。
enum Path {
    /// 占的那一格从 `from`（画成 `shown` 那么浓）滑到、变到该在的地方，浓度回到满的。
    Slide { from: Rect, shown: f32 },
    /// 前一半左上角从 `from`（画成多浓）走 `drift` 那一段、淡出，原来没画的没有这一段；后一半从该在的
    /// 地方往回 `drift` 那么远的地方走过来、淡入，往外走的（`arrives` 是假）没有这一段。
    Fade {
        from: Option<((i32, i32), f32)>,
        drift: (i32, i32),
        arrives: bool,
    },
    /// 跟着抽屉走：从 `from`（画成 `shown` 那么浓）到 `to`（没有就是该在的地方）。`edge` 是上面那一行的底边从哪走到哪，
    /// 比它高的在它底下，看不见。
    Drawer {
        from: Rect,
        shown: f32,
        to: Option<Rect>,
        edge: Option<Mouth>,
    },
}

/// 抽屉口从哪走到哪（内容里的高度，物理像素）。
#[derive(Clone, Copy)]
struct Mouth {
    from: f64,
    to: f64,
    hides: Hides,
}

/// 抽屉口上面的怎么看不见：列表的一行矮，缩进去一点就整行淡掉；网格的一格高，从口上裁掉。
#[derive(Clone, Copy, PartialEq)]
enum Hides {
    Fading,
    Cutting,
}

/// 一个条目这一帧占哪一格、画多浓、上面裁掉多少（物理像素）。
pub(super) struct Spot {
    slot: Rect,
    shown: f32,
    cut: i32,
}

struct Trip {
    path: Path,
    progress: Spring,
}

/// 条目换位置的动画。
#[derive(Default)]
pub(super) struct Motion {
    /// 上次排版画在哪：（键、在那时的顺序里排第几、内容里的矩形、多浓），看得见的和往外走的都有。
    placed: Vec<(Key, Seat, Rect, f32)>,
    trips: HashMap<Key, Trip>,
    /// 往外走的：键、在现在的顺序里排第几（按它生成、按它摆）。按子控件的先后，走完丢掉。
    pub(super) leaving: Vec<(Key, Seat)>,
    /// 抽屉这一趟走多远（物理像素）。
    drawer: i32,
    /// 上次排版的摆法。
    shown: Option<Arrangement>,
    /// 描述里换了显示方式，下次排版条目从原来的地方走过去。
    restyled: bool,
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
            .filter(|(_, seat, ..)| matches!(seat, Seat::At(index) if items.contains(index)))
            .map(|(key, _, rect, shown)| (*rect, *shown, self.in_flight(*key)))
            .reduce(|(area, most, moving), (rect, shown, travelling)| {
                (area.union(rect), most.max(shown), moving || travelling)
            })
    }

    /// 重新描述了（应用状态变了）：上次画了、现在看得见的位置上没有了、在新顺序里还在别处的条目往外走。
    /// `visible` 是看得见的那些位置，`order` 是新的顺序，一共 `count` 个。
    pub(super) fn leavers(
        &self,
        visible: &Range<usize>,
        order: Option<&Order>,
        count: usize,
        fold: Option<Fold>,
    ) -> Vec<(Key, Seat)> {
        let Some(shown) = &self.shown else {
            return Vec::new();
        };
        let staying: Vec<Key> = visible.clone().map(|index| key_at(order, index)).collect();
        self.placed
            .iter()
            .filter(|(key, ..)| !staying.contains(key))
            .filter_map(|(key, seat, ..)| {
                let index = match seat {
                    Seat::At(index) => *index,
                    // 还在缩回去的接着走。
                    Seat::Gone => return self.in_flight(*key).then_some((*key, Seat::Gone)),
                };
                if fold.is_some_and(|fold| {
                    !fold.opening && (fold.at..fold.at + fold.len).contains(&index)
                }) {
                    return Some((*key, Seat::Gone));
                }
                let now = moved_to(index, shown.order.as_ref(), order)?;
                (now < count && !visible.contains(&now)).then_some((*key, Seat::At(now)))
            })
            .collect()
    }

    /// 描述里换了显示方式（列表↔网格、行高、分组）。
    pub(super) fn restyle(&mut self) {
        self.restyled = true;
    }

    /// 现在的顺序和上次画的比，是不是只插进、拿掉了连着的一段。只看看得见的位置，和一共几个无关。添在最后的只有
    /// 比根层深的（`nested`，展开了最后一个文件夹）才算：读目录读到一半也是在最后添。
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
            (false, true) => nested(at),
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

    /// 抽屉口在哪、这一趟走多远（物理像素）：最多到看得见的底边，正好走到一行的边上，露出来的最后一行接着下面的。
    fn mouth(&self, next: &Arrangement, shown: &Arrangement, fold: Fold) -> (f64, f64, Hides) {
        let holder = if fold.opening { next } else { shown };
        let slots = fold.at..fold.at + fold.len;
        let mut bands = holder.lines.bands().iter();
        if let Some(band) = bands.find(|band| band.strand.slots == slots) {
            let (top, bottom) = (band.top * next.unit, band.bottom * next.unit);
            let row_end = holder.lines.row_end_below(next.view.1 / next.unit) * next.unit;
            let end = row_end.max(next.view.1).min(bottom);
            return (top, end - top, Hides::Cutting);
        }
        let top = match fold.at < next.count {
            true => f64::from(next.rect(fold.at).y),
            false => (next.lines.height() * next.unit).round(),
        };
        let room = (next.view.1 - top).max(0.0);
        let rows = (room / next.row).ceil().min(fold.len as f64);
        (top, rows * next.row, Hides::Fading)
    }

    /// 排列怎么变了：描述里换了显示方式，或者看得见的、原来就有的位置上换了条目。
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
        let moved = !same_order
            && visible
                .clone()
                .take_while(|index| *index < shown.count)
                .any(|index| {
                    key_at(shown.order.as_ref(), index) != key_at(next.order.as_ref(), index)
                });
        match moved {
            true => Rearrangement::Reordered,
            false => Rearrangement::Unchanged,
        }
    }

    /// 上次画了这个条目。
    pub(super) fn was_drawn(&self, key: Key) -> bool {
        self.placed.iter().any(|(placed, ..)| *placed == key)
    }

    /// 换了显示方式时留在原来高度的那一项：`cursor`（看得见的话）或画得最靠上的那一项；给出它现在排第几、
    /// 原来离看得见的那一段顶上多远（物理像素）。
    pub(super) fn anchor(&self, cursor: Option<usize>, next: &Arrangement) -> Option<(usize, f64)> {
        let shown = self.shown.as_ref()?;
        let drawn = |key: Key| self.placed.iter().find(|(placed, ..)| *placed == key);
        let (_, index, rect, _) = cursor
            .and_then(|cursor| drawn(key_at(shown.order.as_ref(), cursor)))
            .filter(|(_, _, rect, _)| f64::from(rect.y) >= shown.view.0)
            .or_else(|| {
                self.placed
                    .iter()
                    .filter(|(_, _, rect, _)| f64::from(rect.y) >= shown.view.0)
                    .min_by_key(|(_, _, rect, _)| rect.y)
            })?;
        let Seat::At(index) = index else {
            return None;
        };
        let now = moved_to(*index, shown.order.as_ref(), next.order.as_ref())?;
        Some((now, f64::from(rect.y) - shown.view.0))
    }

    /// 排列变了：每个要画的条目（`drawn`：键、现在排第几）怎么从原来画的地方到该在的地方。
    pub(super) fn start(&mut self, next: &Arrangement, drawn: &[(Key, Seat)]) {
        self.restyled = false;
        // 条目都从屏幕上原来的地方出发，不先跳一下。
        let shift = self.shift(next) as i32;
        let Some(shown) = self.shown.take() else {
            return;
        };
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
                .placed
                .iter()
                .find(|(placed, ..)| placed == key)
                .map(|(_, _, rect, shown)| (rect.translate(0, shift), *shown));
            let path = match before {
                // 原地不动的不用走（换了顺序但还在原来那一行）。
                Some((from, faded)) if !leaving && from == target && faded >= 1.0 => {
                    self.trips.remove(key);
                    continue;
                }
                Some((from, faded)) if !leaving => Path::Slide { from, shown: faded },
                Some((from, faded)) => Path::Fade {
                    from: Some((corner(from), faded)),
                    drift: toward(next.on_screen(from), next.on_screen(target)),
                    arrives: false,
                },
                // 原来没画：问旧顺序它原来排第几，从那一边来；问不到的（新插进来的）原地淡入。
                None => {
                    let before = moved_to(*index, next.order.as_ref(), shown.order.as_ref())
                        .filter(|before| *before < shown.count);
                    Path::Fade {
                        from: None,
                        drift: before.map_or((0, 0), |before| {
                            toward(shown.on_screen(shown.rect(before)), next.on_screen(target))
                        }),
                        arrives: true,
                    }
                }
            };
            let mut progress = Spring::new(0.0, SpringParams::REARRANGE);
            progress.set_target(1.0);
            self.trips.insert(*key, Trip { path, progress });
        }
        self.shown = Some(shown);
    }

    /// 拉开、推回抽屉：里面的、下面的都走一样远。
    pub(super) fn start_fold(&mut self, next: &Arrangement, drawn: &[(Key, Seat)], fold: Fold) {
        let shift = self.shift(next);
        let shown = self.shown.take().expect("比过上次的才认得出");
        let (top, by, hides) = self.mouth(next, &shown, fold);
        self.drawer = by.round() as i32;
        let (by, moved) = (self.drawer, shift as i32);
        // 网格的格子从底的上边里面出来，不是从小尖上面。
        let edge = match hides {
            Hides::Fading => top,
            Hides::Cutting => top + NOSE * next.unit,
        };
        let mouth = Some(Mouth {
            from: edge + shift,
            to: edge,
            hides,
        });
        for (key, seat) in drawn {
            let leaving = self.leaving.iter().any(|(leaver, _)| leaver == key);
            let before = self
                .placed
                .iter()
                .find(|(placed, ..)| placed == key)
                .map(|(_, was, rect, shown)| (*was, *rect, *shown));
            let path = match (*seat, before) {
                // 上一次收起的，还在缩回去：照走。
                (Seat::Gone, Some((Seat::Gone, ..)) | None) => continue,
                (Seat::Gone, Some((Seat::At(_), rect, shown))) => Path::Drawer {
                    from: rect.translate(0, moved),
                    shown,
                    to: Some(rect.translate(0, -by)),
                    edge: mouth,
                },
                // 推出了看得见的底边。
                (Seat::At(_), Some((_, rect, shown))) if leaving => Path::Drawer {
                    from: rect.translate(0, moved),
                    shown,
                    to: Some(rect.translate(0, by)),
                    edge: None,
                },
                (Seat::At(index), Some((_, rect, shown))) => {
                    let from = rect.translate(0, moved);
                    if from == next.rect(index) && shown >= 1.0 {
                        self.trips.remove(key);
                        continue;
                    }
                    Path::Slide { from, shown }
                }
                (Seat::At(index), None) => {
                    let (from, edge) = match fold.opening {
                        true => (-by, mouth.filter(|_| fold.brings_in(index))),
                        // 从看得见的底边外面跟着上来。
                        false => (by, None),
                    };
                    Path::Drawer {
                        from: next.rect(index).translate(0, from + moved),
                        shown: 1.0,
                        to: None,
                        edge,
                    }
                }
            };
            let mut progress = Spring::new(0.0, SpringParams::REARRANGE);
            progress.set_target(1.0);
            self.trips.insert(*key, Trip { path, progress });
        }
        self.shown = Some(shown);
    }

    /// 键为 `key` 的条目这一帧占哪一格、画多浓、裁掉多少：`target` 是它该在的地方。里面的内容按 `target` 的大小
    /// 排，摆在这一格的左上角。
    pub(super) fn now(&self, key: Key, target: Rect) -> Spot {
        let spot = |(slot, shown)| Spot {
            slot,
            shown,
            cut: 0,
        };
        let Some(trip) = self.trips.get(&key) else {
            return spot((target, 1.0));
        };
        let progress = trip.progress.value();
        let at = |(x, y): (i32, i32)| Rect::new(x, y, target.width, target.height);
        let shifted = |rect: Rect, (x, y): (i32, i32), part: f64| {
            let by = |delta: i32| (f64::from(delta) * part).round() as i32;
            rect.translate(by(x), by(y))
        };
        match trip.path {
            Path::Slide { from, shown } => {
                let mix = |from: i32, to: i32| {
                    (f64::from(from) + (f64::from(to) - f64::from(from)) * progress).round() as i32
                };
                spot((
                    Rect::from_edges(
                        mix(from.x, target.x),
                        mix(from.y, target.y),
                        mix(from.right(), target.right()),
                        mix(from.bottom(), target.bottom()),
                    ),
                    shown + (1.0 - shown) * (progress / FADED).clamp(0.0, 1.0) as f32,
                ))
            }
            Path::Drawer {
                from,
                shown,
                to,
                edge,
            } => {
                let to = to.unwrap_or(target);
                let mix = |from: f64, to: f64| from + (to - from) * progress;
                let y = mix(f64::from(from.y), f64::from(to.y));
                let shown = shown + (1.0 - shown) * (progress / FADED).clamp(0.0, 1.0) as f32;
                let hidden = edge.map_or(0.0, |edge| (mix(edge.from, edge.to) - y).max(0.0));
                let tucked = 1.0 - hidden / f64::from(from.height) / TUCKED;
                let (clear, cut) = match edge.map(|edge| edge.hides) {
                    Some(Hides::Cutting) => (1.0, hidden.round() as i32),
                    Some(Hides::Fading) | None => (tucked.clamp(0.0, 1.0), 0),
                };
                Spot {
                    slot: from.translate(0, y.round() as i32 - from.y),
                    shown: shown * clear as f32,
                    cut,
                }
            }
            Path::Fade { from, drift, .. } if progress < HALFWAY => {
                let out = progress / HALFWAY;
                spot(match from {
                    Some((from, shown)) => {
                        (shifted(at(from), drift, out), shown * (1.0 - out as f32))
                    }
                    None => (target, 0.0),
                })
            }
            Path::Fade {
                drift,
                arrives: true,
                ..
            } => {
                let into = (progress - HALFWAY) / (1.0 - HALFWAY);
                let back = (-drift.0, -drift.1);
                let shown = (progress - HALFWAY) / (FADED - HALFWAY);
                spot((shifted(target, back, 1.0 - into), shown.min(1.0) as f32))
            }
            Path::Fade { from, drift, .. } => spot((
                from.map_or(target, |(from, _)| shifted(at(from), drift, 1.0)),
                0.0,
            )),
        }
    }

    pub(super) fn in_flight(&self, key: Key) -> bool {
        self.trips.contains_key(&key)
    }
}

impl<S: 'static> List<S> {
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
        let motion = &self.motion;
        let mut placed = Vec::with_capacity(items.len() + leavers.len());
        // 内容按该在的地方的大小排，摆在这一格的左上角。
        let put = |cx: &mut LayoutCx<'_, S>, child: NodeId, slot: Rect, target: Rect| {
            cx.measure(
                child,
                Constraints::tight(target.width as f32, target.height as f32),
            );
            cx.place(
                child,
                (f64::from(slot.x) + origin.0) as f32,
                (f64::from(slot.y) + origin.1) as f32,
            );
        };
        for (index, child) in self.items.clone().zip(items) {
            let key = key_at(self.order.as_ref(), index);
            let target = next.rect(index);
            if motion.in_flight(key) {
                let spot = motion.now(key, target);
                put(cx, *child, spot.slot, target);
                cx.fade(*child, spot.shown);
                let above = self.bands.mouth(next, index).unwrap_or(f64::MIN);
                let hidden = (above - f64::from(spot.slot.y)).max(0.0).round() as i32;
                cx.cut(*child, spot.cut.max(hidden));
                placed.push((key, Seat::At(index), spot.slot, spot.shown));
                continue;
            }
            // 不在路上的照原来那样按小数摆（网格的格宽不是整数）。
            let (top, _, column) = self.lines.place(index);
            cx.measure(
                *child,
                Constraints::tight(next.cell as f32, next.row as f32),
            );
            cx.place(
                *child,
                (column as f64 * next.cell + origin.0) as f32,
                (top * next.unit + origin.1) as f32,
            );
            cx.fade(*child, 1.0);
            cx.cut(*child, 0);
            placed.push((key, Seat::At(index), target, 1.0));
        }
        for ((key, seat), child) in motion.leaving.iter().zip(leavers) {
            let target = match seat {
                Seat::At(index) => next.rect(*index),
                // 没了的只看这一趟走到哪，大小照原来的。
                Seat::Gone => next.rect(0),
            };
            let spot = motion.now(*key, target);
            put(cx, *child, spot.slot, target);
            cx.fade(*child, spot.shown);
            cx.cut(*child, spot.cut);
            placed.push((*key, *seat, spot.slot, spot.shown));
        }
        self.motion.shown = Some(next.clone());
        self.motion.placed = placed;
        if !self.motion.is_settled() {
            cx.animate();
        }
    }
}
