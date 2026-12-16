//! 滚动区：内容比看得见的地方长时上下滚。

use tondo::{Axis, Painter, Rect};

use super::scroller::{Scroller, GUTTER};
use crate::element::Element;
use crate::theme::Tone;
use crate::units::{fill, Constraints, Extent, Frame, Length};
use crate::widget::{
    newer, Animation, Change, Children, Event, EventCx, LayoutCx, Overflow, PaintCx, Status, Widget,
};

/// 滚轮一格滚多远（逻辑像素）。
const WHEEL_STEP: f64 = 60.0;

pub struct Scroll<S: 'static> {
    /// 新描述带来的内容，交给树以后就空了。
    content: Option<Element<S>>,
    background: Option<Tone>,
    frame: Frame,
    scroller: Scroller,
}

/// 内容比看得见的地方长时上下滚。默认占满给它的地方。底色默认是窗口底，放在卡片上时用
/// `.background(Tone::Card)`：滚动时直接挪像素，底色得是它自己画的一整块。
pub fn scroll<S: 'static>(content: impl Into<Element<S>>) -> Scroll<S> {
    Scroll {
        content: Some(content.into()),
        background: None,
        frame: Frame {
            width: fill(),
            height: fill(),
        },
        scroller: Scroller::new(Axis::Vertical),
    }
}

impl<S: 'static> Scroll<S> {
    pub fn background(mut self, tone: Tone) -> Self {
        self.background = Some(tone);
        self
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.frame.width = width.into();
        self
    }

    pub fn height(mut self, height: impl Into<Length>) -> Self {
        self.frame.height = height.into();
        self
    }
}

impl<S: 'static> Widget<S> for Scroll<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Scroll<S> = newer(newer_widget);
        let change = Change::layout_if(&self.frame, &incoming.frame)
            | Change::paint_if(&self.background, &incoming.background);
        self.content = incoming.content;
        self.background = incoming.background;
        self.frame = incoming.frame;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let content = self.content.take().expect("每份新描述都带着内容");
        Children::New(vec![content, self.scroller.thumb_element()])
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let scale = cx.scale();
        let children = cx.children();
        let (content, thumb) = (children[0], children[1]);
        let gutter = GUTTER * scale;
        let room = (constraints.max.width - gutter).max(0.0);
        // 横向和看得见的一样宽，竖向多长都行。
        let content_constraints = Constraints {
            min: Extent::new(room, 0.0),
            max: Extent::new(room, f32::INFINITY),
        };
        let measured = cx.measure(content, content_constraints);
        let own = constraints.fit(
            self.frame,
            Extent::new(measured.width + gutter, measured.height),
            scale,
        );
        let offset = self.scroller.arrange(
            f64::from(measured.height / scale),
            f64::from(own.height / scale),
            scale,
        );
        cx.place(content, 0.0, -(offset as f32));
        let (width, height) = (own.width.round() as i32, own.height.round() as i32);
        let gutter = Rect::from_edges(width - gutter.round() as i32, 0, width, height);
        self.scroller.place_thumb(cx, thumb, gutter);
        own
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let color = self
            .background
            .map_or(cx.window, |tone| cx.theme.palette.tone(tone));
        painter.clear(cx.bounds, color);
        cx.paint_glow(painter);
    }

    fn overflow(&self) -> Overflow {
        Overflow::Scroll
    }

    fn scroll_area(&self, bounds: Rect) -> Rect {
        self.scroller.beside_gutter(bounds, bounds)
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        // 里面拿着焦点的控件没用掉的翻页键、Home、End：翻一屏、到头。
        if let Event::Key(input) = event {
            let modified = input.modifiers.ctrl || input.modifiers.alt || input.modifiers.shift;
            if modified || !self.scroller.page(input.key) {
                return Status::Ignored;
            }
            cx.invalidate(Change::ANIMATE);
            return Status::Handled;
        }
        self.scroller.event(event, cx, WHEEL_STEP)
    }

    fn reveal(&mut self, area: Rect, bounds: Rect) -> Change {
        let scale = f64::from(self.scroller.scale());
        let offset = self.scroller.pixel_offset() as f64;
        let top = (f64::from(area.y - bounds.y) + offset) / scale;
        let bottom = (f64::from(area.bottom() - bounds.y) + offset) / scale;
        self.scroller.reveal(top, bottom);
        Change::ANIMATE
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.scroller.animate(seconds)
    }
}

crate::into_element!(generic Scroll);
