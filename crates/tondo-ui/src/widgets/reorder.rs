//! 能拖着换顺序的一列（右键菜单里各项的顺序）：按住一行拖开，它浮起来跟着指针走，别的行滑开让出
//! 位置；松手报从第几行挪到第几行。应用在回调里就把顺序改掉，下一份描述就是新顺序，各行从松手时画的
//! 地方滑到新位置。行里自己接按下的（开关、按钮）照常点，从那里拖不起来。多了一行从上一行底下撑开，少了一行收起来
//! （[`Comings`]）。往上拉出这一列的离开原位跟着指针走
//! （[`Reorder::on_pull`]），可以放到上面别的地方。
//!
//! 键盘：焦点在哪一行里，按 Alt+↑/↓ 那一行就和旁边的换，焦点跟着它走。

use std::rc::Rc;

use tondo::{Key as Pressed, KeyInput, Modifiers, Painter, PointerButton, Rect};

use super::comings::Comings;
use super::layout::RULE_ALPHA;
use super::pulled_tab::{Landing, Pull, Pulling, PULL_DISTANCE};
use super::slide::{Released, Slide};
use super::sliding::{sliding, Shows};
use crate::element::{hash_key, Element, Key};
use crate::theme::Corner;
use crate::units::{fill, Axis, Constraints, Extent, Frame, Length};
use crate::widget::{
    newer, Animation, Change, Children, Event, EventCx, LayoutCx, PaintCx, Slot, Status, Widget,
};

/// 按下以后挪出这么远（逻辑像素）才算拖，手抖一下不算。
pub(super) const DRAG_THRESHOLD: f64 = 4.0;
/// 拖着的那一行底下浮起来的卡片：影子多软、往下多少（逻辑像素）。
const LIFT_SHADOW_SIGMA: f32 = 8.0;
const LIFT_SHADOW_OFFSET: f32 = 3.0;

type MoveAction<S> = Rc<dyn Fn(&mut S, usize, usize)>;

pub struct Reorder<S: 'static> {
    /// 新描述带来的各行和它们的 key，交给树以后就空了。
    rows: Vec<(Key, Element<S>)>,
    /// 应用没给 key 的行这里记着谁是谁：挪了就跟着换，节点、焦点、滑动都认它。
    names: Vec<usize>,
    comings: Comings<()>,
    gap: f32,
    /// 相邻两行中间画细线时两头缩进多少（逻辑像素）；`None` 不画。
    divider: Option<f32>,
    frame: Frame,
    on_move: Option<MoveAction<S>>,
    pulling: Pulling<S>,
    slide: Slide,
    /// 键盘刚挪到第几行：排完版滚到看得见它。
    nudged: usize,
}

/// `reorder(rows)`：能拖着换顺序的一列行，默认占满宽，行间隔 `gap`（`.gap(…)` 改）。
pub fn reorder<S: 'static>(rows: Vec<Element<S>>) -> Reorder<S> {
    let keyed = |(index, row): (usize, Element<S>)| {
        let key = row.key.unwrap_or_else(|| hash_key(&index));
        (key, row)
    };
    let rows: Vec<(Key, Element<S>)> = rows.into_iter().enumerate().map(keyed).collect();
    Reorder {
        names: (0..rows.len()).collect(),
        comings: Comings::here(rows.iter().map(|(key, _)| (*key, ()))),
        rows,
        gap: 0.0,
        divider: None,
        frame: Frame {
            width: fill(),
            height: Length::Hug,
        },
        on_move: None,
        pulling: Pulling::never(),
        slide: Slide::new(),
        nudged: 0,
    }
}

impl<S: 'static> Reorder<S> {
    pub fn gap(mut self, logical: f32) -> Self {
        self.gap = logical;
        self
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.frame.width = width.into();
        self
    }

    /// 相邻两行中间画一条和 [`crate::rule`] 一样的细线，两头缩进 `inset`（逻辑像素）。线按这一帧各行画在哪算，
    /// 让位时跟着走；拖着的那行浮在卡片上，自己不带线。行里不要再自己画线：拖起来时线会跟着那行走。
    pub fn divided(mut self, inset: f32) -> Self {
        self.divider = Some(inset);
        self
    }

    /// 拖完松手时：第 `from` 行挪到了第 `to` 个位置（`to` 是挪好以后的序号）。应用在这里改顺序。
    pub fn on_move(mut self, action: impl Fn(&mut S, usize, usize) + 'static) -> Self {
        self.on_move = Some(Rc::new(action));
        self
    }

    /// 按住第几行往上拉出了这一列：它离开原位跟着指针走，长得像 `look` 给的那样。指针每挪一下、拉回来、松手都报，返回这时
    /// 松手有没有地方收它：没有就飞回原位。经过的 [`crate::carry_area`] 另外报它在哪。
    pub fn on_pull(
        mut self,
        look: impl Fn(&S, usize) -> Element<S> + 'static,
        action: impl Fn(&mut S, usize, Pull) -> Landing + 'static,
    ) -> Self {
        self.pulling = Pulling::by(look, action);
        self
    }
}

