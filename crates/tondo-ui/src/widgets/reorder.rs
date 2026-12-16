//! 能拖着换顺序的一列（右键菜单里各项的顺序）：按住一行拖开，它浮起来跟着指针走，别的行滑开让出
//! 位置；松手报从第几行挪到第几行。应用在回调里就把顺序改掉，下一份描述就是新顺序，各行从松手时画的
//! 地方滑到新位置。行里自己接按下的（开关、按钮）照常点，从那里拖不起来。

use std::rc::Rc;

use tondo::{Painter, PointerButton, Rect, Spring, SpringParams};

use super::layout::RULE_ALPHA;
use crate::element::Element;
use crate::theme::Corner;
use crate::units::{fill, Constraints, Extent, Frame, Length};
use crate::widget::{newer, Animation, Change, Event, EventCx, LayoutCx, PaintCx, Status, Widget};

/// 按下以后挪出这么远（逻辑像素）才算拖，手抖一下不算。
pub(super) const DRAG_THRESHOLD: f64 = 4.0;
/// 拖着的那一行底下浮起来的卡片：影子多软、往下多少（逻辑像素）。
const LIFT_SHADOW_SIGMA: f32 = 8.0;
const LIFT_SHADOW_OFFSET: f32 = 3.0;

type MoveAction<S> = Rc<dyn Fn(&mut S, usize, usize)>;

pub struct Reorder<S: 'static> {
    gap: f32,
    /// 相邻两行中间画细线时两头缩进多少（逻辑像素）；`None` 不画。
    divider: Option<f32>,
    frame: Frame,
    on_move: Option<MoveAction<S>>,
    grab: Option<Grab>,
    /// 每行画在离排好的位置多远（物理像素）：让位、放下时顺着滑。
    shifts: Vec<Spring>,
    /// 上次排版每行的顶和高、行间隔（物理像素，离自己的顶多远）。
    slots: Vec<(f32, f32)>,
    gap_px: f32,
    /// 卡片垫在第几行底下：拖着的那行，放下后它落位、卡片淡掉的这一会儿还是它。
    carried: Option<usize>,
    /// 卡片浮起来了几成。
    lift: Spring,
    painted: (Vec<i32>, i32),
}

/// 按住的那一行。
#[derive(Clone, Copy, Debug)]
struct Grab {
    row: usize,
    /// 按下时、现在指针的竖坐标（窗口里的物理像素）。
    from: f64,
    at: f64,
    /// 挪开过手抖的距离，在拖了。
    dragging: bool,
}

/// `reorder(rows)`：能拖着换顺序的一列行，默认占满宽，行间隔 `gap`（`.gap(…)` 改）。
pub fn reorder<S: 'static>(rows: Vec<Element<S>>) -> ReorderElement<S> {
    ReorderElement {
        widget: Reorder {
            gap: 0.0,
            divider: None,
            frame: Frame {
                width: fill(),
                height: Length::Hug,
            },
            on_move: None,
            grab: None,
            shifts: Vec::new(),
            slots: Vec::new(),
            gap_px: 0.0,
            carried: None,
            lift: Spring::new(0.0, SpringParams::FADE),
            painted: (Vec::new(), 0),
        },
        rows,
    }
}

/// 还没交给树的 [`Reorder`] 和它的行。
pub struct ReorderElement<S: 'static> {
    widget: Reorder<S>,
    rows: Vec<Element<S>>,
}

impl<S: 'static> ReorderElement<S> {
    pub fn gap(mut self, logical: f32) -> Self {
        self.widget.gap = logical;
        self
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.widget.frame.width = width.into();
        self
    }

    /// 相邻两行中间画一条和 [`crate::rule`] 一样的细线，两头缩进 `inset`（逻辑像素）。线按这一帧各行画在哪算，
    /// 让位时跟着走；拖着的那行浮在卡片上，自己不带线。行里不要再自己画线：拖起来时线会跟着那行走。
    pub fn divided(mut self, inset: f32) -> Self {
        self.widget.divider = Some(inset);
        self
    }

    /// 拖完松手时：第 `from` 行挪到了第 `to` 个位置（`to` 是挪好以后的序号）。应用在这里改顺序。
    pub fn on_move(mut self, action: impl Fn(&mut S, usize, usize) + 'static) -> Self {
        self.widget.on_move = Some(Rc::new(action));
        self
    }
}

impl<S: 'static> From<ReorderElement<S>> for Element<S> {
    fn from(element: ReorderElement<S>) -> Self {
        // 第一个子控件是拖着时垫在那行底下的卡片：和那行一起抬起来，画在别的行上面、那行下面。
        let mut children = vec![Element::new(LiftCard {
            corner: Corner::Control,
        })];
        children.extend(element.rows);
        Element::with_children(element.widget, children)
    }
}

