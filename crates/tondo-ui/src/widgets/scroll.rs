//! 滚动区：内容比看得见的地方长时上下滚。

use tondo::{Axis, Painter, Rect};

use super::glass::glass;
use super::layout::container;
use super::scroller::Scroller;
use crate::element::Element;
use crate::units::{fill, Constraints, Extent, Frame, Length};
use crate::widget::{
    newer, Animation, Change, Children, Event, EventCx, LayoutCx, Overflow, PaintCx, Status, Widget,
};

/// 控件画到自己外面的那一圈最远到哪，再宽一个像素（取整）。
const OUTLINE_ROOM: f32 = crate::glow::WRAP + 1.0;

/// 滚轮一格滚多远（逻辑像素）。
pub(super) const WHEEL_STEP: f64 = 60.0;

pub struct Scroll<S: 'static> {
    /// 新描述带来的内容、顶栏，交给树以后就空了。
    content: Option<Element<S>>,
    header: Option<Element<S>>,
    frame: Frame,
    scroller: Scroller,
    keeps_end: bool,
    /// 顶栏多高（物理像素，上次排版量的；没有顶栏是 0）：看得清的、滚动条、翻页都从它下面算起。
    top: i32,
}

/// 内容比看得见的地方长时上下滚。默认占满给它的地方；内容写了竖着占满的，短的时候撑到和看得见的一样高。
pub fn scroll<S: 'static>(content: impl Into<Element<S>>) -> Scroll<S> {
    Scroll {
        content: Some(content.into()),
        header: None,
        frame: Frame {
            width: fill(),
            height: fill(),
        },
        scroller: Scroller::new(Axis::Vertical),
        keeps_end: false,
        top: 0,
    }
}

impl<S: 'static> Scroll<S> {
    /// 钉在顶上的一条（标题、返回、关闭）：内容一开始排在它下面，往下滚时从它底下滚过去，隔着它看得见糊开的
    /// 内容（毛玻璃，盖的是滚动区的底色）。滚动条、翻页、把控件滚出来都只算它下面那段。
    pub fn header(mut self, header: impl Into<Element<S>>) -> Self {
        self.header = Some(header.into());
        self
    }

    /// 内容要和外面的左右、上下对齐、自己又没留边的（对话框里的）：滚动区四边往外多占一圈，内容还排在原来的
    /// 地方。滚动区里的东西画不到它外面，控件贴着边时焦点圈、悬停圈、按下时冒出去的边会被裁掉一截；多占的
    /// 这一圈就是给它们画的。外面要留得出八个像素的空。
    pub fn flush(mut self) -> Element<S> {
        let frame = self.frame;
        let content = self.content.take().expect("还没交给树，内容还在");
        self.content = Some(
            container(content)
                .padding(OUTLINE_ROOM)
                .width(fill())
                .into(),
        );
        if let Length::Fixed(_) = frame.height {
            self.frame.height = fill();
        }
        if let Length::Fixed(_) = frame.width {
            self.frame.width = fill();
        }
        container(self)
            .padding(-OUTLINE_ROOM)
            .width(frame.width)
            .height(frame.height)
            .into()
    }

    /// 滚动条平时不显示：滚起来、指针移到右边那一条上才淡入，停下一会儿淡出（侧栏）。它就画在内容右边本来要留的
    /// 空白里，`room` 是这块空白多宽：外面右边不再留，不显示时左右一样宽。
    pub fn hiding_bar(mut self, room: f32) -> Self {
        self.scroller.hide_at_rest(room);
        self
    }

    /// 滚到底以后内容又长了、短了，能看的地方变高变矮了，还停在底（侧栏底下多出任务那一条）。还没滚过的不动：不然开头的反而被推出去。
    pub fn keeping_end(mut self) -> Self {
        self.keeps_end = true;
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
        let change = Change::layout_if(&self.frame, &incoming.frame);
        self.content = incoming.content;
        self.header = incoming.header;
        self.frame = incoming.frame;
        self.keeps_end = incoming.keeps_end;
        self.scroller.follow_bar(incoming.scroller);
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let content = self.content.take().expect("每份新描述都带着内容");
        // 顶栏放最前（Tab、读屏先到它），排版时抬起来画在内容上面。
        let mut children: Vec<Element<S>> = self.header.take().map(glass).into_iter().collect();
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
        // 横向和看得见的一样宽，竖向多长都行。
        let measure = |cx: &mut LayoutCx<'_, S>, gutter: f32| {
            let room = (constraints.max.width - gutter).max(0.0);
            let measured = cx.measure(
                content,
                Constraints {
                    min: Extent::new(room, 0.0),
                    max: Extent::new(room, f32::INFINITY),
                },
            );
            (measured, gutter)
        };
        // 跟着内容高矮的，放得下就没有滚动条：不给它留那一条，里面的右边和外面的对齐。
        let hugging = matches!(self.frame.height, Length::Hug | Length::Shrink) && header.is_none();
        let (measured, gutter) = hugging
            .then(|| measure(cx, 0.0))
            .filter(|(whole, _)| whole.height <= constraints.max.height)
            .unwrap_or_else(|| measure(cx, self.scroller.room() * scale));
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
        let shown = (own.height - top).max(0.0);
        // 要占满的内容至少和露着的一样高（编辑器下面的空白也归它）。
        let height = match cx.frame_of(content).height {
            Length::Fill(_) if measured.height < shown => {
                let filled = Constraints::tight(measured.width, shown);
                cx.measure(content, filled).height
            }
            Length::Fill(_) | Length::Hug | Length::Shrink | Length::Fixed(_) => measured.height,
        };
        let (whole, viewport) = (f64::from(height / scale), f64::from(shown / scale));
        // 按上次排的高看：停在最后没有。
        let at_end = self.scroller.has_room(-1.0) && self.scroller.resting_at_end();
        let mut offset = self.scroller.arrange(whole, viewport, scale);
        if self.keeps_end && at_end {
            self.scroller.hold(whole);
            offset = self.scroller.arrange(whole, viewport, scale);
        }
        cx.place(content, 0.0, top - offset as f32);
        let (width, height) = (own.width.round() as i32, own.height.round() as i32);
        self.top = top as i32;
        let gutter = Rect::from_edges(width - gutter.round() as i32, self.top, width, height);
        self.scroller.place_thumb(cx, thumb, gutter);
        own
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        cx.lay_ground(painter);
        // 顶栏那几行的悬停底由顶栏的玻璃画在玻璃上面，画在这里会被糊开、盖住。
        let bounds = cx.bounds;
        let below = Rect::from_edges(
            bounds.x,
            bounds.y + self.top,
            bounds.right(),
            bounds.bottom(),
        );
        cx.restore_glow(painter, below);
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

    fn turns_pages(&self) -> bool {
        self.scroller.overflows()
    }

    fn scroll_by(&mut self, distance: f64) -> Option<Change> {
        self.scroller.shift(distance);
        Some(Change::ANIMATE)
    }

    fn follow(&mut self, distance: f64) -> Option<Change> {
        self.scroller.follow(distance);
        Some(Change::LAYOUT)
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
