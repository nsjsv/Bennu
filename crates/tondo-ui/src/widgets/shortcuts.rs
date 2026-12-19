//! 一块里的快捷键：焦点在这一块里面（输入框、列表、查看器）时，里面的控件没用掉的键交到这里，问应用要不要
//! （查找条里的 Shift+回车、F3、Ctrl+F）。和 Qt 的「控件和子控件」范围的快捷键一样：出了这一块就不管。

use std::rc::Rc;

use tondo::KeyInput;

use super::gestures::KeyAction;
use crate::element::Element;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{newer, Change, Children, Event, EventCx, LayoutCx, Status, Widget};

type Keys<S> = Rc<dyn Fn(&KeyInput) -> Option<KeyAction<S>>>;

pub struct Shortcuts<S: 'static> {
    content: Option<Element<S>>,
    content_frame: Frame,
    keys: Keys<S>,
}

/// `content` 里没用掉的键先问 `keys`：要就交回要做的事，不要的接着往外交。
pub fn shortcuts<S: 'static>(
    content: impl Into<Element<S>>,
    keys: impl Fn(&KeyInput) -> Option<KeyAction<S>> + 'static,
) -> Shortcuts<S> {
    Shortcuts {
        content: Some(content.into()),
        content_frame: Frame::default(),
        keys: Rc::new(keys),
    }
}

impl<S: 'static> Widget<S> for Shortcuts<S> {
    /// 只摆子控件，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Shortcuts<S> = newer(newer_widget);
        self.content = incoming.content;
        self.keys = incoming.keys;
        Change::NONE
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        match self.content.take() {
            Some(content) => {
                self.content_frame = content.widget.frame();
                Children::New(vec![content])
            }
            None => Children::Keep,
        }
    }

    fn frame(&self) -> Frame {
        self.content_frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let Some(&content) = cx.children().first() else {
            return constraints.min;
        };
        let extent = cx.measure(content, constraints);
        cx.place(content, 0.0, 0.0);
        extent
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        let Event::Key(input) = event else {
            return Status::Ignored;
        };
        match (self.keys)(input) {
            Some(action) => {
                cx.update(action);
                Status::Handled
            }
            None => Status::Ignored,
        }
    }
}

crate::into_element!(generic Shortcuts);