impl<S: 'static> Reorder<S> {
    /// 拖着的那行离排好的位置多远（物理像素）：跟着指针，出不了这一列。
    fn dragged_offset(&self, grab: &Grab) -> f32 {
        let (top, height) = self.slots[grab.row];
        let bottom = self.slots.last().map_or(0.0, |(top, height)| top + height);
        ((grab.at - grab.from) as f32).clamp(-top, bottom - top - height)
    }

    /// 拖着的那行现在该落在第几个位置：放到第几个时它的顶离现在画的地方最近（[`nearest`]）。
    fn target(&self, grab: &Grab) -> usize {
        let drawn = self.slots[grab.row].0 + self.dragged_offset(grab);
        // 放到第 n 个时它的顶：前面 n 行（不算它自己）连同间隔摞起来多高。
        let mut top = 0.0;
        let mut slots = vec![(0, top)];
        let rest = self
            .slots
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != grab.row);
        for (position, (_, (_, height))) in rest.enumerate() {
            top += height + self.gap_px;
            slots.push((position + 1, top));
        }
        nearest(slots, drawn)
    }

    /// 拖着第 `row` 行、它要落在 `target` 时，第 `index` 行该让开多远。
    fn yield_distance(&self, row: usize, target: usize, index: usize, gap: f32) -> f32 {
        let step = self.slots[row].1 + gap;
        if row < target && (row + 1..=target).contains(&index) {
            -step
        } else if target < row && (target..row).contains(&index) {
            step
        } else {
            0.0
        }
    }

    /// 松手、应用把第 `from` 行挪到了 `to`：各行的位移换成按新顺序算，从现在画的地方滑到新位置。
    fn settle_moved(&mut self, from: usize, to: usize, dragged: f32) {
        let mut heights: Vec<f32> = self.slots.iter().map(|(_, height)| *height).collect();
        let mut drawn: Vec<f32> = self
            .slots
            .iter()
            .zip(&self.shifts)
            .map(|((top, _), shift)| top + shift.value() as f32)
            .collect();
        drawn[from] = self.slots[from].0 + dragged;
        let height = heights.remove(from);
        heights.insert(to, height);
        let top = drawn.remove(from);
        drawn.insert(to, top);
        let mut natural = 0.0;
        for (index, height) in heights.iter().enumerate() {
            let mut shift = Spring::new(f64::from(drawn[index] - natural), SpringParams::MOTION);
            shift.set_target(0.0);
            self.shifts[index] = shift;
            self.slots[index] = (natural, *height);
            natural += height + self.gap_px;
        }
    }
}

