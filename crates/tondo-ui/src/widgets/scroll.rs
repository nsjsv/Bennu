//! 滚动区：内容比看得见的地方长时上下滚。

use tondo::{Axis, Painter, Rect};

use super::glass::glass;
use super::scroller::{Scroller, GUTTER};
use crate::element::Element;
use crate::theme::{Corner, Tone};
use crate::units::{fill, Constraints, Extent, Frame, Length};
use crate::widget::{
    newer, Animation, Change, Children, Event, EventCx, LayoutCx, Overflow, PaintCx, Status, Widget,
};

/// 滚轮一格滚多远（逻辑像素）。
pub(super) const WHEEL_STEP: f64 = 60.0;

pub struct Scroll<S: 'static> {
    /// 新描述带来的内容、顶栏，交给树以后就空了。
    content: Option<Element<S>>,
    header: Option<Element<S>>,
    background: Option<Tone>,
    frame: Frame,
    scroller: Scroller,
    /// 顶栏多高（物理像素，上次排版量的；没有顶栏是 0）：看得清的、滚动条、翻页都从它下面算起。
    top: i32,
}

/// 内容比看得见的地方长时上下滚。默认占满给它的地方。底色默认是窗口底，放在卡片上时用
/// `.background(Tone::Card)`：滚动时直接挪像素，底色得是它自己画的一整块。
pub fn scroll<S: 'static>(content: impl Into<Element<S>>) -> Scroll<S> {
    Scroll {
        content: Some(content.into()),
        header: None,
        background: None,
        frame: Frame {
            width: fill(),
            height: fill(),
        },
        scroller: Scroller::new(Axis::Vertical),
        top: 0,
    }
}

impl<S: 'static> Scroll<S> {
    pub fn background(mut self, tone: Tone) -> Self {
        self.background = Some(tone);
        self
    }

    /// 钉在顶上的一条（标题、返回、关闭）：内容一开始排在它下面，往下滚时从它底下滚过去，隔着它看得见糊开的
    /// 内容（毛玻璃，盖的是滚动区的底色）。滚动条、翻页、把控件滚出来都只算它下面那段。
    pub fn header(mut self, header: impl Into<Element<S>>) -> Self {
        self.header = Some(header.into());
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
        self.header = incoming.header;
        self.background = incoming.background;
        self.frame = incoming.frame;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let content = self.content.take().expect("每份新描述都带着内容");
        // 顶栏放最前（Tab、读屏先到它），排版时抬起来画在内容上面。
        let mut children: Vec<Element<S>> = self
            .header
            .take()
            .map(|header| glass(self.background, header))
            .into_iter()
            .collect();
        children.extend([content, self.scroller.thumb_element()]);
        Children::New(children)
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let scale = cx.scale();
        let (header, content, thumb) = match cx.children()[..] {
            [header, content, thumb] => (Some(header), content, thumb),
            [content, thumb] => (None, content, thumb),
            _ => unreachable!("滚动区的子控件是内容、滚动条，有顶栏时还有它"),
        };
        let gutter = GUTTER * scale;
        let room = (constraints.max.width - gutter).max(0.0);
        // 横向和看得见的一样宽，竖向多长都行。
        let content_constraints = Constraints {
            min: Extent::new(room, 0.0),
            max: Extent::new(room, f32::INFINITY),
        };
        let measured = cx.measure(content, content_constraints);
        let natural = |top: f32| Extent::new(measured.width + gutter, measured.height + top);
        // 顶栏横着占满（滚动条那一条上面也是它），多高按它自己的。
        let width = constraints.fit(self.frame, natural(0.0), scale).width;
        let top = header.map_or(0.0, |header| {
            let size = cx.measure(
                header,
                Constraints {
                    min: Extent::new(width, 0.0),
                    max: Extent::new(width, constraints.max.height),
                },
            );
            cx.place(header, 0.0, 0.0);
            cx.lift(header, true);
            size.height.round()
        });
        let own = constraints.fit(self.frame, natural(top), scale);
        let offset = self.scroller.arrange(
            f64::from(measured.height / scale),
            f64::from((own.height - top).max(0.0) / scale),
            scale,
        );
        cx.place(content, 0.0, top - offset as f32);
        let (width, height) = (own.width.round() as i32, own.height.round() as i32);
        self.top = top as i32;
        let gutter = Rect::from_edges(width - gutter.round() as i32, self.top, width, height);
        self.scroller.place_thumb(cx, thumb, gutter);
        own
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let color = self
            .background
            .map_or(cx.window, |tone| cx.theme.palette.tone(tone));
        painter.clear(cx.bounds, color);
        // 顶栏那几行的悬停底由顶栏的玻璃画在玻璃上面，画在这里会被糊开、盖住。
        let bounds = cx.bounds;
        let below = Rect::from_edges(
            bounds.x,
            bounds.y + self.top,
            bounds.right(),
            bounds.bottom(),
        );
        cx.paint_glow(&mut painter.clipped(below), Corner::Square);
    }

    fn overflow(&self) -> Overflow {
        Overflow::Scroll
    }

    fn scroll_area(&self, bounds: Rect) -> Rect {
        self.scroller.beside_gutter(bounds, bounds)
    }

    fn scroll_view(&self, bounds: Rect) -> Rect {
        let area = self.scroll_area(bounds);
        Rect::from_edges(
            area.x,
            area.y.max(bounds.y + self.top),
            area.right(),
            area.bottom(),
        )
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

    fn scroll_by(&mut self, distance: f64) -> Option<Change> {
        self.scroller.shift(distance);
        Some(Change::ANIMATE)
    }

    fn reveal(&mut self, area: Rect, bounds: Rect) -> Change {
        let scale = f64::from(self.scroller.scale());
        let offset = self.scroller.pixel_offset() as f64;
        let start = bounds.y + self.top;
        let top = (f64::from(area.y - start) + offset) / scale;
        let bottom = (f64::from(area.bottom() - start) + offset) / scale;
        self.scroller.reveal(top, bottom);
        Change::ANIMATE
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.scroller.animate(seconds)
    }
}

crate::into_element!(generic Scroll);
