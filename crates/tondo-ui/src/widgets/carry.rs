//! 按住拖着要放到别处的东西（[`crate::Gestures::carries`]）时，跟着指针走、不挡指针的影子（[`see_through`]）。接着它的
//! 一排是 [`crate::drop_row`]。

use super::content::Content;
use crate::element::Element;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{newer, Change, Children, LayoutCx, Widget};

/// 指针穿过 `content`：点到、悬停、拖着经过的都是它底下的，或者包着它的那一层。跟着指针走的影子用（不然拖着
/// 它的时候指针底下永远是它自己）；编辑工具栏时栏上的项也用，按下去的是外面拖它的那一层，不是按钮本身。
pub fn see_through<S: 'static>(content: impl Into<Element<S>>) -> Element<S> {
    Element::new(SeeThrough {
        content: Content::new(content),
    })
}

/// 照里面那个占地方（占满的还是占满）。
struct SeeThrough<S: 'static> {
    content: Content<S>,
}

impl<S: 'static> Widget<S> for SeeThrough<S> {
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: SeeThrough<S> = newer(newer_widget);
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

    fn passes_pointer(&self) -> bool {
        true
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let child = cx.children()[0];
        let size = cx.measure(child, constraints);
        cx.place(child, 0.0, 0.0);
        size
    }
}
