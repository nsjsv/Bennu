//! 等一会儿才淡入的内容（加载中的转圈和字）：等的东西很快就到了就一直空着、不闪一下，等久了才慢慢浮出来。

use std::time::Duration;

use tondo::Spring;

use super::press::GLIDE;

use crate::element::Element;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{newer, Animation, Change, Children, Event, EventCx, LayoutCx, Status, Widget};

/// `content` 出现 `delay` 以后才淡入；之前占着地方、看不见。换描述不重新计时：同一处一直在等就一直算。
pub fn delayed<S: 'static>(content: impl Into<Element<S>>, delay: Duration) -> Delayed<S> {
    let content = content.into();
    Delayed {
        frame: content.widget.frame(),
        content: Some(content),
        delay,
        timing: false,
        shown: Spring::new(0.0, GLIDE),
        alpha: 0,
    }
}

pub struct Delayed<S: 'static> {
    content: Option<Element<S>>,
    frame: Frame,
    delay: Duration,
    /// 已经要过叫醒：新建以后头一步动画时要，只要一次。
    timing: bool,
    shown: Spring,
    /// 画出来多浓（按 1/255）。
    alpha: u8,
}

impl<S: 'static> Delayed<S> {
    fn look(&self) -> u8 {
        (self.shown.value().clamp(0.0, 1.0) * 255.0).round() as u8
    }
}

impl<S: 'static> Widget<S> for Delayed<S> {
    /// 只摆子控件，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Delayed<S> = newer(newer_widget);
        let change = Change::layout_if(&self.frame, &incoming.frame);
        self.frame = incoming.frame;
        self.content = incoming.content;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        match self.content.take() {
            Some(content) => Children::New(vec![content]),
            None => Children::Keep,
        }
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let Some(&content) = cx.children().first() else {
            return Extent::ZERO;
        };
        let extent = cx.measure(content, constraints);
        cx.place(content, 0.0, 0.0);
        self.alpha = self.look();
        cx.fade(content, f32::from(self.alpha) / 255.0);
        extent
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match event {
            Event::Wake => {
                self.shown.set_target(1.0);
                cx.invalidate(Change::ANIMATE);
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        // 新建的控件框架推一步：从这时起计时。
        let wake = (!self.timing).then_some(self.delay);
        self.timing = true;
        self.shown.step(seconds);
        Animation {
            change: Change::layout_if(&self.alpha, &self.look()),
            running: !self.shown.is_settled(),
            wake,
            ..Animation::IDLE
        }
    }
}

crate::into_element!(generic Delayed);
