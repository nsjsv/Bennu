//! 下拉框的 Esc：开着时收起并捕获（窗口不再拿它关自己），关着时不碰。
//!
//! 用 iced 的空渲染器 `()` 直接驱动 `Widget::update`。

use iced::advanced::widget::Tree;
use iced::advanced::{clipboard, layout, mouse, Layout, Shell};
use iced::keyboard::{self, key};
use iced::widget::PickList;
use iced::{Element, Event, Rectangle, Size, Theme};

use super::Dropdown;

#[derive(Debug, Clone, PartialEq)]
enum Message {
    Picked(&'static str),
    Closed,
}

const OPTIONS: [&str; 2] = ["one", "two"];

struct Harness<'a> {
    element: Element<'a, Message, Theme, ()>,
    tree: Tree,
    node: layout::Node,
    messages: Vec<Message>,
}

impl Harness<'_> {
    fn new() -> Self {
        let pick_list =
            PickList::new(&OPTIONS[..], Some("one"), Message::Picked).on_close(Message::Closed);
        let mut element: Element<'_, Message, Theme, ()> = Dropdown::new(pick_list).into();
        let mut tree = Tree::new(&element);
        let limits = layout::Limits::new(Size::ZERO, Size::new(200.0, 40.0));
        let node = element.as_widget_mut().layout(&mut tree, &(), &limits);
        Self {
            element,
            tree,
            node,
            messages: Vec::new(),
        }
    }

    /// 返回这次事件是否被捕获。
    fn send(&mut self, event: Event) -> bool {
        let bounds = self.node.bounds();
        let mut shell = Shell::new(&mut self.messages);
        self.element.as_widget_mut().update(
            &mut self.tree,
            &event,
            Layout::new(&self.node),
            mouse::Cursor::Available(bounds.center()),
            &(),
            &mut clipboard::Null,
            &mut shell,
            &Rectangle::with_size(Size::new(200.0, 200.0)),
        );
        shell.is_event_captured()
    }

    fn open(&mut self) {
        assert!(self.send(Event::Mouse(mouse::Event::ButtonPressed(
            mouse::Button::Left
        ))));
    }

    fn escape(&mut self) -> bool {
        let key = keyboard::Key::Named(key::Named::Escape);
        self.send(Event::Keyboard(keyboard::Event::KeyPressed {
            modified_key: key.clone(),
            key,
            physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
            location: keyboard::Location::Standard,
            modifiers: keyboard::Modifiers::default(),
            text: None,
            repeat: false,
        }))
    }
}

#[test]
fn escape_closes_an_open_dropdown_and_keeps_the_key() {
    let mut dropdown = Harness::new();
    dropdown.open();

    assert!(dropdown.escape());
    assert_eq!(dropdown.messages, [Message::Closed]);
    // 已经收起：下一下 Esc 归窗口。
    assert!(!dropdown.escape());
    assert_eq!(dropdown.messages, [Message::Closed]);
}

#[test]
fn escape_on_a_closed_dropdown_is_left_for_the_window() {
    let mut dropdown = Harness::new();

    assert!(!dropdown.escape());
    assert!(dropdown.messages.is_empty());
}
