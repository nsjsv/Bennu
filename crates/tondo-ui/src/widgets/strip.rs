//! 一排横着放的栏（分栏视图）：没拖过宽的栏把看得见的宽均分成一页几栏，拖过的按占一页的几成；放满一页就能
//! 横着滚（触控板横着滑、按着 Shift 转滚轮、拖下面的滚动条），最多滚到最后一栏贴着左边，右边空出来的给下一栏留着。
//! 应用说要看得见哪几栏，换了就滑过去，滚得最少。
//! 多了少了一栏时像抽屉一样拉出来、推回去（[`drawer`]）；开在外面的，滚过去就是滑进来，不再拉。
//! 栏中间一道细线，拖它改左边那一栏的宽。横着滚时各栏整块重画：框架只会上下挪像素，横着滚又不常有。

use std::ops::Range;
use std::rc::Rc;

use tondo::{Painter, PointerButton, PointerShape, Rect, Spring, SpringParams};

use super::layout::RULE_ALPHA;
use super::scroll::WHEEL_STEP;
use super::scroller::{slid_out, Scroller, GUTTER};
use super::sliding::{sliding, Shows};
use drawer::Drawer;

use crate::element::Element;
use crate::tree::NodeId;
use crate::units::{fill, Axis, Constraints, Extent, Frame};
use crate::widget::{
    newer, Animation, Change, Children, Event, EventCx, LayoutCx, Overflow, PaintCx, Slot, Status,
    Widget,
};

#[path = "strip_slot.rs"]
mod drawer;

/// 栏中间那道线多宽、能拖着的那一条多宽（逻辑像素，跨在线上）。
const LINE: f32 = 1.0;
const GRIP: f32 = 8.0;

type ResizeAction<S> = Rc<dyn Fn(&mut S, usize, f32)>;

#[derive(Clone, Debug, PartialEq)]
struct StripProps {
    /// 各栏占一页的几成。一页是看得见的宽减去一页里那几道线。
    shares: Vec<f32>,
    /// 一页几栏（至少一栏）：一页里有几道线。
    page: usize,
    /// 要看得见的那几栏。
    reveal: Range<usize>,
    /// 滚过去的栏能滑到左边多远（逻辑像素，[`Strip::slides_under`]）。
    under: f32,
}

pub struct Strip<S: 'static> {
    props: StripProps,
    /// 新描述带来的各栏，交给树以后就空了。
    columns: Option<Vec<Element<S>>>,
    /// 栏右边空出来的那块放什么（[`Strip::rest`]）；同上，交给树以后就空了。
    rest: Option<Element<S>>,
    has_rest: bool,
    on_resize: Option<ResizeAction<S>>,
    on_resized: Option<ResizeAction<S>>,
    across: Scroller,
    /// 画着的各栏，后面是正推回去的。
    drawers: Vec<Drawer>,
    /// 栏中间的线显出来几成：整块换过来的（从列表换成分栏）淡入。
    lines_shown: Spring,
    /// 上次排版各栏在内容里从哪儿起、多宽，一页多宽（物理像素）。
    spans: Vec<(f32, f32)>,
    page_px: f32,
    /// 已经滚过去看的那几栏；还没排过版是 `None`（第一次直接跳过去，不滑）。
    revealed: Option<Range<usize>>,
    /// 上次排版横着滚了多少、各栏多高（物理像素）：线是自己画的，跟着挪，和栏一样高（不伸进滚动条那一条）。
    offset: f32,
    height: f32,
    /// 上次排版有多宽的栏滑到了左边外面、还画着（物理像素）。
    slid: i32,
}

/// `columns` 排成一排，一页 `page` 栏、各栏占一页的几成是 `shares`（和栏一样多）。默认占满给它的地方，
/// 看得见第一栏；`.reveal(…)` 换要看得见的。
pub fn strip<S: 'static>(columns: Vec<Element<S>>, page: usize, shares: Vec<f32>) -> Strip<S> {
    let drawers = shares.iter().copied().map(Drawer::open).collect();
    Strip {
        drawers,
        lines_shown: Spring::new(1.0, SpringParams::FADE),
        props: StripProps {
            shares,
            page,
            reveal: 0..1,
            under: 0.0,
        },
        columns: Some(columns),
        rest: None,
        has_rest: false,
        on_resize: None,
        on_resized: None,
        across: Scroller::new(Axis::Horizontal),
        spans: Vec::new(),
        page_px: 0.0,
        revealed: None,
        offset: 0.0,
        height: 0.0,
        slid: 0,
    }
}

