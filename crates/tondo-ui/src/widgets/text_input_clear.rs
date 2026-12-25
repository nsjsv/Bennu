//! 输入框最右边清空的叉（搜索框）：有字才出来，点了清空、交给应用，光标留在框里。

use tondo::accesskit::{Action, Node, Role};
use tondo::{PointerButton, Rect};

use super::{TextInput, CLEAR_INSET, CLEAR_SIDE};
use crate::widget::{access_rect, Change, Event, EventCx, Pressed};

impl<S: 'static> TextInput<S> {
    /// 字离框的右边多远（逻辑像素）。能清空的一直给叉留着地方：出来、收起时字不跟着挪。
    pub(super) fn text_right(&self) -> f32 {
        match self.clear {
            Some(_) => CLEAR_INSET + CLEAR_SIDE,
            None => self.lines.padding().0,
        }
    }

    /// 叉能点的那一块（物理像素，窗口坐标）；空着时没有。
    pub(super) fn clear_area(&self, bounds: Rect, scale: f32) -> Option<Rect> {
        self.clear.as_ref().filter(|_| !self.value.is_empty())?;
        let px = |logical: f32| (logical * scale).round() as i32;
        let side = px(CLEAR_SIDE);
        Some(Rect::new(
            bounds.right() - px(CLEAR_INSET) - side,
            bounds.y + (bounds.height - side) / 2,
            side,
            side,
        ))
    }

    pub(super) fn clear_node(&self, bounds: Rect, scale: f32) -> Option<Node> {
        let area = self.clear_area(bounds, scale)?;
        let mut button = Node::new(Role::Button);
        button.set_label(self.clear.as_deref().expect("有那一块就有名字"));
        button.add_action(Action::Click);
        button.set_bounds(access_rect(area));
        Some(button)
    }

    /// 指针在叉上、按了它：是它的事就用掉。
    pub(super) fn clear_on(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> bool {
        let area = self.clear_area(cx.bounds(), cx.scale());
        let inside = |x: f64, y: f64| area.is_some_and(|area| area.contains(x, y));
        match *event {
            Event::PointerMoved { x, y } if !self.dragging => {
                self.point_at_clear(inside(x, y), cx);
                false
            }
            Event::Hovered(false) => {
                self.point_at_clear(false, cx);
                false
            }
            Event::PointerPressed {
                x,
                y,
                button: PointerButton::Primary,
            } if inside(x, y) => {
                self.empty(cx);
                self.point_at_clear(false, cx);
                true
            }
            Event::Activate(Pressed::Part(0)) => {
                self.empty(cx);
                true
            }
            _ => false,
        }
    }

    fn point_at_clear(&mut self, over: bool, cx: &mut EventCx<'_, S>) {
        cx.invalidate(Change::paint_if(&self.over_clear, &over));
        self.over_clear = over;
    }

    fn empty(&mut self, cx: &mut EventCx<'_, S>) {
        cx.request_focus();
        self.edit.select_all();
        self.edit.insert("");
        self.edited(cx);
    }
}
