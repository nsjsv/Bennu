//! 视频进度条外面包一层：指针在进度条上（含拖动中）时，在进度条上方、指针正上方浮出那一刻的
//! 缩略图和时间。
//!
//! 指针位置记在部件自己的状态里，移动只请求重画、不发消息：高回报率鼠标每动一下都发消息，
//! 所有窗口都要重建界面。只有指针进来、缩略图还没开始做的时候发一条「要缩略图」。
//! 浮层自己画（底、图、字）而不是摆一组控件：里面的图和时间跟着指针变，控件要在生成界面时定好。

use std::time::Duration;

use bennu_localization::format_duration;
use iced::advanced::image::{self as advanced_image, Image};
use iced::advanced::layout::{self, Layout};
use iced::advanced::text::{self, Paragraph as _};
use iced::advanced::widget::{tree, Operation, Tree, Widget};
use iced::advanced::{mouse, overlay, renderer, Clipboard, Shell};
use iced::widget::image;
use iced::{Border, Color, Element, Event, Length, Pixels, Point, Rectangle, Size, Theme, Vector};

use crate::preview::VideoPreviewPlayback;
use crate::preview_message::PreviewMessage;
use crate::video_preview::StoryboardPictures;

/// 气泡下沿离进度条上沿。
const BUBBLE_GAP: f32 = 10.0;
const BUBBLE_PADDING: f32 = 4.0;
const BUBBLE_RADIUS: f32 = 8.0;
const PICTURE_RADIUS: f32 = 5.0;
const TIME_SIZE: f32 = 12.0;
/// 图下面放时间的那一条有多高。
const TIME_STRIP_HEIGHT: f32 = 20.0;
/// 只有时间时左右留的空。
const TIME_ONLY_PADDING_X: f32 = 8.0;
/// 气泡离窗口边至少这么远。
const WINDOW_MARGIN: f32 = 6.0;
/// 和画面上的信息层同一种底：盖在画面上，不跟主题，明暗画面上都看得清。
const BACKGROUND_ALPHA: f32 = 0.68;

/// 视频进度条要浮出的东西。时长未知时没有（不知道指针那里是几秒）。
pub(crate) struct ScrubPreview {
    duration: Duration,
    /// 还没开始做时是 None：指针进来时要一份。
    pictures: Option<StoryboardPictures>,
}

impl ScrubPreview {
    pub(crate) fn for_video(
        playback: Option<&VideoPreviewPlayback>,
        duration: Option<Duration>,
    ) -> Option<Self> {
        Some(Self {
            duration: duration.filter(|duration| !duration.is_zero())?,
            pictures: playback
                .and_then(|playback| playback.storyboard.as_ref())
                .map(|storyboard| storyboard.pictures().clone()),
        })
    }
}

/// 画气泡要的渲染能力：底、图、字。
pub(crate) trait BubbleRenderer:
    text::Renderer + advanced_image::Renderer<Handle = image::Handle>
{
}

impl<Renderer> BubbleRenderer for Renderer where
    Renderer: text::Renderer + advanced_image::Renderer<Handle = image::Handle>
{
}

/// `slider` 的取值范围必须是 0 到 `preview` 的时长（秒）：气泡按同样的比例把指针换成时间。
pub(crate) fn scrub_preview<'a, Message, Renderer>(
    slider: impl Into<Element<'a, Message, Theme, Renderer>>,
    preview: Option<ScrubPreview>,
) -> Element<'a, Message, Theme, Renderer>
where
    Message: 'a + Clone + From<PreviewMessage>,
    Renderer: BubbleRenderer + 'a,
{
    match preview {
        Some(preview) => Element::new(Scrub {
            slider: slider.into(),
            preview,
        }),
        None => slider.into(),
    }
}

struct Scrub<'a, Message, Renderer> {
    slider: Element<'a, Message, Theme, Renderer>,
    preview: ScrubPreview,
}

#[derive(Debug, Default)]
struct ScrubState {
    /// 指针在进度条的哪儿（0 到 1）；不在上面、也没在拖时是 None。
    pointer: Option<f32>,
    /// 在进度条上按下了还没松：指针移出进度条也还跟着。
    dragging: bool,
}

impl<Message, Renderer> Widget<Message, Theme, Renderer> for Scrub<'_, Message, Renderer>
where
    Message: Clone + From<PreviewMessage>,
    Renderer: BubbleRenderer,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<ScrubState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(ScrubState::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.slider)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.slider));
    }

    fn size(&self) -> Size<Length> {
        self.slider.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.slider.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.slider
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.slider
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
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
        self.slider.as_widget_mut().update(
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
        let state = tree.state.downcast_mut::<ScrubState>();
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                if cursor.is_over(bounds) =>
            {
                state.dragging = true;
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                state.dragging = false;
            }
            _ => {}
        }
        let pointer = pointer_share(cursor, bounds, state.dragging);
        if pointer == state.pointer {
            return;
        }
        let entered = state.pointer.is_none();
        state.pointer = pointer;
        shell.request_redraw();
        if entered && self.preview.pictures.is_none() {
            shell.publish(Message::from(PreviewMessage::VideoStoryboardWanted));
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
        self.slider.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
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
        self.slider.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        _renderer: &Renderer,
        _viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let share = tree.state.downcast_ref::<ScrubState>().pointer?;
        let bounds = layout.bounds() + translation;
        let time = self.preview.duration.mul_f32(share);
        let picture =
            self.preview.pictures.as_ref().and_then(|pictures| {
                Some((pictures.picture_at(time)?.clone(), pictures.cell_size))
            });
        Some(overlay::Element::new(Box::new(Bubble {
            anchor: Point::new(bounds.x + bounds.width * share, bounds.y),
            time,
            picture,
        })))
    }
}

