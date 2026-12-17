//! 滚动区顶栏垫的毛玻璃：把底下已经画好的（滚过去的内容）糊开，再盖一层半透明的滚动区底色。没滚时底下只有
//! 底色，糊开、盖上还是同一个颜色，看着和不透明的一样。

use tondo::{blur_reach, Frost, Painter, Rect};

use crate::element::Element;
use crate::theme::{Corner, Tone};
use crate::units::{Constraints, Extent};
use crate::widget::{newer, Change, LayoutCx, PaintCx, Widget};

/// 糊多开（逻辑像素的 σ）：字糊成灰影，彩色的块透出颜色。
const SIGMA: f32 = 10.0;
/// 盖的底色多浓：糊开的内容透出一半，看得出底下滚过去的是什么；标题照样清楚。原来 0.72，2026-12-16 用户：
/// 「弄得更透一些」。
const TINT: f32 = 0.5;

pub(crate) struct Glass {
    /// 滚动区的底色（`None` 是窗口底）。
    tone: Option<Tone>,
}

/// 垫在 `content` 底下、横着占满给它的宽度的一块玻璃，盖的是 `tone` 那种底色。
pub(crate) fn glass<S: 'static>(tone: Option<Tone>, content: Element<S>) -> Element<S> {
    Element::with_children(Glass { tone }, vec![content])
}

impl<S: 'static> Widget<S> for Glass {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Glass = newer(newer_widget);
        let change = Change::paint_if(&self.tone, &incoming.tone);
        self.tone = incoming.tone;
        change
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
        let color = self
            .tone
            .map_or(cx.window, |tone| cx.theme.palette.tone(tone));
        let frost = Frost::new(cx.px(SIGMA)).tint(color.with_alpha(color.a * TINT));
        painter.blur_behind(cx.bounds, 0.0, frost);
        // 顶栏里的按钮被悬停底包着时画在玻璃上面；滚到底下的内容的悬停底不进这里（`Widget::scroll_view`）。
        cx.paint_glow(painter, Corner::Square);
    }

    fn backdrop(&self, bounds: Rect, scale: f32) -> Option<(Rect, Rect)> {
        Some((bounds, bounds.inset(-blur_reach(SIGMA * scale))))
    }
}