impl<S: 'static> Widget<S> for Reorder<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let mut incoming: Reorder<S> = newer(newer_widget);
        self.names.truncate(incoming.rows.len());
        while self.names.len() < incoming.rows.len() {
            self.names
                .push(self.names.iter().max().map_or(0, |last| last + 1));
        }
        for (name, (key, row)) in self.names.iter().zip(&mut incoming.rows) {
            if row.key.is_none() {
                *key = hash_key(name);
            }
        }
        let mut change = Change::paint_if(&self.divider, &incoming.divider);
        self.gap = incoming.gap;
        self.divider = incoming.divider;
        self.frame = incoming.frame;
        self.on_move = incoming.on_move;
        let keys: Vec<(Key, ())> = incoming.rows.iter().map(|(key, _)| (*key, ())).collect();
        self.pulling.renew(incoming.pulling, |flying| {
            keys.iter().any(|(key, ())| *key == flying)
        });
        self.rows = incoming.rows;
        if self.comings.turn_to(keys, |(), ()| {}) {
            change |= Change::ANIMATE;
        }
        // 行可能换了先后：按新的一份重排。
        change | Change::LAYOUT
    }

    fn children(&mut self, app: &S) -> Children<S> {
        let mut rows = std::mem::take(&mut self.rows).into_iter();
        // 第一个子控件是拖着时垫在那行底下的卡片：和那行一起抬起来，画在别的行上面、那行下面。
        let mut children = vec![Element::new(LiftCard {
            corner: Corner::Control,
        })];
        for seat in self.comings.seats() {
            let row = match seat.leaving {
                true => None,
                false => rows.next().map(|(_, row)| row),
            };
            let mut slot = sliding(Axis::Vertical, Shows::Head, row);
            slot.key = Some(seat.key);
            children.push(slot);
        }
        children.extend(self.pulling.described(app, |key| self.index_of(key)));
        Children::New(children)
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let mut children = cx.children();
        if let Some(kept) = self.comings.drop_gone() {
            let rows = kept.into_iter().map(|seat| children[seat + 1]);
            children = std::iter::once(children[0]).chain(rows).collect();
            let kept = children.iter().copied().chain(cx.float());
            cx.set_children(kept.map(Slot::Keep).collect());
        }
        let seats = self.comings.seats();
        self.pulling
            .land(|key| seats.iter().any(|seat| seat.leaving && seat.key == key));
        let (&card, rows) = children.split_first().expect("卡片一直在");
        let room = constraints.inside(self.frame, cx.scale()).max;
        let gap = cx.px(self.gap);
        // 撑开了几成就占几成，后面那道间距也是；最后那道不算。
        let mut y = 0.0;
        let mut slots = Vec::with_capacity(rows.len());
        for (row, seat) in rows.iter().zip(self.comings.seats()) {
            let open = seat.open();
            let natural = Constraints {
                min: Extent::new(room.width, 0.0),
                max: Extent::new(room.width, f32::INFINITY),
            };
            let whole = cx.measure(*row, natural);
            let shown = (whole.height * open).round();
            if open < 1.0 {
                let min = Extent::new(room.width, shown);
                cx.measure(*row, Constraints { min, max: whole });
            }
            slots.push((y, shown));
            y += shown + gap * open;
        }
        let height = (y - gap).max(0.0);
        let there: Vec<usize> = self.there().collect();
        let places = there.iter().map(|seat| slots[*seat]);
        let keys = there.iter().map(|seat| self.comings.seats()[*seat].key);
        self.slide
            .arrange_keyed(keys.collect(), places.collect(), gap);
        // 卡片垫着谁谁就浮在上面，到卡片淡完：先放下的话卡片盖在它上面，指针也按到卡片上。
        let carried = self.slide.carried().map(|index| there[index]);
        for (index, seat) in there.iter().enumerate() {
            slots[*seat].0 = self.slide.drawn(index);
        }
        for (seat, row) in rows.iter().enumerate() {
            let (top, height) = slots[seat];
            cx.place(*row, 0.0, top);
            cx.lift(*row, carried == Some(seat));
            let stand = &self.comings.seats()[seat];
            let place = Rect::new(
                0,
                top.round() as i32,
                room.width.round() as i32,
                height.round() as i32,
            );
            cx.fade(*row, self.pulling.seated(stand.key, place, stand.leaving));
        }
        if self.slide.is_moving() {
            cx.animate();
        }
        // 卡片垫在拖着的那行底下，放下以后跟着它落到新位置、淡掉。
        match carried {
            Some(seat) => {
                let (top, height) = slots[seat];
                cx.measure(card, Constraints::tight(room.width, height));
                cx.place(card, 0.0, top);
            }
            None => {
                cx.measure(card, Constraints::tight(0.0, 0.0));
                cx.place(card, 0.0, 0.0);
            }
        }
        cx.lift(card, true);
        // 飞着时卡片跟着飞的那个走，原位上不留一张。
        let lift = self.slide.lift();
        cx.fade(card, if self.pulling.is_flying() { 0.0 } else { lift });
        let seats = self.comings.seats();
        let index_of = |key| there.iter().position(|seat| seats[*seat].key == key);
        self.pulling.arrange(cx, lift, index_of);
        constraints.fit(self.frame, Extent::new(room.width, height), cx.scale())
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        let Some(on_move) = self.on_move.clone() else {
            return Status::Ignored;
        };
        match *event {
            Event::PointerPressed {
                y,
                button: PointerButton::Primary,
                ..
            } => {
                let inside = (y - f64::from(cx.bounds().y)) as f32;
                let Some(row) = self.slide.index_at(inside) else {
                    return Status::Ignored;
                };
                self.slide.press(row, y);
                cx.capture_pointer();
                if self.pulling.is_possible() {
                    cx.carry();
                }
                Status::Handled
            }
            Event::PointerMoved { x, y } => {
                let Some(grabbed) = self.slide.grabbed() else {
                    return Status::Ignored;
                };
                // 拉在外面时它的位置回到原处，别的不让位。
                let moved = match self.pull(grabbed, (x, y), cx) {
                    true => self.slide.hold_back(),
                    false => self.slide.drag(y, cx.scale()),
                };
                let change = moved.expect("刚看过按着");
                if change.relayouts() {
                    cx.invalidate(change | self.lines_move());
                }
                Status::Handled
            }
            Event::PointerReleased { .. } => {
                if self.pulling.let_go(self.slide.grabbed(), cx) {
                    cx.invalidate(Change::ANIMATE);
                }
                match self.slide.release() {
                    None => return Status::Ignored,
                    Some(Released::Pressed(_)) => return Status::Handled,
                    Some(Released::Returned) => {}
                    Some(Released::Moved { from, to }) => {
                        self.rename(from, to);
                        cx.update(|app| on_move(app, from, to));
                    }
                }
                cx.invalidate(Change::LAYOUT | self.lines_move());
                Status::Handled
            }
            Event::HoldCancelled => {
                let grabbed = self.slide.grabbed();
                if !self.slide.cancel() {
                    return Status::Ignored;
                }
                self.pulling.take_back(grabbed, cx);
                cx.invalidate(Change::LAYOUT | self.lines_move());
                Status::Handled
            }
            Event::Key(ref input) => {
                let row = |child| self.there().position(|seat| seat + 1 == child);
                let (Some(step), Some(from), None) = (
                    nudge(input, Axis::Vertical),
                    cx.focused_child().and_then(row),
                    self.slide.grabbed(),
                ) else {
                    return Status::Ignored;
                };
                let to = from.checked_add_signed(step);
                if let Some(to) = to.filter(|to| *to < self.slide.count()) {
                    self.nudged = to;
                    self.rename(from, to);
                    cx.update(|app| on_move(app, from, to));
                    cx.invalidate(Change::LAYOUT | Change::REVEAL | self.lines_move());
                }
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }

    fn reveal_area(&self, bounds: Rect) -> Option<Rect> {
        let (top, height) = self.slide.slot(self.nudged);
        Some(Rect::new(
            bounds.x,
            bounds.y + top.round() as i32,
            bounds.width,
            height.round() as i32,
        ))
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let (mut change, running) = self.slide.step(seconds);
        let came = self.comings.step(seconds);
        if self.pulling.step(seconds) || came {
            change |= Change::LAYOUT;
        }
        if change.relayouts() {
            change |= self.lines_move();
        }
        Animation {
            change,
            running: running || !self.comings.is_settled() || self.pulling.is_moving(),
            ..Animation::IDLE
        }
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let Some(inset) = self.divider else {
            return;
        };
        let mut drawn: Vec<(f32, f32)> = self.slide.resting().collect();
        drawn.sort_by(|one, other| one.0.total_cmp(&other.0));
        let (inset, thickness) = (cx.px(inset).round() as i32, cx.scale.round().max(1.0));
        let color = cx.theme.palette.outline.faded(RULE_ALPHA);
        for pair in drawn.windows(2) {
            let middle = (pair[0].1 + pair[1].0 - thickness) / 2.0;
            painter.fill_rect(
                Rect::new(
                    cx.bounds.x + inset,
                    cx.bounds.y + middle.round() as i32,
                    cx.bounds.width - 2 * inset,
                    thickness as i32,
                ),
                color,
            );
        }
    }
}

crate::into_element!(generic Reorder);

impl<S: 'static> Reorder<S> {
    /// 按着第 `index` 行的指针挪到了 `(x, y)`：往上出了这一列、在外面挪、回来了，告诉应用。返回是不是在外面。只认往上：
    /// 排顺序时指针常往左右歪、往下拖过头。
    fn pull(&mut self, index: usize, (x, y): (f64, f64), cx: &mut EventCx<'_, S>) -> bool {
        let bounds = cx.bounds();
        let outside = y < f64::from(bounds.y) - PULL_DISTANCE * f64::from(cx.scale());
        let seat = self.there().nth(index).expect("按着的还在");
        let key = self.comings.seats()[seat].key;
        let home = || {
            let (top, height) = (self.slide.drawn(index), self.slide.slot(index).1);
            Rect::new(0, top.round() as i32, bounds.width, height.round() as i32)
        };
        self.pulling.follow((index, key), home, (x, y), outside, cx)
    }

    fn rename(&mut self, from: usize, to: usize) {
        let name = self.names.remove(from);
        self.names.insert(to, name);
    }

    /// 还要着的里 `key` 是第几行。
    fn index_of(&self, key: Key) -> Option<usize> {
        self.there()
            .position(|seat| self.comings.seats()[seat].key == key)
    }

    /// 还要着的各行在这一串里排第几：序号按它们数，正收着的不算。
    fn there(&self) -> impl Iterator<Item = usize> + '_ {
        let seats = self.comings.seats().iter().enumerate();
        seats.filter(|(_, seat)| !seat.leaving).map(|(at, _)| at)
    }

    /// 各行挪了：线画在行与行中间，跟着挪，整块重画（挪开的行不一定盖得住原来那条线）。
    fn lines_move(&self) -> Change {
        match self.divider {
            Some(_) => Change::PAINT,
            None => Change::NONE,
        }
    }
}

