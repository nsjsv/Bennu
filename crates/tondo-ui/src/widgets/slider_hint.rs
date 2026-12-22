//! 滑块上指针那里浮出来的一块（[`crate::Slider::hint`]）：贴在滑块上面、指针的正上方。内容由应用给，这里只定摆在哪。

use super::content::Content;
use crate::element::Element;
use crate::units::{Constraints, Extent};
use crate::widget::{newer, Change, Children, Layer, LayoutCx, Widget};

pub(crate) struct SliderHint<S: 'static> {
    content: Content<S>,
    /// 正中在滑块的哪里（逻辑像素，从左边算）。
    center: f32,
}

pub(super) fn slider_hint<S: 'static>(content: Element<S>, center: f32) -> Element<S> {
    SliderHint {
        content: Content::new(content),
        center,
    }
    .into()
}

impl<S: 'static> Widget<S> for SliderHint<S> {
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: SliderHint<S> = newer(newer_widget);
        let change = Change::layout_if(&self.center, &incoming.center);
        self.content = incoming.content;
        self.center = incoming.center;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        Children::New(vec![self.content.take()])
    }

    fn layer(&self) -> Option<Layer> {
        Some(Layer::Above {
            center: self.center,
        })
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let content = cx.children()[0];
        let size = cx.measure(content, constraints);
        cx.place(content, 0.0, 0.0);
        size
    }
}

crate::into_element!(generic SliderHint);
