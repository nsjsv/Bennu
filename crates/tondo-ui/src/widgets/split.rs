//! 分成两块、中间一条能拖的缝（侧栏和内容、内容和信息面板、上面和下面的终端）。前一块多大由应用
//! 管：拖的时候每动一下报一次，应用存下来、下次描述带回来；两边各有最小的大小，前一块还能有最大的。

use std::rc::Rc;

use tondo::{Painter, PointerButton, PointerShape, Rect, Spring, SpringParams};

use crate::element::Element;
use crate::units::{fill, Axis, Constraints, Extent, Frame};
use crate::widget::{
    newer, Animation, Change, Children, Event, EventCx, LayoutCx, PaintCx, Status, Widget,
};

/// 缝窄于这么多（逻辑像素）时，能拖的那条照这么宽，两边各压一点在两块上：一两像素宽的线拖不着。
const GRIP: f32 = 8.0;
/// 指针在缝上时画出来的那条线占缝长的几成。
const GRIP_LINE: f32 = 0.08;

type ResizeAction<S> = Rc<dyn Fn(&mut S, f32)>;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Limits {
    /// 前一块多大（逻辑像素，沿着分的方向）。
    at: f32,
    gap: f32,
    /// 前一块最小、最大，后一块最小。
    start_min: f32,
    start_max: f32,
    end_min: f32,
}

impl Limits {
    /// 总共 `total` 那么长（逻辑像素）时，前一块能有多大：放不下两边的最小时先保前一块。
    fn clamp(&self, wanted: f32, total: f32) -> f32 {
        let most = (total - self.gap - self.end_min).min(self.start_max);
        wanted.min(most).max(self.start_min)
    }
}

pub struct Split<S: 'static> {
    axis: Axis,
    limits: Limits,
    on_resize: Option<ResizeAction<S>>,
    on_resized: Option<ResizeAction<S>>,
    /// 新描述带来的两块，交给树以后就空了。
    panes: Option<(Element<S>, Element<S>)>,
    /// 上次排版前一块排出来多大、总共多长（逻辑像素）：给缝，拖的时候从这里加减。重新描述时没变
    /// 就不重排，得留着。
    placed: (f32, f32),
}

/// 沿着 `axis` 分成两块（`Horizontal` 是左右，`Vertical` 是上下），中间隔一条缝。默认占满给它的地方，
/// 前一块 200 宽、两边最小 0，用 `.at(…)`、`.min(…)` 改。
pub fn split<S: 'static>(
    axis: Axis,
    start: impl Into<Element<S>>,
    end: impl Into<Element<S>>,
) -> Split<S> {
    Split {
        axis,
        limits: Limits {
            at: 200.0,
            gap: 0.0,
            start_min: 0.0,
            start_max: f32::INFINITY,
            end_min: 0.0,
        },
        on_resize: None,
        on_resized: None,
        panes: Some((start.into(), end.into())),
        placed: (0.0, 0.0),
    }
}

impl<S: 'static> Split<S> {
    /// 前一块多大（逻辑像素）。
    pub fn at(mut self, logical: f32) -> Self {
        self.limits.at = logical;
        self
    }

    /// 两块中间隔多远（逻辑像素），缝就在这里面。
    pub fn gap(mut self, logical: f32) -> Self {
        self.limits.gap = logical;
        self
    }

    /// 前一块、后一块最小多大（逻辑像素）。
    pub fn min(mut self, start: f32, end: f32) -> Self {
        self.limits.start_min = start;
        self.limits.end_min = end;
        self
    }

    /// 前一块最大多大（逻辑像素）：侧栏拉得再宽也没用。
    pub fn max(mut self, start: f32) -> Self {
        self.limits.start_max = start;
        self
    }

    /// 拖缝时做什么：前一块要多大（逻辑像素，已经夹在最小、最大里），拖着每动一下报一次。
    pub fn on_resize(mut self, action: impl Fn(&mut S, f32) + 'static) -> Self {
        self.on_resize = Some(Rc::new(action));
        self
    }

    /// 拖完松开时做什么：前一块最后多大。要存下来的（写设置）在这里存，拖的半路不存。
    pub fn on_resized(mut self, action: impl Fn(&mut S, f32) + 'static) -> Self {
        self.on_resized = Some(Rc::new(action));
        self
    }

    fn grip(&self) -> Element<S> {
        Element::new(Grip {
            axis: self.axis,
            limits: self.limits,
            on_resize: self.on_resize.clone(),
            on_resized: self.on_resized.clone(),
            placed: self.placed,
            grab: None,
            hover: Spring::new(0.0, SpringParams::FADE),
            painted: 0,
        })
    }

    /// 沿着分的方向、横过来的方向：`(主, 交叉)` 换成 `(横, 竖)`。
    fn oriented<T>(&self, main: T, cross: T) -> (T, T) {
        match self.axis {
            Axis::Horizontal => (main, cross),
            Axis::Vertical => (cross, main),
        }
    }
}

