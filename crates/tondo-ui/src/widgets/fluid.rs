//! 宽跟着内容走的一块（书架：平时一个图标，拖着文件时变成一条「放到这里」）：内容变宽变窄时从现在的宽滑过去，不一下子跳到位。
//! 内容按它最后的宽排，还没露出来的那截从右边裁掉。给的地方不够时不超过它。

use tondo::{Spring, SpringParams};

use super::content::Content;
use crate::element::Element;
use crate::units::{Constraints, Extent, Frame, Length};
use crate::widget::{newer, Animation, Change, Children, Edge, LayoutCx, Overflow, Widget};

pub struct Fluid<S: 'static> {
    content: Content<S>,
    /// 现在多宽（物理像素）；第一次排版直接到位，之前没有。
    width: Option<Spring>,
    painted: i32,
    /// 内容最后的宽（物理像素）。
    wanted: f32,
}

/// `content` 变宽变窄时滑过去。
pub fn fluid<S: 'static>(content: impl Into<Element<S>>) -> Fluid<S> {
    Fluid {
        content: Content::new(content),
        width: None,
        painted: 0,
        wanted: 0.0,
    }
}

impl<S: 'static> Widget<S> for Fluid<S> {
    /// 只摆子控件，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Fluid<S> = newer(newer_widget);
        self.content = incoming.content;
        Change::NONE
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        Children::New(vec![self.content.take()])
    }

    fn frame(&self) -> Frame {
        Frame {
            width: Length::Hug,
            height: self.content.frame().height,
        }
    }

    fn overflow(&self) -> Overflow {
        match (self.painted as f32) < self.wanted {
            true => Overflow::Cut(Edge::Right),
            false => Overflow::Visible,
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let content = cx.children()[0];
        let room = Constraints {
            min: Extent::new(0.0, constraints.min.height),
            max: constraints.max,
        };
        let size = cx.measure(content, room);
        cx.place(content, 0.0, 0.0);
        self.wanted = size.width.round();
        let wanted = f64::from(self.wanted);
        let width = self
            .width
            .get_or_insert_with(|| Spring::new(wanted, SpringParams::REARRANGE));
        if width.target() != wanted {
            width.set_target(wanted);
            cx.animate();
        }
        self.painted = width.value().round() as i32;
        Extent::new(
            (self.painted as f32).min(constraints.max.width),
            size.height,
        )
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let Some(width) = &mut self.width else {
            return Animation::IDLE;
        };
        width.step(seconds);
        Animation {
            change: Change::layout_if(&self.painted, &(width.value().round() as i32)),
            running: !width.is_settled(),
            ..Animation::IDLE
        }
    }
}

crate::into_element!(generic Fluid);
