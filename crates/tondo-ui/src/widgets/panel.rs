//! 能浮起来的面板（悬浮的侧栏），[`crate::Split::floating`] 拿它装前一块。贴着边时什么也不画，露着后面的窗口底；浮起来时是
//! 一块圆角的底，有内容从它底下滑过去就是毛玻璃。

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
        *self = incoming;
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
        let above = cx.px(self.margin).round();
        let content = cx.children()[0];
        cx.measure(content, Constraints::tight(own.width, own.height + above));
        cx.place(content, 0.0, -above);
        own
    }

    fn ground(&self) -> Option<Tone> {
        (self.lift > 0.0).then_some(Tone::Rail)
    }

    fn floats(&self) -> bool {
        self.lift > 0.0
    }

    fn backdrop(&self, bounds: Rect, scale: f32) -> Option<(Rect, Rect)> {
        (self.lift > 0.0).then(|| (bounds, glass::read_area(bounds, scale)))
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
                cx.lay_glass(painter, radius, glass::frost(rail, sheet, tint, cx.scale));
            }
            false => painter.replace_rounded_rect(cx.bounds, radius, rail),
        }
        cx.paint_glow(painter, self.corner);
    }
}

crate::into_element!(generic Panel);
