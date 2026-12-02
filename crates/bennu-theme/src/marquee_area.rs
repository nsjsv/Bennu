//! 框选区：包在一个滚动区外面。在空白处（里面的控件没接这次按下）按下左键开始，之后的拖动、松开都报给
//! 应用，坐标相对这块区域的左上角（指针拖出区域也照报，框可以往外拉）；应用算好的框（同一坐标）画在
//! 内容上面、裁在区域里。命中哪些条目由应用按自己的几何算，这里不量控件。

use iced::advanced::{layout, overlay, renderer, widget, Clipboard, Layout, Shell, Widget};
use iced::widget::container;
use iced::{mouse, Element, Event, Length, Point, Rectangle, Size, Theme, Vector};

use crate::styles::selection_marquee_style;

/// `rectangle`：现在要画的框（区域坐标），没在框选时是 `None`。
pub fn marquee_area<'a, Message: Clone + 'a>(
    content: impl Into<Element<'a, Message>>,
    rectangle: Option<Rectangle>,
    on_press: impl Fn(Point) -> Message + 'a,
    on_drag: impl Fn(Point) -> Message + 'a,
    on_release: Message,
) -> Element<'a, Message> {
    Element::new(MarqueeArea {
        content: content.into(),
        rectangle,
        on_press: Box::new(on_press),
        on_drag: Box::new(on_drag),
        on_release,
    })
}

struct MarqueeArea<'a, Message> {
    content: Element<'a, Message>,
    rectangle: Option<Rectangle>,
    on_press: Box<dyn Fn(Point) -> Message + 'a>,
    on_drag: Box<dyn Fn(Point) -> Message + 'a>,
    on_release: Message,
}

/// 按下后到松开前：拖动要报。
#[derive(Default)]
struct DragState {
    dragging: bool,
}

impl<'a, Message: Clone + 'a> Widget<Message, Theme, iced::Renderer> for MarqueeArea<'a, Message> {
    fn tag(&self) -> widget::tree::Tag {
        widget::tree::Tag::of::<DragState>()
    }

    fn state(&self) -> widget::tree::State {
        widget::tree::State::new(DragState::default())
    }

    fn children(&self) -> Vec<widget::Tree> {
        vec![widget::Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut widget::Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut widget::Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut widget::Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn widget::Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut widget::Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        let bounds = layout.bounds();
        let origin = Vector::new(bounds.x, bounds.y);
        let state = tree.state.downcast_mut::<DragState>();
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if shell.is_event_captured() {
                    return;
                }
                if let Some(position) = cursor.position_over(bounds) {
                    state.dragging = true;
                    shell.publish((self.on_press)(position - origin));
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) if state.dragging => {
                shell.publish((self.on_drag)(*position - origin));
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) if state.dragging => {
                state.dragging = false;
                shell.publish(self.on_release.clone());
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &widget::Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &widget::Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
        let Some(rectangle) = self.rectangle else {
            return;
        };
        let bounds = layout.bounds();
        let Some(clip) = bounds.intersection(viewport) else {
            return;
        };
        let rectangle = rectangle + Vector::new(bounds.x, bounds.y);
        if rectangle.intersection(&clip).is_none() {
            return;
        }
        use iced::advanced::Renderer as _;
        renderer.with_layer(clip, |renderer| {
            container::draw_background(renderer, &selection_marquee_style(theme), rectangle);
        });
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut widget::Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}
