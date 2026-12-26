use crate::element::Element;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{newer, Change, Children, LayoutCx, Widget};

use super::content::Content;

/// `content` 里从一处飞到另一处的（[`crate::morph`]）画在里面所有东西的上面，路上不被隔壁的盖住：大图缩回底下那一条小图里，
/// 两边不是同一个控件。
pub fn stage<S: 'static>(content: impl Into<Element<S>>) -> Element<S> {
    Element::new(Stage {
        content: Content::new(content),
    })
}

struct Stage<S: 'static> {
    content: Content<S>,
}

impl<S: 'static> Widget<S> for Stage<S> {
    fn paints(&self) -> bool {
        false
    }

    fn is_stage(&self) -> bool {
        true
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Stage<S> = newer(newer_widget);
        let change = Change::layout_if(&self.content.frame(), &incoming.content.frame());
        self.content = incoming.content;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        Children::New(vec![self.content.take()])
    }

    fn frame(&self) -> Frame {
        self.content.frame()
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let child = cx.children()[0];
        let size = cx.measure(child, constraints);
        cx.place(child, 0.0, 0.0);
        size
    }
}