/// 只按着 Alt 的方向键：沿 `axis` 往回挪一个是 -1，往后挪一个是 1；别的键没有。
pub(super) fn nudge(input: &KeyInput, axis: Axis) -> Option<isize> {
    let only_alt = Modifiers {
        alt: true,
        ..Modifiers::default()
    };
    let (back, forward) = match axis {
        Axis::Vertical => (Pressed::Up, Pressed::Down),
        Axis::Horizontal => (Pressed::Left, Pressed::Right),
    };
    match input.key {
        _ if input.modifiers != only_alt => None,
        key if key == back => Some(-1),
        key if key == forward => Some(1),
        _ => None,
    }
}

/// 拖着的东西该落在哪：几个空位（放进去时它画在哪）里离它现在画的地方最近的那个，一样近取前面的。拖过一半就
/// 让位，拖到头就排到头上。按中线有没有过别的中线算的话，拖到头时它出不了这一列，中线正好压在头上那个的中线上，
/// 过不去，换不到头上（2026-12-15 用户：「拖动到最边上不会让位置」）。
pub(super) fn nearest<T>(slots: impl IntoIterator<Item = (T, f32)>, drawn: f32) -> T {
    slots
        .into_iter()
        .min_by(|(_, one), (_, other)| (one - drawn).abs().total_cmp(&(other - drawn).abs()))
        .map(|(slot, _)| slot)
        .expect("至少有它原来的那个空位")
}

/// 拖着的那行底下的卡片：浮层的底色和一圈软影子，圆角和垫着的东西一样。
pub(super) struct LiftCard {
    pub(super) corner: Corner,
}

impl<S: 'static> Widget<S> for LiftCard {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: LiftCard = newer(newer_widget);
        let change = Change::paint_if(&self.corner, &incoming.corner);
        self.corner = incoming.corner;
        change
    }

    fn reach(&self) -> f32 {
        3.0 * LIFT_SHADOW_SIGMA + LIFT_SHADOW_OFFSET
    }

    fn layout(&mut self, _cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        constraints.min
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let palette = &cx.theme.palette;
        let radius = cx.corner(self.corner);
        painter.draw_shadow(
            cx.bounds,
            cx.px(LIFT_SHADOW_OFFSET).round() as i32,
            radius,
            cx.px(LIFT_SHADOW_SIGMA),
            palette.shadow,
        );
        painter.fill_rounded_rect(cx.bounds, radius, palette.popover);
    }
}