impl<S: 'static> Strip<S> {
    /// 要整个看得见的那几栏：换了就滑到它们露出来，滚得最少；一页放不下时先顾前面那栏。
    pub fn reveal(mut self, columns: Range<usize>) -> Self {
        self.props.reveal = columns;
        self
    }

    /// 左边 `width` 宽（逻辑像素）的地方浮着一块面板（[`crate::Split::floating`]）：滚过去的栏从它底下滑过去，不在这里
    /// 切断。一页多宽、滚到哪算看得见，都还按自己的范围。
    pub fn slides_under(mut self, width: f32) -> Self {
        self.props.under = width;
        self
    }

    /// 栏没放满一页、滚过了最后一栏时，右边空出来的那块放 `content`：点它、在上面按右键也要有反应。
    pub fn rest(mut self, content: impl Into<Element<S>>) -> Self {
        self.rest = Some(content.into());
        self.has_rest = true;
        self
    }

    /// 拖线时做什么：第几栏要占一页的几成，拖着每动一下报一次。
    pub fn on_resize(mut self, action: impl Fn(&mut S, usize, f32) + 'static) -> Self {
        self.on_resize = Some(Rc::new(action));
        self
    }

    /// 拖完松开时做什么：那一栏最后占一页的几成。要存下来的在这里存，拖的半路不存。
    pub fn on_resized(mut self, action: impl Fn(&mut S, usize, f32) + 'static) -> Self {
        self.on_resized = Some(Rc::new(action));
        self
    }

    /// 第 `column` 栏右边那道线上能拖的那一条。
    fn grip(&self, column: usize, scale: f32) -> Element<S> {
        Element::new(Grip {
            column,
            width: self.spans.get(column).map_or(0.0, |span| span.1 / scale),
            page: self.page_px / scale,
            on_resize: self.on_resize.clone(),
            on_resized: self.on_resized.clone(),
            grab: None,
        })
    }

    /// 没有拉着、推着的栏，线也不在淡入。
    fn is_settled(&self) -> bool {
        self.lines_shown.is_settled() && self.drawers.iter().all(Drawer::is_settled)
    }

    /// 推回去了的栏从子控件里拿掉。
    fn drop_shut_drawers(&mut self, cx: &mut LayoutCx<'_, S>) {
        let shut = |drawer: &Drawer| drawer.is_shut();
        if !self.drawers.iter().any(shut) {
            return;
        }
        let nodes = cx.children();
        let kept = |(index, node): (usize, NodeId)| {
            let gone = self.drawers.get(index).is_some_and(shut);
            (!gone).then_some(Slot::Keep(node))
        };
        cx.set_children(nodes.into_iter().enumerate().filter_map(kept).collect());
        self.drawers.retain(|drawer| !drawer.is_shut());
    }

    /// 横着滚动了：线是自己画的，要重画。
    fn scrolled(&self, before: i64) -> Change {
        match self.across.pixel_offset() == before {
            true => Change::NONE,
            false => Change::PAINT,
        }
    }
}

