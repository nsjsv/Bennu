//! 同一个地方换成另一样东西（地址栏的输入框换回一段段的路径）：新的马上在底下，旧的盖在上面淡掉。换没换按内容的
//! key 认。
//!
//! 旧的应用已经不再描述，这里留着原来那棵子树，期间点不到、Tab 不到（[`LayoutCx::inert`]），淡完从树里拿掉。它还会
//! 重新排版，所以只能给自己带着全部内容的控件用；照应用状态现生成条目的（列表）用 [`crate::fade_in`]。

use super::appear::{Appear, Appearance};
use crate::element::{Element, Key};
use crate::tree::NodeId;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{newer, Animation, Change, Children, LayoutCx, Slot, Widget};

pub struct Swap<S: 'static> {
    /// 新描述带来的内容：没换就照常更新，换了留到排版时，那时才能留着旧的、另建新的。
    incoming: Option<Element<S>>,
    frame: Frame,
    key: Option<Key>,
    /// 盖在上面淡掉的那一个。
    leaving: Option<NodeId>,
    /// 旧的还剩几成。
    fading: Appear,
    painted: Appearance,
}

/// `content` 换了 key 时，原来的盖在上面淡掉。
pub fn swap<S: 'static>(content: Element<S>) -> Swap<S> {
    Swap {
        frame: content.widget.frame(),
        key: content.key,
        incoming: Some(content),
        leaving: None,
        fading: Appear::hidden(),
        painted: Appearance::HIDDEN,
    }
}

impl<S: 'static> Swap<S> {
    /// 新描述还是现在这一样、也没有正在淡掉的：照常就地更新就行。
    fn in_place(&self, incoming: Option<Key>) -> bool {
        self.leaving.is_none() && incoming == self.key
    }
}

impl<S: 'static> Widget<S> for Swap<S> {
    /// 只摆子控件，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Swap<S> = newer(newer_widget);
        let change = Change::layout_if(&self.frame, &incoming.frame);
        self.frame = incoming.frame;
        self.incoming = incoming.incoming;
        match self.in_place(incoming.key) {
            true => change,
            false => change | Change::LAYOUT,
        }
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let key = self.incoming.as_ref().and_then(|content| content.key);
        match self.in_place(key) {
            true => Children::New(self.incoming.take().into_iter().collect()),
            false => Children::Keep,
        }
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        if let Some(content) = self.incoming.take() {
            let current = cx.children()[0];
            if content.key == self.key {
                cx.update_child(current, content);
            } else {
                // 上一个还没淡完又换了：它直接拿掉，只留刚换走的这一个。
                self.key = content.key;
                cx.set_children(vec![Slot::New(content), Slot::Keep(current)]);
                self.leaving = Some(current);
                self.fading = Appear::shown();
                self.fading.leave();
                self.painted = self.fading.look();
                cx.animate();
            }
        }
        if self.leaving.is_some() && self.fading.is_settled() {
            let current = cx.children()[0];
            cx.set_children(vec![Slot::Keep(current)]);
            self.leaving = None;
        }
        let current = cx.children()[0];
        let size = cx.measure(current, constraints);
        cx.place(current, 0.0, 0.0);
        if let Some(leaving) = self.leaving {
            cx.measure(leaving, Constraints::tight(size.width, size.height));
            cx.place(leaving, 0.0, 0.0);
            cx.fade(leaving, self.painted.opacity());
            cx.inert(leaving, true);
        }
        size
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let was_running = !self.fading.is_settled();
        self.fading.step(seconds);
        let running = !self.fading.is_settled();
        let look = self.fading.look();
        // 停下的那一帧一定重排一次：淡完的那个在排版里拿掉。
        let change = match was_running && !running {
            true => Change::LAYOUT,
            false => Change::layout_if(&self.painted, &look),
        };
        self.painted = look;
        Animation {
            change,
            running,
            ..Animation::IDLE
        }
    }
}

crate::into_element!(generic Swap);
