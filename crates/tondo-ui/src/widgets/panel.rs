//! 能浮起来的面板（悬浮的侧栏），[`crate::Split::floating`] 拿它装前一块。贴着边时什么也不画，露着后面的窗口底；浮起来时是
//! 一块圆角的底，有内容从它底下滑过去就是毛玻璃，四周空着的那一圈也跟着糊开：不然那里剩下清清楚楚的几截碎块。

use tondo::{Painter, Rect};

use super::glass;
use crate::element::Element;
use crate::theme::{Corner, Tone};
use crate::units::{Constraints, Extent};
use crate::widget::{newer, Change, Children, LayoutCx, PaintCx, Widget};

pub(super) struct Panel<S: 'static> {
    /// 新描述带来的内容，交给树以后就空了；只换样子（一路浮起来）时没有，原来的不动。
    pub(super) content: Option<Element<S>>,
    pub(super) corner: Corner,
    /// 这时四周空多少（逻辑像素）。
    pub(super) margin: f32,
    /// 浮起来几成（0–1）。
    pub(super) lift: f32,
    /// 上下两头圆角弯着的那一截多高（物理像素），排版时算。
    pub(super) bend: i32,
}

/// 右边糊到面板外面多远，合四周空的几倍：过了空白、到内容静止时开始的地方，从那里往面板渐渐糊开。
const HAZE: f32 = 2.0;

impl<S: 'static> Panel<S> {
    /// 有内容滑过来时糊开的那一块：面板和它四周。`bounds` 是面板的范围。
    fn haze(&self, bounds: Rect, scale: f32) -> Rect {
        bounds.inset(-(self.reach_across(scale) as i32))
    }

    /// 面板上下两头圆角之间的那一截。
    fn straight(&self, bounds: Rect) -> Rect {
        Rect::from_edges(
            bounds.x,
            bounds.y + self.bend,
            bounds.right(),
            bounds.bottom() - self.bend,
        )
    }

    /// 右边从清楚到糊开有多宽（物理像素）。
    fn reach_across(&self, scale: f32) -> f32 {
        (self.margin * HAZE * scale).ceil()
    }
}

impl<S: 'static> Widget<S> for Panel<S> {
    fn paints(&self) -> bool {
        self.lift > 0.0
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Panel<S> = newer(newer_widget);
        let looks = (self.corner, self.margin, self.lift);
        let incoming_looks = (incoming.corner, incoming.margin, incoming.lift);
        let change = match looks == incoming_looks {
            true => Change::NONE,
            false => Change::LAYOUT | Change::PAINT,
        };
        *self = Panel {
            bend: self.bend,
            ..incoming
        };
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        match self.content.take() {
            Some(content) => Children::New(vec![content]),
            None => Children::Keep,
        }
    }

    /// 内容的上沿一直和旁边那块的上沿齐，浮不浮起来都不上下挪：顶上那条里的按钮总和旁边的工具栏在一条线上。
    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let own = constraints.max;
        // 平滑圆角的弯不到半径的两倍长。
        self.bend = (2.0 * cx.px(cx.theme().radius.of(self.corner)) * self.lift).ceil() as i32;
        let above = cx.px(self.margin).round();
        let content = cx.children()[0];
        cx.measure(content, Constraints::tight(own.width, own.height + above));
        cx.place(content, 0.0, -above);
        own
    }

    fn reach(&self) -> f32 {
        self.margin * HAZE
    }

    fn ground(&self) -> Option<Tone> {
        (self.lift > 0.0).then_some(Tone::Rail)
    }

    fn straight_part(&self, bounds: Rect) -> Option<Rect> {
        Some(self.straight(bounds))
    }

    fn floats(&self) -> bool {
        self.lift > 0.0
    }

    fn backdrop(&self, bounds: Rect, scale: f32) -> Option<(Rect, Rect)> {
        // 画的时候裁在糊开的那一块里，读不到它外面。
        let haze = self.haze(bounds, scale);
        (self.lift > 0.0).then_some((haze, haze))
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        if self.lift == 0.0 {
            return;
        }
        let radius = cx.corner(self.corner) * self.lift;
        let (rail, sheet) = (cx.grounds.rail, cx.grounds.sheet);
        match cx.laid_over {
            true => {
                // 贴着边时底下的内容一点不透，从那里起一路透出来。
                let tint = 1.0 - (1.0 - glass::TINT) * self.lift;
                // 上、下、左边一直糊到窗口外面，只有右边渐渐清楚。
                let feather = self.reach_across(cx.scale);
                let haze = self.haze(cx.bounds, cx.scale);
                let outside = haze.inset(-(feather as i32));
                let around = Rect::from_edges(outside.x, outside.y, haze.right(), outside.bottom());
                // 面板除了上下有圆角的那两截都盖得满满的，这一圈不用画到它底下。
                let paper = glass::frost(sheet, sheet, tint, cx.scale)
                    .feather(feather)
                    .around(self.straight(cx.bounds));
                cx.lay_glass(painter, around, 0.0, paper);
                painter.blur_again(cx.bounds, radius, glass::frost(rail, sheet, tint, cx.scale));
            }
            false => painter.replace_rounded_rect(cx.bounds, radius, rail),
        }
        cx.paint_glow(painter, self.corner);
    }
}

crate::into_element!(generic Panel);
