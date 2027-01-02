//! 拖着的东西松手会落在哪亮起来的那一块（标签分到窗格的哪一边、停靠栏的面板放进哪一格）：来的时候从里面一点撑开、
//! 淡进来，换了地方四条边滑过去，没地方落了就地淡掉。

use tondo::{Painter, Rect, Spring, SpringParams};

use super::list::glow::paint_drop_target;
use super::press::quantize;
use crate::element::Element;
use crate::units::{fill, Constraints, Extent, Frame};
use crate::widget::{newer, Animation, Change, LayoutCx, PaintCx, PointerReach, Widget};

/// 来的时候从里面多远撑开（逻辑像素）。
const GROW: f32 = 18.0;

/// 那一块滑到哪了、露着几成。都是物理像素，从装着它的控件的左上角算。
pub(super) struct LandingGlide {
    /// 左、上、右、下；头一次亮起来之前没有。
    edges: Option<[Spring; 4]>,
    shown: Spring,
}

impl LandingGlide {
    pub(super) fn new() -> Self {
        Self {
            edges: None,
            shown: Spring::new(0.0, SpringParams::FADE),
        }
    }

    /// 现在落在 `at`；没地方落是 `None`。
    pub(super) fn aim(&mut self, at: Option<Rect>, scale: f32) {
        self.shown.set_target(f64::from(u8::from(at.is_some())));
        let Some(at) = at else {
            return;
        };
        let sides = |rect: Rect| [rect.x, rect.y, rect.right(), rect.bottom()].map(f64::from);
        let gone = self.shown.value() <= 0.0;
        let mut edges = self.edges.take().filter(|_| !gone).unwrap_or_else(|| {
            let room = at.width.min(at.height) / 4;
            let start = at.inset(((GROW * scale).round() as i32).min(room));
            sides(start).map(|side| Spring::new(side, SpringParams::MOTION))
        });
        for (edge, side) in edges.iter_mut().zip(sides(at)) {
            edge.set_target(side);
        }
        self.edges = Some(edges);
    }

    /// 推一帧。返回这之前在不在动。
    pub(super) fn step(&mut self, seconds: f64) -> bool {
        let moving = !self.is_settled();
        for edge in self.edges.iter_mut().flatten() {
            edge.step(seconds);
        }
        self.shown.step(seconds);
        moving
    }

    pub(super) fn is_settled(&self) -> bool {
        let mut edges = self.edges.iter().flatten();
        self.shown.is_settled() && edges.all(Spring::is_settled)
    }

    /// 在 `child`（[`landing_mark`]）那里画现在的样子。
    pub(super) fn show<S: 'static>(&self, cx: &mut LayoutCx<'_, S>, child: crate::tree::NodeId) {
        let place = match &self.edges {
            Some(edges) => {
                let [left, top, right, bottom] =
                    edges.each_ref().map(|edge| edge.value().round() as i32);
                Rect::from_edges(left, top, right, bottom)
            }
            None => Rect::new(0, 0, 0, 0),
        };
        let size = Constraints::tight(place.width as f32, place.height as f32);
        cx.measure(child, size);
        cx.place(child, place.x as f32, place.y as f32);
        let shown = quantize(self.shown.value().clamp(0.0, 1.0));
        cx.fade(child, shown as f32 / 4096.0);
    }
}

/// 亮着的那一块的样子：和拖着文件停在能放的地方一样，占满给它的地方。指针穿过它。
pub(super) fn landing_mark<S: 'static>() -> Element<S> {
    Element::new(LandingMark)
}

pub(crate) struct LandingMark;

impl<S: 'static> Widget<S> for LandingMark {
    fn merge(&mut self, _newer_widget: Box<dyn Widget<S>>) -> Change {
        Change::NONE
    }

    fn pointer_reach(&self) -> PointerReach {
        PointerReach::Nothing
    }

    fn layout(&mut self, _cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        constraints.min
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let bounds = cx.bounds;
        // 停靠栏的缝上是一道细线，两头照样是圆的。
        let round = bounds.width.min(bounds.height) as f32 / 2.0;
        let radius = cx.px(cx.theme.radius.panel).min(round);
        paint_drop_target(painter, cx, bounds, radius, 1.0);
    }
}

pub struct LandingArea {
    at: Option<(f32, f32, f32, f32)>,
    glide: LandingGlide,
}

/// 盖在窗口上、指针穿过去的一层：`at`（逻辑像素，从它的左上角算的 x、y、宽、高）是拖着的东西松手会占的那一块，
/// 没有落点时是 `None`。描述里要一直有它，没有落点时才淡得掉。
pub fn landing_area(at: Option<(f32, f32, f32, f32)>) -> LandingArea {
    LandingArea {
        at,
        glide: LandingGlide::new(),
    }
}

impl<S: 'static> Widget<S> for LandingArea {
    fn paints(&self) -> bool {
        false
    }

    fn pointer_reach(&self) -> PointerReach {
        PointerReach::Nothing
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: LandingArea = newer(newer_widget);
        let change = Change::layout_if(&self.at, &incoming.at);
        self.at = incoming.at;
        change
    }

    fn frame(&self) -> Frame {
        Frame {
            width: fill(),
            height: fill(),
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let scale = cx.scale();
        let at = self.at.map(|(x, y, width, height)| {
            let whole = |logical: f32| (logical * scale).round() as i32;
            Rect::from_edges(whole(x), whole(y), whole(x + width), whole(y + height))
        });
        self.glide.aim(at, scale);
        self.glide.show(cx, cx.children()[0]);
        if !self.glide.is_settled() {
            cx.animate();
        }
        constraints.max
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let change = match self.glide.step(seconds) {
            true => Change::LAYOUT,
            false => Change::NONE,
        };
        Animation {
            change,
            running: !self.glide.is_settled(),
            ..Animation::IDLE
        }
    }
}

impl<S: 'static> From<LandingArea> for Element<S> {
    fn from(area: LandingArea) -> Self {
        Element::with_children(area, vec![landing_mark()])
    }
}
