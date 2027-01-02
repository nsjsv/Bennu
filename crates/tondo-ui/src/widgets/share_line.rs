//! 一列数下面各画一条细线说占比：从右边往左，越大越长，一列扫下来就看得出谁占得多。变了长短滑过去，没有了收回右边。

use tondo::{Painter, Rect, Spring, SpringParams};

use super::content::Content;
use crate::element::Element;
use crate::units::{fill, Constraints, Extent, Frame};
use crate::widget::{newer, Animation, Change, Children, LayoutCx, PaintCx, Widget};

/// 线多粗，离上面的字多远，离下沿至少多远，比这还短的不画（像掉了一粒灰）（逻辑像素）；多浓。
const THICKNESS: f32 = 2.0;
const BELOW: f32 = 1.5;
const EDGE: f32 = 1.0;
const SHORTEST: f32 = 4.0;
const INK: f32 = 0.35;

/// 占满一格：`content` 靠右、上下居中，下面画占满时的 `share`（0..=1）那么长的一条，没有就不画。格子矮时线往字上靠，不出格。
pub fn share_line<S: 'static>(content: impl Into<Element<S>>, share: Option<f32>) -> Element<S> {
    Element::new(ShareLine {
        content: Content::new(content),
        share: Spring::new(share.unwrap_or(0.0).into(), SpringParams::REARRANGE),
        top: 0,
    })
}

struct ShareLine<S: 'static> {
    content: Content<S>,
    share: Spring,
    /// 线画在多高（从上沿算起，物理像素）。
    top: i32,
}

impl<S: 'static> Widget<S> for ShareLine<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: ShareLine<S> = newer(newer_widget);
        let mut change = Change::layout_if(&self.content.frame(), &incoming.content.frame());
        self.content = incoming.content;
        if self.share.target() != incoming.share.target() {
            self.share.set_target(incoming.share.target());
            change |= Change::ANIMATE;
        }
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        Children::New(vec![self.content.take()])
    }

    fn frame(&self) -> Frame {
        Frame {
            width: fill(),
            height: fill(),
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let content = cx.children()[0];
        let room = Constraints::new(constraints.max.width, constraints.max.height);
        let size = cx.measure(content, room);
        let own = constraints.fit(Widget::<S>::frame(self), size, cx.scale());
        let above = ((own.height - size.height) / 2.0).round();
        cx.place(content, (own.width - size.width).round(), above);
        let lowest = own.height - cx.px(EDGE + THICKNESS);
        self.top = (above + size.height + cx.px(BELOW)).min(lowest).round() as i32;
        own
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let bounds = cx.bounds;
        let length = self.share.value().clamp(0.0, 1.0) as f32 * bounds.width as f32;
        if length < cx.px(SHORTEST) {
            return;
        }
        let length = length.round() as i32;
        let thickness = cx.px(THICKNESS).round() as i32;
        let line = Rect::new(
            bounds.right() - length,
            bounds.y + self.top,
            length,
            thickness,
        );
        painter.fill_rounded_rect(
            line,
            thickness as f32 / 2.0,
            cx.theme.palette.accent.faded(INK),
        );
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        if self.share.is_settled() {
            return Animation::IDLE;
        }
        self.share.step(seconds);
        Animation {
            change: Change::PAINT,
            running: !self.share.is_settled(),
            ..Animation::IDLE
        }
    }
}