impl<S: 'static> Widget<S> for Split<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Split<S> = newer(newer_widget);
        let change =
            Change::layout_if(&(self.axis, self.limits), &(incoming.axis, incoming.limits));
        self.axis = incoming.axis;
        self.limits = incoming.limits;
        self.on_resize = incoming.on_resize;
        self.on_resized = incoming.on_resized;
        self.panes = incoming.panes;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let (start, end) = self.panes.take().expect("每份新描述都带着两块");
        Children::New(vec![start, end, self.grip()])
    }

    fn frame(&self) -> Frame {
        Frame {
            width: fill(),
            height: fill(),
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let scale = cx.scale();
        let own = constraints.inside(self.frame(), scale).max;
        let (total, cross) = self.oriented(own.width, own.height);
        let at = (self.limits.clamp(self.limits.at, total / scale) * scale).round();
        let gap = (self.limits.gap * scale).round();
        let rest = (total - at - gap).max(0.0);
        let children = cx.children();
        let (start_size, end_size) = (self.oriented(at, cross), self.oriented(rest, cross));
        cx.measure(children[0], Constraints::tight(start_size.0, start_size.1));
        cx.place(children[0], 0.0, 0.0);
        cx.measure(children[1], Constraints::tight(end_size.0, end_size.1));
        let end_at = self.oriented(at + gap, 0.0);
        cx.place(children[1], end_at.0, end_at.1);
        // 缝至少 GRIP 宽，居中跨在两块中间。
        let grip = gap.max((GRIP * scale).round());
        let grip_at = (at + gap / 2.0 - grip / 2.0).round();
        let grip_size = self.oriented(grip, cross);
        self.placed = (at / scale, total / scale);
        let node = cx.update_child(children[2], self.grip());
        cx.measure(node, Constraints::tight(grip_size.0, grip_size.1));
        let grip_at = self.oriented(grip_at, 0.0);
        cx.place(node, grip_at.0, grip_at.1);
        own
    }
}

crate::into_element!(generic Split);

/// 两块中间能拖的那条：指针在上面时换成拖的光标、中间显一条细线，拖着报前一块要多大。
struct Grip<S: 'static> {
    axis: Axis,
    limits: Limits,
    on_resize: Option<ResizeAction<S>>,
    on_resized: Option<ResizeAction<S>>,
    /// 前一块现在排出来多大、两块加缝总共多长（逻辑像素）。
    placed: (f32, f32),
    /// 按下时指针沿着分的方向的位置、前一块多大，最后报的多大。
    grab: Option<(f64, f32, f32)>,
    hover: Spring,
    painted: u8,
}

impl<S: 'static> Grip<S> {
    fn along(&self, x: f64, y: f64) -> f64 {
        match self.axis {
            Axis::Horizontal => x,
            Axis::Vertical => y,
        }
    }
}

impl<S: 'static> Widget<S> for Grip<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Grip<S> = newer(newer_widget);
        self.axis = incoming.axis;
        self.limits = incoming.limits;
        self.on_resize = incoming.on_resize;
        self.on_resized = incoming.on_resized;
        self.placed = incoming.placed;
        Change::NONE
    }

    fn layout(&mut self, _cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        constraints.max
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        if self.painted == 0 {
            return;
        }
        let bounds = cx.bounds;
        let thickness = cx.px(1.0).round().max(1.0) as i32;
        let line = match self.axis {
            Axis::Horizontal => {
                let length = (bounds.height as f32 * GRIP_LINE).max(cx.px(24.0)) as i32;
                Rect::new(
                    bounds.x + (bounds.width - thickness) / 2,
                    bounds.y + (bounds.height - length) / 2,
                    thickness,
                    length,
                )
            }
            Axis::Vertical => {
                let length = (bounds.width as f32 * GRIP_LINE).max(cx.px(24.0)) as i32;
                Rect::new(
                    bounds.x + (bounds.width - length) / 2,
                    bounds.y + (bounds.height - thickness) / 2,
                    length,
                    thickness,
                )
            }
        };
        let muted = cx.theme.palette.muted;
        let alpha = f32::from(self.painted) / 255.0;
        painter.fill_rounded_rect(
            line,
            thickness as f32 / 2.0,
            muted.with_alpha(muted.a * alpha),
        );
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        let Some(action) = self.on_resize.clone() else {
            return Status::Ignored;
        };
        match *event {
            Event::Hovered(inside) => {
                if self.grab.is_none() {
                    self.hover.set_target(f64::from(u8::from(inside)));
                }
                Status::Ignored
            }
            Event::PointerPressed {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                self.grab = Some((self.along(x, y), self.placed.0, self.placed.0));
                self.hover.set_target(1.0);
                cx.capture_pointer();
                Status::Handled
            }
            Event::PointerMoved { x, y } => {
                let along = self.along(x, y);
                match &mut self.grab {
                    Some((from, at, reported)) => {
                        let moved = ((along - *from) / f64::from(cx.scale())) as f32;
                        let wanted = self.limits.clamp(*at + moved, self.placed.1);
                        if wanted != *reported {
                            *reported = wanted;
                            cx.update(|app| action(app, wanted));
                        }
                        Status::Handled
                    }
                    None => Status::Ignored,
                }
            }
            Event::PointerReleased { x, y, .. } => match self.grab.take() {
                Some((_, _, reported)) => {
                    let inside = cx.bounds().contains(x, y);
                    self.hover.set_target(f64::from(u8::from(inside)));
                    // 最后报的那次（排版可能还没跟上）。
                    if let Some(resized) = self.on_resized.clone() {
                        cx.update(|app| resized(app, reported));
                    }
                    Status::Handled
                }
                None => Status::Ignored,
            },
            _ => Status::Ignored,
        }
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.hover.step(seconds);
        let painted = (self.hover.value().clamp(0.0, 1.0) * 255.0).round() as u8;
        let change = Change::paint_if(&self.painted, &painted);
        self.painted = painted;
        Animation {
            change,
            running: !self.hover.is_settled(),
            ..Animation::IDLE
        }
    }

    fn pointer_shape(&self) -> PointerShape {
        match (self.on_resize.is_some(), self.axis) {
            (false, _) => PointerShape::Default,
            (true, Axis::Horizontal) => PointerShape::ColumnResize,
            (true, Axis::Vertical) => PointerShape::RowResize,
        }
    }
}

crate::into_element!(generic Grip);
