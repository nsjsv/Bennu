//! 录一个键（改快捷键）：一出现就拿键盘焦点，按的每个键都交给应用，Tab、回车、Esc 也是，不换焦点、
//! 不点按钮。点别处不放焦点：录着键去点「取消」「删掉这个键」时，按钮收到按下的那一刻还在录。

use std::rc::Rc;

use tondo::KeyInput;

use crate::element::Element;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{newer, Change, Children, Event, EventCx, LayoutCx, Status, Widget};

type KeyAction<S> = Rc<dyn Fn(&mut S, &KeyInput)>;

pub struct KeyCapture<S: 'static> {
    /// 新描述带来的内容（「请按键…」），交给树以后就空了。
    content: Option<Element<S>>,
    content_frame: Frame,
    on_key: Option<KeyAction<S>>,
}

/// 显示 `content`、录键的那一块。
pub fn key_capture<S: 'static>(content: impl Into<Element<S>>) -> KeyCapture<S> {
    KeyCapture {
        content: Some(content.into()),
        content_frame: Frame::default(),
        on_key: None,
    }
}

impl<S: 'static> KeyCapture<S> {
    /// 按了一个键（单按修饰键也算一下，是 [`tondo::Key::Modifier`]）。
    pub fn on_key(mut self, action: impl Fn(&mut S, &KeyInput) + 'static) -> Self {
        self.on_key = Some(Rc::new(action));
        self
    }
}

impl<S: 'static> Widget<S> for KeyCapture<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: KeyCapture<S> = newer(newer_widget);
        self.content = incoming.content;
        self.on_key = incoming.on_key;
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
            Event::Key(input) => {
                if let Some(action) = self.on_key.clone() {
                    cx.update(|app| action(app, input));
                }
                Status::Handled
            }
            Event::PressedElsewhere => Status::Handled,
            _ => Status::Ignored,
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn wants_focus(&self) -> bool {
        true
    }
}

crate::into_element!(generic KeyCapture);
