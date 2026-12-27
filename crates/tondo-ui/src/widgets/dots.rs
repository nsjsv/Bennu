//! 一簇标签色的小圆点：几种颜色往右错开一点交叠着（侧栏里同名不同色的标签合成一行）。平时和
//! [`crate::chip`] 里的点一样大；没有颜色时不占地方。

use tondo::Painter;

use super::choice::Dot;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{newer, Change, LayoutCx, PaintCx, Widget};

/// 点多大（逻辑像素）；后一个往右错开半个。
const SIZE: f32 = 8.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Dots {
    dots: Vec<Dot>,
    size: f32,
}

/// `dots` 依次往右错开交叠，后面的压在前面的上面。
pub fn dots(dots: Vec<Dot>) -> Dots {
    Dots { dots, size: SIZE }
}

impl Dots {
    /// 每个点多大（逻辑像素）。
    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }
}

impl<S: 'static> Widget<S> for Dots {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Dots = newer(newer_widget);
        let change = Change::layout_if(
            &(self.dots.len(), self.size),
            &(incoming.dots.len(), incoming.size),
        ) | Change::paint_if(&self.dots, &incoming.dots);
        *self = incoming;
        change
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let width = match self.dots.len() {
            0 => 0.0,
            count => cx.px(self.size + self.size / 2.0 * (count - 1) as f32),
        };
        let content = Extent::new(width.round(), cx.px(self.size).round());
        constraints.fit(Frame::default(), content, cx.scale())
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let (bounds, palette) = (cx.bounds, &cx.theme.palette);
        let radius = cx.px(self.size / 2.0);
        let y = bounds.y as f32 + bounds.height as f32 / 2.0;
        for (index, dot) in self.dots.iter().enumerate() {
            let x = bounds.x as f32 + radius + radius * index as f32;
            painter.fill_circle((x, y), radius, dot.color(palette));
        }
    }
}

crate::into_element!(Dots);