impl<S: 'static> Widget<S> for Strip<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Strip<S> = newer(newer_widget);
        // 栏宽、栏数变了，线也换了地方：自己重画。
        let change = match self.props == incoming.props {
            true => Change::NONE,
            false => Change::LAYOUT | Change::PAINT,
        };
        self.props = incoming.props;
        let shares = &self.props.shares;
        for (drawer, share) in self.drawers.iter_mut().zip(shares) {
            drawer.wanted(*share);
        }
        for drawer in self.drawers.iter_mut().skip(shares.len()) {
            drawer.shut();
        }
        let opening = shares.iter().skip(self.drawers.len()).copied();
        self.drawers.extend(opening.map(Drawer::opening));
        self.columns = incoming.columns;
        self.rest = incoming.rest;
        self.has_rest = incoming.has_rest;
        self.on_resize = incoming.on_resize;
        self.on_resized = incoming.on_resized;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let columns = self.columns.take().expect("每份新描述都带着各栏");
        let count = columns.len();
        let columns = columns.into_iter().map(Some);
        let shut = (count..self.drawers.len()).map(|_| None);
        let slots = columns.chain(shut);
        let mut children: Vec<Element<S>> = slots
            .map(|column| sliding(Axis::Horizontal, Shows::Tail, column))
            .collect();
        children.extend(self.rest.take());
        let scale = self.across.scale();
        children.extend((0..count).map(|column| self.grip(column, scale)));
        children.push(self.across.thumb_element());
        Children::New(children)
    }

    fn frame(&self) -> Frame {
        Frame {
            width: fill(),
            height: fill(),
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let scale = cx.scale();
        let own = constraints.max;
        let line = (LINE * scale).round();
        let count = self.props.shares.len();
        // 窄到连分隔线都放不下时，各栏没有地方。
        self.page_px = (own.width - (self.props.page - 1) as f32 * line).max(0.0);
        self.drop_shut_drawers(cx);
        if cx.is_restyling() {
            self.lines_shown = Spring::new(0.0, SpringParams::FADE);
            self.lines_shown.set_target(1.0);
        }
        // 各栏的左右边按累计的几成取整：均分的一页加起来正好一页，不会多出一个像素来滚。
        let mut share = 0.0;
        let widths: Vec<f32> = self
            .drawers
            .iter()
            .map(|drawer| {
                let left = (share * self.page_px).round();
                share += drawer.share;
                (share * self.page_px).round() - left
            })
            .collect();
        // 各栏都拉到头时从哪儿起：滚到哪按这个算，拉着、推着的半路不变。
        let settled_left =
            |column: usize| widths[..column].iter().sum::<f32>() + column as f32 * line;
        let scrolled = self.across.pixel_offset() as f32;
        for (column, drawer) in self.drawers[..count].iter_mut().enumerate() {
            if settled_left(column) - scrolled >= own.width {
                drawer.open_at_once();
            }
        }
        self.spans.clear();
        let mut left = 0.0;
        for (drawer, width) in self.drawers.iter().zip(&widths) {
            let drawn = drawer.drawn(*width);
            self.spans.push((left, drawn));
            left += drawn + line;
        }
        let viewport = f64::from(own.width / scale);
        let last = widths.len() - 1;
        let (last_left, last_width) = (settled_left(last), widths[last]);
        // 最多滚到最后一栏贴着左边；它比一页还宽时滚到它的右边。
        let end = f64::from((last_left + (last_width - own.width).max(0.0)) / scale);
        // 没放满一页不用滚。收了几栏才放不满的，滚过来的先留在原处，往回滚多少收回多少：一下跳回去，指针底下就换了一栏。
        let farthest = match last_left + last_width >= own.width {
            true => end,
            false => end.min(self.across.offset().max(0.0)),
        };
        self.across.arrange_until(farthest, viewport, scale);
        if self.revealed.as_ref() != Some(&self.props.reveal) {
            let reveal = &self.props.reveal;
            let left = settled_left(reveal.start);
            let right = (settled_left(reveal.end) - line).min(left + own.width);
            match self.revealed {
                Some(_) => {
                    self.across
                        .reveal(f64::from(left / scale), f64::from(right / scale));
                    cx.animate();
                }
                None => self
                    .across
                    .hold(f64::from(((right - own.width).max(0.0)) / scale)),
            }
            self.revealed = Some(reveal.clone());
        }
        if !self.is_settled() {
            cx.animate();
        }
        let offset = self.across.arrange_until(farthest, viewport, scale) as f32;
        self.offset = offset;
        self.slid = offset.min((self.props.under * scale).round()) as i32;
        let gutter = match (farthest * f64::from(scale)).round() > 0.0 {
            true => (GUTTER * scale).round(),
            false => 0.0,
        };
        let height = own.height - gutter;
        self.height = height;
        let children = cx.children();
        for ((child, (left, drawn)), whole) in children.iter().zip(&self.spans).zip(&widths) {
            let room = Constraints {
                min: Extent::new(*drawn, height),
                max: Extent::new(*whole, height),
            };
            cx.measure(*child, room);
            cx.place(*child, left - offset, 0.0);
        }
        // 空出来的那块在栏后面、线能拖的那一条前面：线照样拖得着。
        let slots = self.drawers.len();
        let grips = slots + usize::from(self.has_rest);
        if self.has_rest {
            let left = (left - offset).min(own.width);
            cx.measure(
                children[slots],
                Constraints::tight(own.width - left, height),
            );
            cx.place(children[slots], left, 0.0);
        }
        let grip = (GRIP * scale).round();
        for column in 0..count {
            let (left, width) = self.spans[column];
            let node = cx.update_child(children[grips + column], self.grip(column, scale));
            cx.measure(node, Constraints::tight(grip, height));
            cx.place(
                node,
                (left + width + line / 2.0 - grip / 2.0 - offset).round(),
                0.0,
            );
        }
        let rail = Rect::from_edges(
            0,
            height as i32,
            own.width.round() as i32,
            own.height.round() as i32,
        );
        self.across.place_thumb(cx, children[grips + count], rail);
        own
    }

    /// 栏中间的线（和 [`crate::rule`] 一样淡）。
    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let bounds = cx.bounds;
        let thickness = cx.px(LINE).round() as i32;
        let shown = self.lines_shown.value() as f32;
        let color = cx.theme.palette.outline.faded(RULE_ALPHA * shown);
        for (left, width) in &self.spans {
            let x = bounds.x + (left + width - self.offset).round() as i32;
            painter.fill_rect(Rect::new(x, bounds.y, thickness, self.height as i32), color);
        }
    }

    fn overflow(&self) -> Overflow {
        Overflow::Clip
    }

    fn clip_area(&self, bounds: Rect) -> Rect {
        slid_out(bounds, self.slid)
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        let before = self.across.pixel_offset();
        let status = self.across.event(event, cx, WHEEL_STEP);
        cx.invalidate(self.scrolled(before));
        status
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let before = self.across.pixel_offset();
        let mut animation = self.across.animate(seconds);
        animation.change |= self.scrolled(before);
        if !self.is_settled() {
            self.lines_shown.step(seconds);
            for drawer in &mut self.drawers {
                drawer.step(seconds);
            }
            animation.change |= Change::LAYOUT | Change::PAINT;
            animation.running |= !self.is_settled();
        }
        animation
    }
}

