//! 整块淡一些：子控件照常排、照常接输入，画出来乘上一个不透明度（剪切了还没粘贴的文件、被忽略的文件）。

use crate::element::Element;
use crate::units::{Constraints, Extent};
use crate::widget::{newer, Change, Children, LayoutCx, Widget};

pub struct Faded<S: 'static> {
    content: Option<Element<S>>,
    /// 0（看不见）到 1（原样）。
    opacity: f32,
}

/// `content` 画出来乘上 `opacity`（0 到 1）。
pub fn faded<S: 'static>(content: impl Into<Element<S>>, opacity: f32) -> Faded<S> {
    Faded {
        content: Some(content.into()),
        opacity: opacity.clamp(0.0, 1.0),
    }
}

impl<S: 'static> Widget<S> for Faded<S> {
    /// 只摆子控件，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Faded<S> = newer(newer_widget);
        let change = Change::layout_if(&self.opacity, &incoming.opacity);
        self.opacity = incoming.opacity;
        self.content = incoming.content;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        match self.content.take() {
            Some(content) => Children::New(vec![content]),
            None => Children::Keep,
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let Some(&content) = cx.children().first() else {
            return Extent::ZERO;
        };
        let extent = cx.measure(content, constraints);
        cx.place(content, 0.0, 0.0);
        cx.fade(content, self.opacity);
        extent
    }
}

crate::into_element!(generic Faded);
