//! 标题栏那样的一条：两头各一块按自己的宽，中间一块（标题）放得下时在整条的正中，两头不一样宽也不偏；
//! 正中会碰到哪一头就挪开一点，再放不下就只拿两头剩下的宽，自己省略。

use crate::element::Element;
use crate::units::{fill, Align, Constraints, Extent, Frame, Length};
use crate::widget::{newer, Change, Children, LayoutCx, Widget};

pub struct Between<S: 'static> {
    /// 左、中、右，交给树以后就空了。
    parts: Option<[Element<S>; 3]>,
    /// 中间那块离两头至少空多宽（逻辑像素）。
    gap: f32,
    frame: Frame,
}

/// `middle` 在 `left`、`right` 中间；三块上下居中，整条占满宽。
pub fn between<S: 'static>(
    left: impl Into<Element<S>>,
    middle: impl Into<Element<S>>,
    right: impl Into<Element<S>>,
) -> Between<S> {
    Between {
        parts: Some([left.into(), middle.into(), right.into()]),
        gap: 0.0,
        frame: Frame {
            width: fill(),
            height: Length::Hug,
        },
    }
}

impl<S: 'static> Between<S> {
    pub fn gap(mut self, logical: f32) -> Self {
        self.gap = logical;
        self
    }

    pub fn height(mut self, height: impl Into<Length>) -> Self {
        self.frame.height = height.into();
        self
    }
}

/// `width` 宽的一块放在 `total` 宽的正中，挪进 `[start, end]` 里。
fn centered(total: f32, width: f32, (start, end): (f32, f32)) -> f32 {
    ((total - width) / 2.0).min(end - width).max(start)
}

impl<S: 'static> Widget<S> for Between<S> {
    /// 只摆三块，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Between<S> = newer(newer_widget);
        let change = Change::layout_if(&(self.gap, self.frame), &(incoming.gap, incoming.frame));
        self.parts = incoming.parts;
        self.gap = incoming.gap;
        self.frame = incoming.frame;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let parts = self.parts.take().expect("每份新描述都带着三块");
        Children::New(parts.into())
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let [left, middle, right] = cx.children()[..] else {
            unreachable!("描述里总是三块");
        };
        let room = constraints.inside(self.frame, cx.scale()).max;
        let gap = cx.px(self.gap);
        let left_size = cx.measure(left, Constraints::new(room.width, room.height));
        let beside = (room.width - left_size.width).max(0.0);
        let right_size = cx.measure(right, Constraints::new(beside, room.height));
        let free = (left_size.width + gap, room.width - right_size.width - gap);
        let middle_size = cx.measure(
            middle,
            Constraints::new((free.1 - free.0).max(0.0), room.height),
        );
        let tallest = [left_size, middle_size, right_size]
            .into_iter()
            .fold(0.0_f32, |tallest, size| tallest.max(size.height));
        let own = constraints.fit(self.frame, Extent::new(room.width, tallest), cx.scale());
        let places = [
            (left, left_size, 0.0),
            (
                middle,
                middle_size,
                centered(own.width, middle_size.width, free),
            ),
            (right, right_size, own.width - right_size.width),
        ];
        for (child, size, x) in places {
            cx.place(
                child,
                x.round(),
                Align::Center.offset(own.height, size.height).round(),
            );
        }
        own
    }
}

crate::into_element!(generic Between);
