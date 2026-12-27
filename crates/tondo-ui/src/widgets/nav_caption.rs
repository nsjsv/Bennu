//! 一组的小标题：能收起的那组，指针停上来时字亮一点，后面淡出一个箭头说现在是哪样，收起、展开时转过去。点它、拖它归导航管
//! （[`super::arrange`]）。

use std::rc::Rc;

use tondo::accesskit::{Action, Node, Role};
use tondo::{FontWeight, Painter, PointerShape, Rect, Spring, SpringParams, TextLine};

use super::super::appear::Appear;
use super::super::icon::{draw_turned_icon, Icon};
use super::super::press::{hand, quantize};
use super::sizes::{AXIS, INSET};
use super::Fold;
use crate::units::{Constraints, Extent};
use crate::widget::{
    newer, AccessCx, Animation, Change, Event, EventCx, LayoutCx, PaintCx, Pressed, Status, Widget,
};

/// 箭头多大、离字多远（逻辑像素）。
const CHEVRON: f32 = 14.0;
const CHEVRON_GAP: f32 = 4.0;

pub(crate) struct NavCaption<S: 'static> {
    label: String,
    fold: Option<Fold<S>>,
    shaped: Option<(f32, TextLine)>,
    /// 指针停在上面。
    pointed: Appear,
    /// 箭头朝右（0）、朝下（1）。
    turned: Spring,
}

impl<S: 'static> NavCaption<S> {
    pub(super) fn new(label: String, fold: Option<Fold<S>>) -> Self {
        let open = fold.as_ref().is_some_and(|fold| fold.open);
        Self {
            label,
            fold,
            shaped: None,
            pointed: Appear::hidden(),
            turned: Spring::new(f64::from(u8::from(open)), SpringParams::MOTION),
        }
    }

    fn look(&self) -> (i32, i32) {
        let pointed = f64::from(self.pointed.look().opacity());
        (quantize(pointed), quantize(self.turned.value()))
    }
}

impl<S: 'static> Widget<S> for NavCaption<S> {
    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<Node> {
        if self.label.is_empty() {
            return None;
        }
        let Some(fold) = &self.fold else {
            let mut node = Node::new(Role::Label);
            node.set_value(self.label.as_str());
            return Some(node);
        };
        let mut node = Node::new(Role::Button);
        node.set_label(self.label.as_str());
        node.set_expanded(fold.open);
        node.add_action(Action::Click);
        Some(node)
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: NavCaption<S> = newer(newer_widget);
        let mut change = Change::NONE;
        if self.label != incoming.label {
            self.label = incoming.label;
            self.shaped = None;
            change |= Change::LAYOUT | Change::PAINT;
        }
        if self.turned.target() != incoming.turned.target() {
            self.turned.set_target(incoming.turned.target());
            change |= Change::ANIMATE | Change::ACCESS;
        }
        self.fold = incoming.fold;
        change
    }

    fn pointer_shape(&self) -> PointerShape {
        hand(self.fold.is_some())
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let size = cx.font_px(cx.theme().text.caption);
        if self.shaped.as_ref().is_none_or(|(at, _)| *at != size) {
            let line = cx.text().line(&self.label, size, FontWeight::Medium);
            self.shaped = Some((size, line));
        }
        constraints.min
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let before = self.look();
        self.pointed.step(seconds);
        self.turned.step(seconds);
        Animation {
            change: Change::paint_if(&before, &self.look()),
            running: !(self.pointed.is_settled() && self.turned.is_settled()),
            ..Animation::IDLE
        }
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let Some((_, line)) = &self.shaped else {
            return;
        };
        let (bounds, palette) = (cx.bounds, &cx.theme.palette);
        let pointed = self.pointed.look().opacity();
        let color = palette.muted.mix(palette.text, pointed);
        let x = bounds.x + cx.px(INSET).round() as i32;
        let y = bounds.y + ((bounds.height as f32 - line.height()) / 2.0).round() as i32;
        // 右边留给「+」和箭头：长了截断。
        let taken = cx.px(2.0 * AXIS + CHEVRON_GAP + CHEVRON).round() as i32;
        let room = bounds.right() - taken - x;
        line.draw_fitted(painter, cx.text, x, y, room, color);
        if self.fold.is_none() || pointed == 0.0 {
            return;
        }
        let side = cx.px(CHEVRON).round() as i32;
        let text_end = x + (line.width().ceil() as i32).min(room);
        let frame = Rect::new(
            text_end + cx.px(CHEVRON_GAP).round() as i32,
            bounds.y + (bounds.height - side) / 2,
            side,
            side,
        );
        let turn = self.turned.value() as f32 * std::f32::consts::FRAC_PI_2;
        let color = palette.muted.faded(pointed);
        draw_turned_icon(painter, &Icon::ChevronRight, frame, turn, color);
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        let Some(fold) = &self.fold else {
            return Status::Ignored;
        };
        match event {
            Event::Hovered(inside) => {
                match inside {
                    true => self.pointed.come(),
                    false => self.pointed.leave(),
                }
                cx.invalidate(Change::ANIMATE);
                Status::Ignored
            }
            // 读屏软件点的；指针按下的归导航，还要看是不是拖。
            Event::Activate(Pressed::Itself) => {
                let on_toggle = Rc::clone(&fold.on_toggle);
                cx.update(move |app| on_toggle(app));
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }
}
