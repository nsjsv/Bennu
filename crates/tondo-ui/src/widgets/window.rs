//! 自己画的窗口边上用的：按住拖窗口。

use crate::element::Element;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{newer, Change, Children, Event, EventCx, LayoutCx, Status, Widget};
use tondo::PointerButton;

pub struct DragWindow<S: 'static> {
    content: Option<Element<S>>,
    content_frame: Frame,
}

/// 按住 `content` 里没被别的控件接走的地方（标题栏的空白）拖窗口。
pub fn drag_window<S: 'static>(content: impl Into<Element<S>>) -> DragWindow<S> {
    DragWindow {
        content: Some(content.into()),
        content_frame: Frame::default(),
    }
}

impl<S: 'static> Widget<S> for DragWindow<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: DragWindow<S> = newer(newer_widget);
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

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match event {
            Event::PointerPressed {
                button: PointerButton::Primary,
                ..
            } => {
                cx.begin_window_move();
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }
}

crate::into_element!(generic DragWindow);