/// 指针在进度条上的哪儿，和滑块一样按整条宽度换算；拖动中移出进度条也算（夹在两头）。
fn pointer_share(cursor: mouse::Cursor, bounds: Rectangle, dragging: bool) -> Option<f32> {
    let position = cursor.position()?;
    if !dragging && !bounds.contains(position) {
        return None;
    }
    Some(((position.x - bounds.x) / bounds.width.max(1.0)).clamp(0.0, 1.0))
}

/// 浮在进度条上方的那一块。不接指针（`mouse_interaction` 是默认的 None），下面的滑块照常拖。
struct Bubble {
    /// 指针正上方、进度条上沿那一点（窗口坐标）。
    anchor: Point,
    time: Duration,
    /// 那一刻的缩略图和画多大；还没有做好的就只显示时间。
    picture: Option<(image::Handle, Size)>,
}

impl<Message, Renderer> overlay::Overlay<Message, Theme, Renderer> for Bubble
where
    Renderer: BubbleRenderer,
{
    /// 占满整个窗口、位置在画的时候按指针算：指针每动一下都不用重新排版。
    fn layout(&mut self, _renderer: &Renderer, bounds: Size) -> layout::Node {
        layout::Node::new(bounds)
    }

    fn draw(
        &self,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
    ) {
        let window = layout.bounds();
        let label = format_duration(self.time);
        let font = renderer.default_font();
        let label_size = Renderer::Paragraph::with_text(text::Text {
            content: label.as_str(),
            bounds: Size::INFINITE,
            size: Pixels(TIME_SIZE),
            line_height: text::LineHeight::default(),
            font,
            align_x: text::Alignment::Default,
            align_y: iced::alignment::Vertical::Top,
            shaping: text::Shaping::Basic,
            wrapping: text::Wrapping::None,
        })
        .min_bounds();
        let size = match &self.picture {
            Some((_, cell)) => Size::new(
                cell.width + BUBBLE_PADDING * 2.0,
                cell.height + BUBBLE_PADDING + TIME_STRIP_HEIGHT,
            ),
            None => Size::new(
                label_size.width + TIME_ONLY_PADDING_X * 2.0,
                TIME_STRIP_HEIGHT,
            ),
        };
        let bubble = Rectangle::new(bubble_origin(self.anchor, size, window), size);
        renderer.fill_quad(
            renderer::Quad {
                bounds: bubble,
                border: Border::default().rounded(BUBBLE_RADIUS),
                ..renderer::Quad::default()
            },
            Color::from_rgba(0.0, 0.0, 0.0, BACKGROUND_ALPHA),
        );
        if let Some((picture, cell)) = &self.picture {
            let mut image = Image::new(picture.clone());
            image.border_radius = PICTURE_RADIUS.into();
            renderer.draw_image(
                image,
                Rectangle::new(
                    Point::new(bubble.x + BUBBLE_PADDING, bubble.y + BUBBLE_PADDING),
                    *cell,
                ),
                bubble,
            );
        }
        let strip = Rectangle::new(
            Point::new(bubble.x, bubble.y + bubble.height - TIME_STRIP_HEIGHT),
            Size::new(bubble.width, TIME_STRIP_HEIGHT),
        );
        renderer.fill_text(
            text::Text {
                content: label,
                bounds: strip.size(),
                size: Pixels(TIME_SIZE),
                line_height: text::LineHeight::default(),
                font,
                align_x: text::Alignment::Center,
                align_y: iced::alignment::Vertical::Center,
                shaping: text::Shaping::Basic,
                wrapping: text::Wrapping::None,
            },
            strip.center(),
            Color::WHITE,
            bubble,
        );
    }
}

/// 居中在指针正上方，左右不出窗口；上面放不下时贴着窗口上沿。
fn bubble_origin(anchor: Point, size: Size, window: Rectangle) -> Point {
    let right = window.x + window.width - WINDOW_MARGIN - size.width;
    let x = (anchor.x - size.width / 2.0)
        .min(right)
        .max(window.x + WINDOW_MARGIN);
    let y = (anchor.y - BUBBLE_GAP - size.height).max(window.y + WINDOW_MARGIN);
    Point::new(x, y)
}

#[cfg(test)]
#[path = "scrub_preview_tests.rs"]
mod tests;