impl<S: 'static> Widget<S> for Reorder<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Reorder<S> = newer(newer_widget);
        let change = Change::layout_if(&(self.gap, self.frame), &(incoming.gap, incoming.frame))
            | Change::paint_if(&self.divider, &incoming.divider);
        self.gap = incoming.gap;
        self.divider = incoming.divider;
        self.frame = incoming.frame;
        self.on_move = incoming.on_move;
        // 行可能多了少了：按新的一份重排。
        change | Change::LAYOUT
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let children = cx.children();
        let Some((&card, rows)) = children.split_first() else {
            return Extent::ZERO;
        };
        let room = constraints.inside(self.frame, cx.scale()).max;
        let gap = cx.px(self.gap);
        self.gap_px = gap;
        let mut top = 0.0;
        self.slots.clear();
        for row in rows {
            let size = cx.measure(*row, Constraints::new(room.width, f32::INFINITY));
            self.slots.push((top, size.height));
            top += size.height + gap;
        }
        let height = (top - gap).max(0.0);
        self.shifts
            .resize(rows.len(), Spring::new(0.0, SpringParams::MOTION));
        if self.grab.is_some_and(|grab| grab.row >= rows.len()) {
            self.grab = None;
        }
        if self.carried.is_some_and(|row| row >= rows.len()) {
            self.carried = None;
        }
        let dragging = self.grab.filter(|grab| grab.dragging);
        if let Some(grab) = dragging {
            self.carried = Some(grab.row);
            let target = self.target(&grab);
            for index in 0..rows.len() {
                let distance = self.yield_distance(grab.row, target, index, gap);
                self.shifts[index].set_target(f64::from(distance));
            }
        }
        // 卡片垫在拖着的那行底下，放下以后跟着它落到新位置、淡掉。
        self.lift
            .set_target(f64::from(u8::from(dragging.is_some())));
        if dragging.is_none() && self.lift.is_settled() {
            self.carried = None;
        }
        // 卡片垫着谁谁就浮在上面，到卡片淡完：先放下的话卡片盖在它上面，指针也按到卡片上。
        for (index, row) in rows.iter().enumerate() {
            let offset = match dragging {
                Some(grab) if grab.row == index => self.dragged_offset(&grab),
                _ => self.shifts[index].value() as f32,
            };
            cx.place(*row, 0.0, self.slots[index].0 + offset);
            cx.lift(*row, self.carried == Some(index));
        }
        // 让位、落位、卡片浮起是排版时才定下的，要说一声才有人推。
        if !self.lift.is_settled() || self.shifts.iter().any(|shift| !shift.is_settled()) {
            cx.animate();
        }
        match self.carried {
            Some(index) => {
                let (row_top, row_height) = self.slots[index];
                let offset = match dragging {
                    Some(grab) => self.dragged_offset(&grab),
                    None => self.shifts[index].value() as f32,
                };
                cx.measure(card, Constraints::tight(room.width, row_height));
                cx.place(card, 0.0, row_top + offset);
            }
            None => {
                cx.measure(card, Constraints::tight(0.0, 0.0));
                cx.place(card, 0.0, 0.0);
            }
        }
        cx.lift(card, true);
        cx.fade(card, self.lift.value().clamp(0.0, 1.0) as f32);
        constraints.fit(self.frame, Extent::new(room.width, height), cx.scale())
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        if self.on_move.is_none() {
            return Status::Ignored;
        }
        match *event {
            Event::PointerPressed {
                y,
                button: PointerButton::Primary,
                ..
            } => {
                let inside = (y - f64::from(cx.bounds().y)) as f32;
                let Some(row) = self
                    .slots
                    .iter()
                    .position(|(top, height)| (*top..top + height).contains(&inside))
                else {
                    return Status::Ignored;
                };
                self.grab = Some(Grab {
                    row,
                    from: y,
                    at: y,
                    dragging: false,
                });
                cx.capture_pointer();
                Status::Handled
            }
            Event::PointerMoved { y, .. } => {
                let Some(grab) = &mut self.grab else {
                    return Status::Ignored;
                };
                grab.at = y;
                if !grab.dragging && (y - grab.from).abs() >= DRAG_THRESHOLD * f64::from(cx.scale())
                {
                    grab.dragging = true;
                }
                if grab.dragging {
                    cx.invalidate(Change::LAYOUT | self.lines_move());
                }
                Status::Handled
            }
            Event::PointerReleased { .. } => {
                let Some(grab) = self.grab.take() else {
                    return Status::Ignored;
                };
                if !grab.dragging {
                    return Status::Handled;
                }
                let target = self.target(&grab);
                let dragged = self.dragged_offset(&grab);
                self.carried = Some(target);
                if target == grab.row {
                    // 没挪位置：回原处。
                    let mut shift = Spring::new(f64::from(dragged), SpringParams::MOTION);
                    shift.set_target(0.0);
                    self.shifts[grab.row] = shift;
                } else {
                    self.settle_moved(grab.row, target, dragged);
                    let action = Rc::clone(self.on_move.as_ref().expect("开头看过有"));
                    cx.update(|app| action(app, grab.row, target));
                }
                cx.invalidate(Change::LAYOUT | self.lines_move());
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let mut running = false;
        for shift in &mut self.shifts {
            shift.step(seconds);
            running |= !shift.is_settled();
        }
        self.lift.step(seconds);
        running |= !self.lift.is_settled();
        let painted = (
            self.shifts
                .iter()
                .map(|shift| shift.value().round() as i32)
                .collect(),
            (self.lift.value() * 255.0).round() as i32,
        );
        let mut change = Change::layout_if(&self.painted, &painted);
        if change.relayouts() {
            change |= self.lines_move();
        }
        self.painted = painted;
        Animation {
            change,
            running,
            ..Animation::IDLE
        }
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let Some(inset) = self.divider else {
            return;
        };
        let mut drawn: Vec<(f32, f32)> = self
            .slots
            .iter()
            .zip(&self.shifts)
            .enumerate()
            .filter(|(index, _)| self.carried != Some(*index))
            .map(|(_, ((top, height), shift))| {
                let top = top + shift.value() as f32;
                (top, top + height)
            })
            .collect();
        drawn.sort_by(|one, other| one.0.total_cmp(&other.0));
        let (inset, thickness) = (cx.px(inset).round() as i32, cx.scale.round().max(1.0));
        let color = cx.theme.palette.outline.with_alpha(RULE_ALPHA);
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

impl<S: 'static> Reorder<S> {
    /// 各行挪了：线画在行与行中间，跟着挪，整块重画（挪开的行不一定盖得住原来那条线）。
    fn lines_move(&self) -> Change {
        match self.divider {
            Some(_) => Change::PAINT,
            None => Change::NONE,
        }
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
