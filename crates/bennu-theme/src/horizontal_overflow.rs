//! 内容比视口宽时横向滚动。iced 的滚动区给内容的宽度上限是无穷大，`Row`、`Column` 在那里把填满
//! 宽度的子元素排成 0 宽，内容也不知道该铺满视口还是超出去；所以由滚动区外面的
//! [`overflow_viewport`] 量出视口宽度，定下内容宽度 = max(视口宽, 内容最窄能排多宽)，滚动区里面的
//! [`overflow_content`] 按这个宽度排。两者同属一次布局，外面的先排，写进共用的
//! [`HorizontalOverflow`] 再排里面。列表（每列不窄于最小宽度）和标签条（每个标签不窄于最小宽度）
//! 都这样：窄了不挤，滚动去看。

use std::cell::Cell;
use std::rc::Rc;

use iced::advanced::{layout, overlay, renderer, widget, Clipboard, Layout, Shell, Widget};
use iced::{mouse, Element, Event, Length, Rectangle, Size, Vector};

/// 内容最窄能排多宽（各列、各标签都按最小宽度排时）。量字的要用 renderer。
pub trait NaturalWidth<Renderer> {
    fn natural_width(&self, renderer: &Renderer) -> f32;
}

/// 不用量字、在 view 里就算得出的。
impl<Renderer> NaturalWidth<Renderer> for f32 {
    fn natural_width(&self, _renderer: &Renderer) -> f32 {
        *self
    }
}

/// 列表的列宽规则这类按窗格每次 view 建一份、表头各行也要用的，经 `Rc` 共用。
impl<Renderer, Natural: NaturalWidth<Renderer>> NaturalWidth<Renderer> for Rc<Natural> {
    fn natural_width(&self, renderer: &Renderer) -> f32 {
        Natural::natural_width(self, renderer)
    }
}

/// 一次布局里视口和内容共用的宽度。
pub struct HorizontalOverflow<Natural> {
    natural: Natural,
    /// [`overflow_viewport`] 量出视口宽度后写，[`overflow_content`] 读。
    content_width: Cell<f32>,
}

impl<Natural> HorizontalOverflow<Natural> {
    pub fn new(natural: Natural) -> Rc<Self> {
        Rc::new(Self {
            natural,
            content_width: Cell::new(0.0),
        })
    }
}

/// 包住横向滚动区（滚动区外面）：量视口宽度，定下这次内容排多宽。
pub fn overflow_viewport<'a, Message: 'a, Natural>(
    overflow: Rc<HorizontalOverflow<Natural>>,
    scroll: impl Into<Element<'a, Message>>,
) -> Element<'a, Message>
where
    Natural: NaturalWidth<iced::Renderer> + 'a,
{
    Element::new(WidthStage {
        overflow,
        child: scroll.into(),
        stage: Stage::Viewport,
    })
}

/// 包住滚动区里的内容：按 [`overflow_viewport`] 定下的宽度排。
pub fn overflow_content<'a, Message: 'a, Natural>(
    overflow: Rc<HorizontalOverflow<Natural>>,
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message>
where
    Natural: NaturalWidth<iced::Renderer> + 'a,
{
    Element::new(WidthStage {
        overflow,
        child: content.into(),
        stage: Stage::Content,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Viewport,
    Content,
}

struct WidthStage<'a, Message, Theme, Renderer, Natural> {
    overflow: Rc<HorizontalOverflow<Natural>>,
    child: Element<'a, Message, Theme, Renderer>,
    stage: Stage,
}

impl<Message, Theme, Renderer, Natural> Widget<Message, Theme, Renderer>
    for WidthStage<'_, Message, Theme, Renderer, Natural>
where
    Renderer: iced::advanced::Renderer,
    Natural: NaturalWidth<Renderer>,
{
    fn children(&self) -> Vec<widget::Tree> {
        vec![widget::Tree::new(&self.child)]
    }

    fn diff(&self, tree: &mut widget::Tree) {
        tree.diff_children(std::slice::from_ref(&self.child));
    }

    fn size(&self) -> Size<Length> {
        match self.stage {
            Stage::Viewport => self.child.as_widget().size(),
            Stage::Content => Size::new(Length::Shrink, self.child.as_widget().size().height),
        }
    }

    fn layout(
        &mut self,
        tree: &mut widget::Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let child_limits = match self.stage {
            Stage::Viewport => {
                let viewport = limits.max().width;
                let natural = self.overflow.natural.natural_width(renderer);
                self.overflow.content_width.set(viewport.max(natural));
                *limits
            }
            Stage::Content => {
                let width = self.overflow.content_width.get();
                layout::Limits::with_compression(
                    Size::new(width, limits.min().height),
                    Size::new(width, limits.max().height),
                    Size::new(false, limits.compression().height),
                )
            }
        };
        let child =
            self.child
                .as_widget_mut()
                .layout(&mut tree.children[0], renderer, &child_limits);
        layout::Node::with_children(child.size(), vec![child])
    }

    fn operate(
        &mut self,
        tree: &mut widget::Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn widget::Operation,
    ) {
        self.child.as_widget_mut().operate(
            &mut tree.children[0],
            child_layout(layout),
            renderer,
            operation,
        );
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
        self.child.as_widget_mut().update(
            &mut tree.children[0],
            event,
            child_layout(layout),
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &widget::Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.child.as_widget().mouse_interaction(
            &tree.children[0],
            child_layout(layout),
            cursor,
            viewport,
            renderer,
        )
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
        self.child.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            child_layout(layout),
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut widget::Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.child.as_widget_mut().overlay(
            &mut tree.children[0],
            child_layout(layout),
            renderer,
            viewport,
            translation,
        )
    }
}

fn child_layout(layout: Layout<'_>) -> Layout<'_> {
    layout
        .children()
        .next()
        .expect("a width stage has one child")
}

#[cfg(test)]
mod tests {
    use iced::widget::Space;

    use super::*;

    /// 视口包着内容；测试里省掉中间的滚动区。
    fn content_width_in(viewport: f32, natural: f32) -> f32 {
        let overflow = HorizontalOverflow::new(natural);
        let content: WidthStage<'static, (), iced::Theme, (), f32> = WidthStage {
            overflow: overflow.clone(),
            child: Space::new().width(Length::Fill).into(),
            stage: Stage::Content,
        };
        let mut stages: WidthStage<'static, (), iced::Theme, (), f32> = WidthStage {
            overflow,
            child: Element::new(content),
            stage: Stage::Viewport,
        };
        let mut tree = widget::Tree::new(&stages as &dyn Widget<(), iced::Theme, ()>);
        let limits = layout::Limits::new(Size::ZERO, Size::new(viewport, 500.0));
        let node = Widget::layout(&mut stages, &mut tree, &(), &limits);
        node.children()[0].size().width
    }

    #[test]
    fn content_is_as_wide_as_the_viewport_or_as_narrow_as_it_can_be() {
        assert_eq!(content_width_in(900.0, 514.0), 900.0);
        assert_eq!(content_width_in(300.0, 514.0), 514.0);
    }
}
