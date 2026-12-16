//! 指针在一块上面时的样子由应用定（忙、能抓着拖、放大镜）。里面的控件自己有样子的（输入框里的竖线、分隔条的
//! 箭头）照它们的。

use tondo::PointerShape;

use crate::element::Element;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{newer, Change, Children, LayoutCx, Widget};

pub struct WithPointer<S: 'static> {
    shape: PointerShape,
    content: Option<Element<S>>,
    content_frame: Frame,
}

/// 指针在 `content` 上时是 `shape` 的样子。
pub fn with_pointer<S: 'static>(
    shape: PointerShape,
    content: impl Into<Element<S>>,
) -> WithPointer<S> {
    WithPointer {
        shape,
        content: Some(content.into()),
        content_frame: Frame::default(),
    }
}

impl<S: 'static> Widget<S> for WithPointer<S> {
    /// 只摆子控件，自己不画。
    fn paints(&self) -> bool {
        false
    }

    // 指针的样子平台每处理完一件事都重新问，变了不用重画。
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: WithPointer<S> = newer(newer_widget);
        self.shape = incoming.shape;
        self.content = incoming.content;
        Change::NONE
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let content = self.content.take().expect("每份新描述都带着内容");
        self.content_frame = content.widget.frame();
        Children::New(vec![content])
    }

    fn frame(&self) -> Frame {
        self.content_frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let content = cx.children()[0];
        let size = cx.measure(content, constraints);
        cx.place(content, 0.0, 0.0);
        size
    }

    fn pointer_shape(&self) -> PointerShape {
        self.shape
    }
}

crate::into_element!(generic WithPointer);
