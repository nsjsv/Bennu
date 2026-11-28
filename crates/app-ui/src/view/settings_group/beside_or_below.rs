//! 标题旁边放一个缩不了的控件（分段按钮、窗口按钮那一串）：标题在控件旁边放得下一行时，
//! 控件靠右、和标题并排；放不下（窄窗口、长英文）就把控件挪到标题和附注下面。
//!
//! 下拉框、输入框能跟着行变窄，按比例分宽度就够了（见 `with_value_slot`）；分段按钮缩不了，
//! 按比例分或写死宽度，窗口一窄标题就被挤成一字一行。哪种排法要看量出来的文字宽，
//! 所以只能在排版时决定，视图里拿不到。

use iced::advanced::{layout, mouse, overlay, renderer, widget, Clipboard, Layout, Shell, Widget};
use iced::{Element, Event, Length, Point, Rectangle, Size, Vector};

use super::rows::{LABEL_SPACING, ROW_CONTENT_SPACING};

/// 控件挪到下面时与附注之间的距离。
const BELOW_SPACING: f32 = 8.0;

/// `title` 要按自身宽度（Shrink）给出，宽度就是“放一行要多宽”；`note` 排在标题下面。
pub(super) fn beside_or_below<'a, Message, Theme, Renderer>(
    title: impl Into<Element<'a, Message, Theme, Renderer>>,
    note: Option<Element<'a, Message, Theme, Renderer>>,
    control: impl Into<Element<'a, Message, Theme, Renderer>>,
) -> Element<'a, Message, Theme, Renderer>
where
    Message: 'a,
    Theme: 'a,
    Renderer: iced::advanced::Renderer + 'a,
{
    let mut children = vec![title.into(), control.into()];
    children.extend(note);
    Element::new(BesideOrBelow { children })
}

/// 子元素固定顺序：标题、控件、（附注）。
struct BesideOrBelow<'a, Message, Theme, Renderer> {
    children: Vec<Element<'a, Message, Theme, Renderer>>,
}

/// 并排时标题列至少占这一行的比例：附注在标题列里折行，列太窄就成了一长条。
const MIN_TITLE_SHARE: f32 = 0.4;

/// 并排还是上下：控件右边放下后，剩给标题的宽度既要放得下标题一行，也不能窄过行宽的四成。
fn fits_beside(available: f32, title_width: f32, control_width: f32) -> bool {
    let title_column = available - ROW_CONTENT_SPACING - control_width;
    title_column >= title_width && title_column >= available * MIN_TITLE_SHARE
}

impl<Message, Theme, Renderer> Widget<Message, Theme, Renderer>
    for BesideOrBelow<'_, Message, Theme, Renderer>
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
        let available = limits.max().width;
        let within = |width: f32| layout::Limits::new(Size::ZERO, Size::new(width, f32::INFINITY));
        let [title, control, note @ ..] = self.children.as_mut_slice() else {
            unreachable!("title and control are always present");
        };
        let [title_tree, control_tree, note_tree @ ..] = tree.children.as_mut_slice() else {
            unreachable!("the tree mirrors the children");
        };

        let control_node =
            control
                .as_widget_mut()
                .layout(control_tree, renderer, &within(available));
        let control_size = control_node.size();
        let title_width = title
            .as_widget_mut()
            .layout(title_tree, renderer, &within(f32::INFINITY))
            .size()
            .width;
        let beside = fits_beside(available, title_width, control_size.width);
        let labels_width = if beside {
            available - ROW_CONTENT_SPACING - control_size.width
        } else {
            available
        };

        let title_node = title
            .as_widget_mut()
            .layout(title_tree, renderer, &within(labels_width));
        let mut labels_height = title_node.size().height;
        let note_node = note
            .first_mut()
            .zip(note_tree.first_mut())
            .map(|(note, tree)| {
                let node = note
                    .as_widget_mut()
                    .layout(tree, renderer, &within(labels_width))
                    .move_to(Point::new(0.0, labels_height + LABEL_SPACING));
                labels_height += LABEL_SPACING + node.size().height;
                node
            });

        let (height, labels_top, control_position) = if beside {
            let height = labels_height.max(control_size.height);
            (
                height,
                (height - labels_height) / 2.0,
                Point::new(
                    available - control_size.width,
                    (height - control_size.height) / 2.0,
                ),
            )
        } else {
            let control_top = labels_height + BELOW_SPACING;
            (
                control_top + control_size.height,
                0.0,
                Point::new(0.0, control_top),
            )
        };

        let mut nodes = vec![
            title_node.move_to(Point::new(0.0, labels_top)),
            control_node.move_to(control_position),
        ];
        nodes.extend(note_node.map(|node| {
            let top = node.bounds().y + labels_top;
            node.move_to(Point::new(0.0, top))
        }));
        layout::Node::with_children(Size::new(available, height), nodes)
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
            for ((child, state), layout) in self
                .children
                .iter_mut()
                .zip(&mut tree.children)
                .zip(layout.children())
            {
                child
                    .as_widget_mut()
                    .operate(state, layout, renderer, operation);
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
        for ((child, state), layout) in self
            .children
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
        {
            child.as_widget_mut().update(
                state, event, layout, cursor, renderer, clipboard, shell, viewport,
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
            .map(|((child, state), layout)| {
                child
                    .as_widget()
                    .mouse_interaction(state, layout, cursor, viewport, renderer)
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
        for ((child, state), layout) in self
            .children
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
        {
            child
                .as_widget()
                .draw(state, renderer, theme, style, layout, cursor, viewport);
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
    use super::fits_beside;

    #[test]
    fn a_title_that_fits_on_one_line_keeps_the_control_beside_it() {
        assert!(fits_beside(484.0, 120.0, 250.0));
    }

    #[test]
    fn a_title_squeezed_by_the_control_moves_the_control_below() {
        assert!(!fits_beside(300.0, 120.0, 250.0));
    }

    /// 短标题放得下，但标题列只剩一小条：附注会折成一长条，控件照样挪到下面。
    #[test]
    fn a_short_title_still_needs_a_reasonable_column_for_its_note() {
        assert!(!fits_beside(252.0, 40.0, 160.0));
    }
}