crate::into_element!(generic Strip);

/// 线上能拖的那一条：指针换成拖的样子，拖着报这一栏要占一页的几成。
struct Grip<S: 'static> {
    column: usize,
    /// 这一栏现在多宽、一页多宽（逻辑像素）。
    width: f32,
    page: f32,
    on_resize: Option<ResizeAction<S>>,
    on_resized: Option<ResizeAction<S>>,
    /// 按下时指针的横坐标、这一栏多宽，最后报的几成。
    grab: Option<(f64, f32, f32)>,
}

impl<S: 'static> Widget<S> for Grip<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Grip<S> = newer(newer_widget);
        self.column = incoming.column;
        self.width = incoming.width;
        self.page = incoming.page;
        self.on_resize = incoming.on_resize;
        self.on_resized = incoming.on_resized;
        Change::NONE
    }

    fn paints(&self) -> bool {
        false
    }

    fn layout(&mut self, _cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        constraints.max
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        let Some(action) = self.on_resize.clone() else {
            return Status::Ignored;
        };
        match (event, &mut self.grab) {
            (
                &Event::PointerPressed {
                    x,
                    button: PointerButton::Primary,
                    ..
                },
                _,
            ) => {
                self.grab = Some((x, self.width, self.width / self.page));
                cx.capture_pointer();
                Status::Handled
            }
            (&Event::PointerMoved { x, .. }, Some((from, width, reported))) => {
                let moved = ((x - *from) / f64::from(cx.scale())) as f32;
                let share = (*width + moved) / self.page;
                if share != *reported {
                    *reported = share;
                    let column = self.column;
                    cx.update(|app| action(app, column, share));
                }
                Status::Handled
            }
            (Event::PointerReleased { .. }, Some((_, _, reported))) => {
                let (column, share) = (self.column, *reported);
                self.grab = None;
                if let Some(resized) = self.on_resized.clone() {
                    cx.update(|app| resized(app, column, share));
                }
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }

    fn pointer_shape(&self) -> PointerShape {
        match self.on_resize {
            Some(_) => PointerShape::ColumnResize,
            None => PointerShape::Default,
        }
    }
}

crate::into_element!(generic Grip);
