//! 毛玻璃：把底下已经画好的（滚过去的内容）糊开，再盖一层半透明的底色。底下没有内容、只有底时，糊开、盖上正好是
//! 玻璃自己的底色，看着和不透明的一样。滚动区的顶栏（[`glass`]）、浮着的面板（[`super::panel`]）和浮在内容上的条
//! （[`developing`]）用。

use tondo::{blur_reach, Color, Frost, Painter, Rect};

use crate::element::Element;
use crate::theme::Corner;
use crate::units::{Constraints, Extent};
use crate::widget::{newer, Change, LayoutCx, PaintCx, Widget};

/// 糊多开（逻辑像素的 σ）：字糊成灰影，彩色的块透出颜色。
const SIGMA: f32 = 10.0;
/// 盖的底色多浓：糊开的内容透出一半，看得出底下滚过去的是什么；标题照样清楚。原来 0.72，2026-12-16 用户：
/// 「弄得更透一些」。
pub(crate) const TINT: f32 = 0.5;

/// 底色是 `ground` 的玻璃，压在 `under` 这个底上，盖的颜色 `tint` 那么浓（1 是一点不透）：盖的颜色按 `under` 透上来的
/// 那几成反推，底下没有内容时正好是 `ground`。
pub(crate) fn frost(ground: Color, under: Color, tint: f32, scale: f32) -> Frost {
    let through = 1.0 - tint;
    let alpha = (ground.a - under.a * through) / tint;
    let channel = |ground_channel: f32, under_channel: f32| {
        let whole = ground_channel * ground.a - under_channel * under.a * through;
        whole / (tint * alpha)
    };
    let color = Color::rgba(
        channel(ground.r, under.r),
        channel(ground.g, under.g),
        channel(ground.b, under.b),
        alpha,
    );
    Frost::new(SIGMA * scale).tint(color, tint)
}

/// 浮在内容上的条：盖 `ground`，`tint` 那么浓。`shown` 是浮出来几成（0–1）：从清清楚楚一路糊开、盖上，头尾都不跳。整块
/// 淡入淡出（[`crate::LayoutCx::fade`]）做不到：淡着的先画在一层透明的上面，读不到底下的内容。
pub(super) fn developing(ground: Color, tint: f32, shown: f32, scale: f32) -> Frost {
    Frost::new(SIGMA * shown * scale).tint(ground, tint * shown)
}

/// 糊开了 `shown` 那么多（0–1）的玻璃 `glass` 要读到多远。
pub(super) fn read_area(glass: Rect, shown: f32, scale: f32) -> Rect {
    glass.inset(-blur_reach(SIGMA * shown * scale))
}

struct Glass;

/// 垫在 `content` 底下、横着占满给它的宽度的一块玻璃，盖的是滚动区的底色。
pub(crate) fn glass<S: 'static>(content: Element<S>) -> Element<S> {
    Element::with_children(Glass, vec![content])
}

impl<S: 'static> Widget<S> for Glass {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let Glass = newer(newer_widget);
        Change::NONE
    }

    /// 钉在滚动区顶上，不跟着内容滚。
    fn pinned(&self) -> bool {
        true
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let content = cx.children()[0];
        let size = cx.measure(content, constraints);
        cx.place(content, 0.0, 0.0);
        Extent::new(constraints.max.width, size.height)
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let paper = frost(cx.ground, cx.ground, TINT, cx.scale);
        cx.lay_glass(painter, cx.bounds, 0.0, paper);
        // 顶栏里的按钮被悬停底包着时画在玻璃上面；滚到底下的内容的悬停底不进这里（`Widget::scroll_view`）。
        cx.paint_glow(painter, Corner::Square);
    }

    fn backdrop(&self, bounds: Rect, scale: f32) -> Option<(Rect, Rect)> {
        Some((bounds, read_area(bounds, 1.0, scale)))
    }
}
