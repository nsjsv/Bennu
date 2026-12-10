//! 带 × 的标签里标题怎么摆：在整个标签里居中；放不下时往左挪、让开 ×，左边为对称留的那块也
//! 让给标题。用左右各一个固定空位来居中的话，窄标签里那块空位白占 24 像素，选中的标签只剩图标
//! 和 ×（2026-12-10 用户报）。没 × 的标签标题也是在整个标签里居中，所以短标题出不出 × 位置都
//! 一样，悬停不跳。

use iced::advanced::{layout, overlay, renderer, widget, Clipboard, Layout, Shell, Widget};
use iced::{mouse, Element, Event, Length, Point, Rectangle, Size, Vector};

/// 标题和 × 之间至少空这么多。
const TITLE_CLOSE_GAP: f32 = 6.0;

pub(super) fn title_beside_close<'a, Message: 'a>(
    title: impl Into<Element<'a, Message>>,
    close: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    Element::new(TitleBesideClose {
        children: [title.into(), close.into()],
    })
}

struct TitleBesideClose<'a, Message, Theme, Renderer> {
    /// 标题、×。
    children: [Element<'a, Message, Theme, Renderer>; 2],
}

impl<Message, Theme, Renderer> Widget<Message, Theme, Renderer>
    for TitleBesideClose<'_, Message, Theme, Renderer>
where
    Renderer: iced::advanced::Renderer,
{
    fn children(&self) -> Vec<widget::Tree> {
        self.children.iter().map(widget::Tree::new).collect()
    }

    fn diff(&self, tree: &mut widget::Tree) {
        tree.diff_children(&self.children);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut widget::Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let max = limits.max();
        let [title, close] = &mut self.children;
        let [title_tree, close_tree] = &mut tree.children[..] else {
            unreachable!("two children were diffed");
        };
        let close = close.as_widget_mut().layout(
            close_tree,
            renderer,
            &layout::Limits::new(Size::ZERO, max),
        );
        let title_room = (max.width - close.size().width - TITLE_CLOSE_GAP).max(0.0);
        let title = title.as_widget_mut().layout(
            title_tree,
            renderer,
            &layout::Limits::new(Size::ZERO, Size::new(title_room, max.height)),
        );

        let height = title.size().height.max(close.size().height);
        let size = limits.resolve(Length::Fill, Length::Shrink, Size::new(max.width, height));
        let centered = (size.width - title.size().width) / 2.0;
        let title_x = centered.clamp(0.0, (title_room - title.size().width).max(0.0));
        let title_y = (size.height - title.size().height) / 2.0;
        let close_position = Point::new(
            size.width - close.size().width,
            (size.height - close.size().height) / 2.0,
        );
        let title = title.move_to(Point::new(title_x, title_y));
        let close = close.move_to(close_position);
        layout::Node::with_children(size, vec![title, close])
    }

    fn operate(
        &mut self,
        tree: &mut widget::Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn widget::Operation,
    ) {
        operation.container(None, layout.bounds());
        operation.traverse(&mut |operation| {
            for ((child, child_tree), child_layout) in self
                .children
                .iter_mut()
                .zip(&mut tree.children)
                .zip(layout.children())
            {
                child
                    .as_widget_mut()
                    .operate(child_tree, child_layout, renderer, operation);
            }
        });
    }

    fn update(
        &mut self,
        tree: &mut widget::Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        for ((child, child_tree), child_layout) in self
            .children
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
        {
            child.as_widget_mut().update(
                child_tree,
                event,
                child_layout,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        }
    }

    fn mouse_interaction(
        &self,
        tree: &widget::Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.children
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
            .map(|((child, child_tree), child_layout)| {
                child.as_widget().mouse_interaction(
                    child_tree,
                    child_layout,
                    cursor,
                    viewport,
                    renderer,
                )
            })
            .max()
            .unwrap_or_default()
    }

    fn draw(
        &self,
        tree: &widget::Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        for ((child, child_tree), child_layout) in self
            .children
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
        {
            child.as_widget().draw(
                child_tree,
                renderer,
                theme,
                style,
                child_layout,
                cursor,
                viewport,
            );
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut widget::Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        overlay::from_children(
            &mut self.children,
            tree,
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

#[cfg(test)]
mod tests {
    use iced::widget::Space;

    use super::*;

    /// 标题想要 `title_width` 宽、× 18 宽，标签 `tab_width` 宽时标题和 × 的位置。
    fn placed(tab_width: f32, title_width: f32) -> (Rectangle, Rectangle) {
        let mut row: TitleBesideClose<'static, (), iced::Theme, ()> = TitleBesideClose {
            children: [
                Space::new()
                    .width(Length::Fixed(title_width))
                    .height(Length::Fixed(16.0))
                    .into(),
                Space::new()
                    .width(Length::Fixed(18.0))
                    .height(Length::Fixed(18.0))
                    .into(),
            ],
        };
        let mut tree = widget::Tree::new(&row as &dyn Widget<(), iced::Theme, ()>);
        let limits = layout::Limits::new(Size::ZERO, Size::new(tab_width, 26.0));
        let node = Widget::layout(&mut row, &mut tree, &(), &limits);
        (node.children()[0].bounds(), node.children()[1].bounds())
    }

    #[test]
    fn a_short_title_sits_in_the_middle_of_the_whole_tab() {
        let (title, close) = placed(200.0, 40.0);

        assert_eq!(title.x, 80.0);
        assert_eq!(close.x, 182.0);
    }

    #[test]
    fn a_long_title_moves_left_and_takes_the_room_up_to_the_close_button() {
        let (title, _) = placed(200.0, 160.0);
        assert_eq!(title.x, 200.0 - 18.0 - TITLE_CLOSE_GAP - 160.0);

        let (title, _) = placed(90.0, 160.0);
        assert_eq!((title.x, title.width), (0.0, 90.0 - 18.0 - TITLE_CLOSE_GAP));
    }
}
