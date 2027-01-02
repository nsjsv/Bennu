//! 滚动条画出来的两样：那一条（悬停时铺成滑槽）和里面的滑块。

use std::rc::Rc;

use tondo::{Axis, Color, FontWeight, Painter, Rect, TextLine};

use super::layout::{cast_shadow, shadow_reach};
use crate::glow::Spot;
use crate::theme::{Palette, Theme};
use crate::units::{Constraints, Extent};
use crate::widget::{newer, Change, LayoutCx, PaintCx, Widget};

/// 滚动条那一条：盖住留给滚动条的整条（物理像素的位置、大小由滚动区排版时定），指针在上面时窗口那一块悬停底铺成
/// 一条圆头的滑槽，和别的能点的控件一样从别处飞过来。自己不画，滑块是它的子控件：滚的时候只重画滑块走过的地方。
pub(crate) struct Rail {
    pub(super) axis: Axis,
    /// 滑块在这一条里的位置（物理像素，相对这一条）；内容放得下就没有滑块，也不要悬停底。
    pub(super) thumb: Option<Rect>,
}

impl<S: 'static> Widget<S> for Rail {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Rail = newer(newer_widget);
        let change = Change::layout_if(&self.thumb, &incoming.thumb);
        self.axis = incoming.axis;
        self.thumb = incoming.thumb;
        change
    }

    /// 只摆滑块，自己不画（滑槽是窗口那一块悬停底）。
    fn paints(&self) -> bool {
        false
    }

    /// 不跟着内容滚：滚动区挪像素时不挪它这一条（[`Scroller::beside_gutter`]）。
    fn pinned(&self) -> bool {
        true
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let thumb = self.thumb.unwrap_or_default();
        let child = cx.children()[0];
        cx.measure(
            child,
            Constraints::tight(thumb.width as f32, thumb.height as f32),
        );
        cx.place(child, thumb.x as f32, thumb.y as f32);
        constraints.min
    }

    fn hover_spot(&self, bounds: Rect, scale: f32, _theme: &Theme) -> Option<Spot> {
        self.thumb?;
        let px = |logical: f32| (logical * scale).round() as i32;
        let (across, along) = (px(TROUGH_INSET.0), px(TROUGH_INSET.1));
        let trough = match self.axis {
            Axis::Vertical => Rect::new(
                bounds.x + across,
                bounds.y + along,
                bounds.width - 2 * across,
                bounds.height - 2 * along,
            ),
            Axis::Horizontal => Rect::new(
                bounds.x + along,
                bounds.y + across,
                bounds.width - 2 * along,
                bounds.height - 2 * across,
            ),
        };
        let radius = trough.width.min(trough.height) as f32 / 2.0 / scale;
        Some(Spot::filling(trough, radius, scale))
    }
}

/// 滚动条的滑块：按悬停、按住的深浅画一个胶囊。按着拖的时候旁边浮出一小块，写着 `says`：拖到谁那里了。
pub(crate) struct Thumb {
    pub(super) axis: Axis,
    pub(super) hover: i32,
    pub(super) held: i32,
    pub(super) says: Option<Rc<str>>,
    /// 滑块沿着滚的方向离滑槽两头多远（物理像素）：横着的那一小块不伸到外面去。
    pub(super) room: (i32, i32),
    /// 按多大的字排的，排出来多宽（逻辑像素）。
    pub(super) shaped: Option<(f32, TextLine, f32)>,
}

/// 那一小块里字离四边多远，和滑块隔多远，出来时从滑块那边滑多远（逻辑像素）。
const PADDING: (f32, f32) = (13.0, 7.0);
const GAP: f32 = 10.0;
const SLIDE: f32 = 8.0;
/// 影子多散。
const SHADOW: f32 = 8.0;

impl<S: 'static> Widget<S> for Thumb {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Thumb = newer(newer_widget);
        let change = Change::paint_if(
            &(self.hover.clamp(0, 4096), self.held),
            &(incoming.hover.clamp(0, 4096), incoming.held),
        );
        self.hover = incoming.hover;
        self.held = incoming.held;
        self.axis = incoming.axis;
        self.room = incoming.room;
        if self.says == incoming.says {
            return change;
        }
        self.says = incoming.says;
        self.shaped = None;
        change | Change::LAYOUT | Change::PAINT
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let size = cx.px(cx.theme().text.body);
        if self.shaped.as_ref().is_none_or(|(at, ..)| *at != size) {
            self.shaped = self.says.as_ref().map(|says| {
                let line = cx.text().line(says, size, FontWeight::Semibold);
                let width = line.width() / cx.scale();
                (size, line, width)
            });
        }
        constraints.min
    }

    fn reach(&self) -> f32 {
        match &self.shaped {
            Some((_, _, width)) => GAP + 2.0 * PADDING.0 + width + shadow_reach(SHADOW),
            None => 0.0,
        }
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let color = thumb_color(
            &cx.theme.palette,
            self.hover as f32 / 4096.0,
            self.held as f32 / 4096.0,
        );
        let radius = cx.bounds.width.min(cx.bounds.height) as f32 / 2.0;
        painter.fill_rounded_rect(cx.bounds, radius, color);
        self.paint_saying(painter, cx);
    }
}

crate::into_element!(Thumb);

impl Thumb {
    fn paint_saying(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let Some((_, line, _)) = self.shaped.as_ref().filter(|_| self.held > 0) else {
            return;
        };
        let held = self.held as f32 / 4096.0;
        let alpha = held.clamp(0.0, 1.0);
        let px = |logical: f32| cx.px(logical).round() as i32;
        let width = line.width().ceil() as i32 + 2 * px(PADDING.0);
        let height = line.height().ceil() as i32 + 2 * px(PADDING.1);
        let away = px(GAP) - ((1.0 - held) * cx.px(SLIDE)).round() as i32;
        let thumb = cx.bounds;
        let (x, y) = match self.axis {
            Axis::Vertical => (
                thumb.x - away - width,
                thumb.y + (thumb.height - height) / 2,
            ),
            Axis::Horizontal => {
                let centred = (thumb.width - width) / 2;
                let most = (self.room.1 + thumb.width - width).max(-self.room.0);
                (
                    thumb.x + centred.clamp(-self.room.0, most),
                    thumb.y - away - height,
                )
            }
        };
        let area = Rect::new(x, y, width, height);
        let palette = &cx.theme.palette;
        let radius = cx.px(cx.theme.radius.control);
        cast_shadow(painter, cx, area, radius, (SHADOW, alpha));
        painter.fill_rounded_rect(area, radius, palette.inverse.with_alpha(alpha));
        let ink = palette.on_inverse.with_alpha(alpha);
        let top = y + ((height as f32 - line.height()) / 2.0).round() as i32;
        line.draw(painter, cx.text, x + px(PADDING.0), top, ink);
    }
}

/// 悬停底铺的那条滑槽比留给滚动条的那一条横着各窄多少、两头各缩进多少（逻辑像素）：变粗的滑块（10）在 14 宽的那一条
/// 里，两边各空一点，看得出是垫在滑槽里。
const TROUGH_INSET: (f32, f32) = (1.0, 2.0);

/// 滑块的颜色：平常是分隔线那么淡，指针到了那一条上（`hover` 到 1）深一档，按住拖（`held` 到 1）再往字的颜色靠一半。
pub(super) fn thumb_color(palette: &Palette, hover: f32, held: f32) -> Color {
    palette
        .outline
        .mix(palette.muted, hover.clamp(0.0, 1.0))
        .mix(palette.text, 0.5 * held.clamp(0.0, 1.0))
}
