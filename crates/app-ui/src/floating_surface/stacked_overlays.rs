//! 叠在一起的浮层：按放进来的顺序画（后放的在上面），事件从最上面那层往下给。
//!
//! iced 的 `overlay::Group` 从第一个给起：下面一层吃掉了事件，上面那层的控件看到的就是「已经被
//! 接住」的事件，按钮、拖动都不动作。编辑工具栏时垫在面板下面的淡罩就这样吃掉了面板上的每次
//! 按下（2026-12-07）。叠着的控件本来就是上面的先收（`Stack` 也是），浮层照这个来。

use iced::advanced::{layout, overlay, renderer, widget, Clipboard, Layout, Shell};
use iced::{mouse, Event, Size};

pub(super) struct StackedOverlays<'a, Message, Theme, Renderer> {
    /// 从下往上。
    layers: Vec<overlay::Element<'a, Message, Theme, Renderer>>,
}

impl<'a, Message, Theme, Renderer> StackedOverlays<'a, Message, Theme, Renderer>
where
    Message: 'a,
    Theme: 'a,
    Renderer: iced::advanced::Renderer + 'a,
{
    pub(super) fn new(layers: Vec<overlay::Element<'a, Message, Theme, Renderer>>) -> Self {
        Self { layers }
    }

    pub(super) fn overlay(self) -> overlay::Element<'a, Message, Theme, Renderer> {
        overlay::Element::new(Box::new(self))
    }
}

impl<Message, Theme, Renderer> overlay::Overlay<Message, Theme, Renderer>
    for StackedOverlays<'_, Message, Theme, Renderer>
where
    Renderer: iced::advanced::Renderer,
{
    fn layout(&mut self, renderer: &Renderer, bounds: Size) -> layout::Node {
        layout::Node::with_children(
            bounds,
            self.layers
                .iter_mut()
                .map(|layer| layer.as_overlay_mut().layout(renderer, bounds))
                .collect(),
        )
    }

    /// 最上面一层先收；哪一层接住了，下面的就不再收。
    fn update(
        &mut self,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
    ) {
        let layouts: Vec<Layout<'_>> = layout.children().collect();
        for (layer, layout) in self.layers.iter_mut().zip(layouts).rev() {
            layer
                .as_overlay_mut()
                .update(event, layout, cursor, renderer, clipboard, shell);
            if shell.is_event_captured() {
                return;
            }
        }
    }

    fn draw(
        &self,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
    ) {
        for (layer, layout) in self.layers.iter().zip(layout.children()) {
            layer
                .as_overlay()
                .draw(renderer, theme, style, layout, cursor);
        }
    }

    /// 光标样式也听最上面那层的：它有自己的样式就用它的。
    fn mouse_interaction(
        &self,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let layouts: Vec<Layout<'_>> = layout.children().collect();
        self.layers
            .iter()
            .zip(layouts)
            .rev()
            .map(|(layer, layout)| {
                layer
                    .as_overlay()
                    .mouse_interaction(layout, cursor, renderer)
            })
            .find(|interaction| *interaction != mouse::Interaction::None)
            .unwrap_or_default()
    }

    fn operate(
        &mut self,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn widget::Operation,
    ) {
        operation.traverse(&mut |operation| {
            for (layer, layout) in self.layers.iter_mut().zip(layout.children()) {
                layer.as_overlay_mut().operate(layout, renderer, operation);
            }
        });
    }

    /// 各层自己再弹出来的东西（面板里的悬停提示）照 iced 的分组叠在最上面。
    fn overlay<'b>(
        &'b mut self,
        layout: Layout<'b>,
        renderer: &Renderer,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let nested: Vec<_> = self
            .layers
            .iter_mut()
            .zip(layout.children())
            .filter_map(|(layer, layout)| layer.as_overlay_mut().overlay(layout, renderer))
            .collect();
        (!nested.is_empty()).then(|| overlay::Group::with_children(nested).overlay())
    }
}
