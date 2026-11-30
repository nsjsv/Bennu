//! 下拉框：iced 的 `PickList` 加上 Esc 收起。

use std::borrow::Borrow;

use iced::advanced::widget::tree::{self, Tree};
use iced::advanced::{layout, mouse, overlay, renderer, text, Clipboard, Layout, Shell, Widget};
use iced::keyboard::{self, key};
use iced::widget::PickList;
use iced::{Element, Event, Length, Rectangle, Size, Theme, Vector};

/// 开着的下拉框是窗口最上面一层，Esc 先收起它。`PickList` 不认键盘，Esc 会漏给窗口（设置窗口按 Esc
/// 关掉自己）；它的开关状态也不对外，收起它只有“点在外面”这一个入口：把 Esc 换成一次没有指针位置的
/// 按下交给它——开着就收起并捕获这次事件，关着时这样的按下它不理。
pub struct Dropdown<'a, T, L, V, Message, Renderer = iced::Renderer>
where
    T: ToString + PartialEq + Clone,
    L: Borrow<[T]> + 'a,
    V: Borrow<T> + 'a,
    Renderer: text::Renderer,
{
    pick_list: PickList<'a, T, L, V, Message, Theme, Renderer>,
}

impl<'a, T, L, V, Message, Renderer> Dropdown<'a, T, L, V, Message, Renderer>
where
    T: ToString + PartialEq + Clone,
    L: Borrow<[T]> + 'a,
    V: Borrow<T> + 'a,
    Message: Clone,
    Renderer: text::Renderer,
{
    pub(super) fn new(pick_list: PickList<'a, T, L, V, Message, Theme, Renderer>) -> Self {
        Self { pick_list }
    }

    pub fn width(self, width: impl Into<Length>) -> Self {
        Self {
            pick_list: self.pick_list.width(width),
        }
    }
}

fn is_escape_press(event: &Event) -> bool {
    matches!(
        event,
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Named(key::Named::Escape),
            ..
        })
    )
}

impl<'a, T, L, V, Message, Renderer> Widget<Message, Theme, Renderer>
    for Dropdown<'a, T, L, V, Message, Renderer>
where
    T: Clone + ToString + PartialEq + 'a,
    L: Borrow<[T]> + 'a,
    V: Borrow<T> + 'a,
    Message: Clone + 'a,
    Renderer: text::Renderer + 'a,
{
    fn tag(&self) -> tree::Tag {
        self.pick_list.tag()
    }

    fn state(&self) -> tree::State {
        self.pick_list.state()
    }

    fn size(&self) -> Size<Length> {
        self.pick_list.size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.pick_list.layout(tree, renderer, limits)
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        if is_escape_press(event) {
            let press_outside = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
            self.pick_list.update(
                tree,
                &press_outside,
                layout,
                mouse::Cursor::Unavailable,
                renderer,
                clipboard,
                shell,
                viewport,
            );
            return;
        }
        self.pick_list.update(
            tree, event, layout, cursor, renderer, clipboard, shell, viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.pick_list
            .mouse_interaction(tree, layout, cursor, viewport, renderer)
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.pick_list
            .draw(tree, renderer, theme, style, layout, cursor, viewport);
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.pick_list
            .overlay(tree, layout, renderer, viewport, translation)
    }
}

impl<'a, T, L, V, Message, Renderer> From<Dropdown<'a, T, L, V, Message, Renderer>>
    for Element<'a, Message, Theme, Renderer>
where
    T: Clone + ToString + PartialEq + 'a,
    L: Borrow<[T]> + 'a,
    V: Borrow<T> + 'a,
    Message: Clone + 'a,
    Renderer: text::Renderer + 'a,
{
    fn from(dropdown: Dropdown<'a, T, L, V, Message, Renderer>) -> Self {
        Element::new(dropdown)
    }
}

#[cfg(test)]
#[path = "dropdown_tests.rs"]
mod tests;
