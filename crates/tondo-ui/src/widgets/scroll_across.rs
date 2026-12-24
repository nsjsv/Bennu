//! 横着放不下就横着滚的一条（路径栏）：里面的东西照看得见的宽排，排出来比它宽（比如 [`crate::squeeze`] 缩到底）
//! 时横着滚。
//! 这一条只能横着滚，滚轮上下转也是横着滚；触控板横着滑、按着 Shift 转滚轮照常。不画滚动条：路径下面多一根线
//! 只是噪音。`.end_on(key)` 的 `key` 换了就滑到最右（路径换了，露出现在在的那一段）；第一次排版直接在最右。贴着
//! 最右时宽度变了（窗口拉窄、拉宽）照样贴着最右，现在在的那一段不被挤出去。

use super::scroll::WHEEL_STEP;
use super::scroller::Scroller;
use crate::element::Element;
use crate::units::{fill, Axis, Constraints, Extent, Frame, Length};
use crate::widget::{
    newer, Animation, Change, Children, Event, EventCx, LayoutCx, Overflow, Status, Widget,
};

pub struct ScrollAcross<S: 'static> {
    /// 新描述带来的内容，交给树以后就空了。
    content: Option<Element<S>>,
    /// 换了就滑到最右；`shown` 是已经滑过去的那个，还没排过版是 `None`。
    end_key: u64,
    shown: Option<u64>,
    across: Scroller,
}

/// `content` 照看得见的宽排，排出来更宽时横着滚。
pub fn scroll_across<S: 'static>(content: impl Into<Element<S>>) -> ScrollAcross<S> {
    ScrollAcross {
        content: Some(content.into()),
        end_key: 0,
        shown: None,
        across: Scroller::new(Axis::Horizontal),
    }
}

impl<S: 'static> ScrollAcross<S> {
    /// `key` 换了就滑到最右。
    pub fn end_on(mut self, key: u64) -> Self {
        self.end_key = key;
        self
    }
}

impl<S: 'static> Widget<S> for ScrollAcross<S> {
    /// 只摆内容，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: ScrollAcross<S> = newer(newer_widget);
        let change = Change::layout_if(&self.end_key, &incoming.end_key);
        self.content = incoming.content;
        self.end_key = incoming.end_key;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        Children::New(vec![self.content.take().expect("每份新描述都带着内容")])
    }

    fn frame(&self) -> Frame {
        Frame {
            width: fill(),
            height: Length::Hug,
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let scale = cx.scale();
        let own = constraints.max;
        let content = cx.children()[0];
        let extent = cx.measure(content, Constraints::new(own.width, own.height));
        let width = extent.width.max(own.width);
        let (content_width, viewport) = (f64::from(width / scale), f64::from(own.width / scale));
        // 按上次的宽量：停在最右没有。
        let at_end = self.across.resting_at_end();
        self.across.arrange(content_width, viewport, scale);
        if self.shown != Some(self.end_key) {
            match self.shown {
                Some(_) => {
                    self.across.reveal(content_width, content_width);
                    cx.animate();
                }
                None => self.across.hold(content_width),
            }
            self.shown = Some(self.end_key);
        } else if at_end {
            self.across.hold(content_width);
        }
        let offset = self.across.arrange(content_width, viewport, scale) as f32;
        cx.place(content, -offset, 0.0);
        Extent::new(
            own.width,
            extent.height.clamp(constraints.min.height, own.height),
        )
    }

    fn overflow(&self) -> Overflow {
        Overflow::Clip
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        // 只能横着滚：上下转的滚轮也当横着滚。
        let across = match *event {
            Event::Scroll {
                x,
                y,
                axis: Axis::Vertical,
                delta,
            } => Event::Scroll {
                x,
                y,
                axis: Axis::Horizontal,
                delta,
            },
            _ => event.clone(),
        };
        self.across.event(&across, cx, WHEEL_STEP)
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.across.animate(seconds)
    }
}

crate::into_element!(generic ScrollAcross);
