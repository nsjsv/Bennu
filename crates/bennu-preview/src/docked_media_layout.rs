//! 侧边面板音视频的版式：画面（或封面）在上，名字、进度、按钮在下，整块在格子里垂直居中。
//! 下面那块多高跟字号、文件名折几行走，事先估不准；估少了会把播放键挤出格子（停靠区的格子
//! 裁边）。所以先排下面那块，剩下的高度再给画面按比例适应，太矮就不画画面。

use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree, Widget};
use iced::advanced::{mouse, overlay, renderer, Clipboard, Shell};
use iced::{Element, Event, Length, Point, Rectangle, Size, Vector};

/// 画面和下面那块之间的空隙。
const MEDIA_GAP: f32 = 16.0;
/// 画面矮于这个就不画，地方全给控件。
const MEDIA_MIN_HEIGHT: f32 = 48.0;

/// `largest_media`：画面最大能多大，也定了它的宽高比。画面控件要铺满给它的大小。
pub(crate) fn docked_media_stack<'a, Message, Theme, Renderer>(
    media: impl Into<Element<'a, Message, Theme, Renderer>>,
    largest_media: Size,
    below: impl Into<Element<'a, Message, Theme, Renderer>>,
) -> Element<'a, Message, Theme, Renderer>
where
    Message: 'a,
    Theme: 'a,
    Renderer: iced::advanced::Renderer + 'a,
{
    Element::new(DockedMediaStack {
        children: [media.into(), below.into()],
        largest_media,
    })
}

/// 画面在 `room` 里按比例能放多大（不超过 `largest`）；矮于下限就是零，不画。
fn fitted_media_size(largest: Size, room: Size) -> Size {
    if largest.width <= 0.0 || largest.height <= 0.0 {
        return Size::ZERO;
    }
    let scale = (room.width / largest.width)
        .min(room.height / largest.height)
        .min(1.0);
    let fitted = Size::new(largest.width * scale, largest.height * scale);
    if fitted.height < MEDIA_MIN_HEIGHT {
        Size::ZERO
    } else {
        fitted
    }
}

struct DockedMediaStack<'a, Message, Theme, Renderer> {
    /// 画面、下面那块。
    children: [Element<'a, Message, Theme, Renderer>; 2],
    largest_media: Size,
}

impl<Message, Theme, Renderer> Widget<Message, Theme, Renderer>
    for DockedMediaStack<'_, Message, Theme, Renderer>
where
    Renderer: iced::advanced::Renderer,
{
    fn children(&self) -> Vec<Tree> {
        self.children.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.children);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let area = limits.max();
        let [media, below] = &mut self.children;
        let below = below.as_widget_mut().layout(
            &mut tree.children[1],
            renderer,
            &layout::Limits::new(Size::ZERO, area),
        );
        let below_size = below.size();
        let room = Size::new(
            area.width,
            (area.height - below_size.height - MEDIA_GAP).max(0.0),
        );
        let media_size = fitted_media_size(self.largest_media, room);
        let media = media.as_widget_mut().layout(
            &mut tree.children[0],
            renderer,
            &layout::Limits::new(media_size, media_size),
        );
        let gap = if media_size.height > 0.0 {
            MEDIA_GAP
        } else {
            0.0
        };
        let top = ((area.height - media_size.height - gap - below_size.height) / 2.0).max(0.0);
        layout::Node::with_children(
            area,
            vec![
                media.move_to(Point::new((area.width - media_size.width) / 2.0, top)),
                below.move_to(Point::new(
                    (area.width - below_size.width) / 2.0,
                    top + media_size.height + gap,
                )),
            ],
        )
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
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
        tree: &Tree,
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
        tree: &Tree,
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
        tree: &'b mut Tree,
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
    use iced::advanced::layout::Limits;
    use iced::advanced::widget::Tree;
    use iced::widget::Space;
    use iced::{Element, Length, Rectangle, Size, Theme};

    use super::*;

    /// 在 `area` 里排一个 16:9（最大 1920×1080）的画面和一块 `below_height` 高的控件，
    /// 返回画面和控件的位置。
    fn arrange(area: Size, below_height: f32) -> (Rectangle, Rectangle) {
        let media = Space::new().width(Length::Fill).height(Length::Fill);
        let below = Space::new()
            .width(Length::Fill)
            .height(Length::Fixed(below_height));
        let mut stack: Element<'static, (), Theme, ()> =
            docked_media_stack(media, Size::new(1920.0, 1080.0), below);
        let mut tree = Tree::new(&stack);
        let node = stack
            .as_widget_mut()
            .layout(&mut tree, &(), &Limits::new(Size::ZERO, area));
        let children = node.children();
        (children[0].bounds(), children[1].bounds())
    }

    #[test]
    fn the_picture_takes_the_width_and_the_block_is_centred() {
        let (media, below) = arrange(Size::new(320.0, 600.0), 100.0);
        assert_eq!(media.size(), Size::new(320.0, 180.0));
        // 画面 180 + 空隙 16 + 控件 100 = 296，上下各留 152。
        assert_eq!(media.y, 152.0);
        assert_eq!(below.y, 152.0 + 180.0 + MEDIA_GAP);
        assert_eq!(below.width, 320.0);
    }

    #[test]
    fn a_short_cell_shrinks_the_picture_and_keeps_the_controls_inside() {
        let (media, below) = arrange(Size::new(320.0, 200.0), 100.0);
        // 只剩 84 高：画面按比例缩到 149.3×84、水平居中，整块正好填满。
        assert!((media.height - 84.0).abs() < 0.01);
        assert!((media.width - 84.0 * 16.0 / 9.0).abs() < 0.01);
        assert!((media.x - (320.0 - media.width) / 2.0).abs() < 0.01);
        assert!((below.y + below.height - 200.0).abs() < 0.01);
    }

    #[test]
    fn no_picture_when_too_little_room_is_left() {
        let (media, below) = arrange(Size::new(320.0, 150.0), 100.0);
        assert_eq!(media.size(), Size::ZERO);
        // 没有画面也没有空隙，控件居中。
        assert_eq!(below.y, 25.0);
    }

    #[test]
    fn a_small_picture_is_not_blown_up() {
        assert_eq!(
            fitted_media_size(Size::new(200.0, 200.0), Size::new(320.0, 600.0)),
            Size::new(200.0, 200.0)
        );
        assert_eq!(
            fitted_media_size(Size::ZERO, Size::new(320.0, 600.0)),
            Size::ZERO
        );
    }
}
