//! 预览内容的出场：换文件时不闪「加载中」。加载得快（半秒内）就一直空着，内容到了从底色
//! 淡入；半秒还没好才淡入「加载中」。
//!
//! 动画只是画法，归部件树自己记（像滚动条的展开），不进预览状态机：内容到场的入口有十几处
//! （各类型的加载、缩略图、原图、动图、出错……），在每处记时刻就得处处记得。这里只看视图
//! 给的这一帧是在等还是有内容，自己察觉两者的切换。罩子用预览底色（`app_content_style`，
//! 窗口和侧边面板一样）从不透明淡到透明，等效于内容本身淡入；iced 没有给整块子树设透明度的
//! 办法，罩子在新的一层上，盖得住图片和视频画面。

use iced::advanced::renderer::{self, Renderer as _};
use iced::advanced::widget::{tree, Operation, Tree};
use iced::advanced::{layout, overlay, Clipboard, Layout, Shell, Widget};
use iced::time::{Duration, Instant};
use iced::window::RedrawRequest;
use iced::{mouse, window, Element, Event, Length, Rectangle, Size, Vector};

use bennu_theme::animation::{ease_out_cubic, elapsed_fraction_at, FRAME_INTERVAL_60HZ};
use bennu_theme::ui_colors;

use crate::preview::{ImageView, PreviewState};

/// 加载多久还没好才显出「加载中」：短于它的加载一律空着等，换文件就不闪字了。等尺寸才开的
/// 独立窗口到这时也先开出来（`preview_window_deadline_command`）。
pub(crate) const LOADING_HINT_DELAY: Duration = Duration::from_millis(500);
/// 淡入时长：要看得出是淡进来的；连按方向键翻文件时每个都要淡一次，再长画面就总是半透明的。
const FADE_IN_DURATION: Duration = Duration::from_millis(250);

/// 预览区这一帧画的是什么。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RevealPhase {
    /// 内容还没到，画的是「加载中」。
    Waiting,
    /// 内容本身，或者等着下一张时垫着的上一张图、出错说明、下载进度。
    Content,
}

impl RevealPhase {
    /// 只有还在加载、又没有上一张图垫着时是在等；垫着上一张图时下一张到了直接换（不淡），
    /// 看着就是一张接一张。
    pub(crate) fn of(preview: &PreviewState, image_view: &ImageView<'_>) -> Self {
        match (preview, image_view.loading_backdrop) {
            (PreviewState::Loading(_), None) => Self::Waiting,
            _ => Self::Content,
        }
    }
}

/// 包住预览区的整块内容。必须放在会话期间位置不变的地方（各入口最外层），换内容时
/// 部件状态才留得住、看得出是从等到有。
pub(crate) fn preview_reveal<'a, Message: 'a>(
    phase: RevealPhase,
    content: Element<'a, Message>,
) -> Element<'a, Message> {
    Element::new(PreviewReveal { phase, content })
}

struct PreviewReveal<'a, Message> {
    phase: RevealPhase,
    content: Element<'a, Message>,
}

#[derive(Debug, Clone, Copy)]
struct RevealState {
    phase: RevealPhase,
    /// 从这一刻起淡入；`None` 是已经完全显出来了。
    fade_from: Option<Instant>,
    /// 罩子的不透明度：1 是内容还看不见，0 是完全显出。
    veil: f32,
}

impl RevealState {
    fn new(phase: RevealPhase, now: Instant) -> Self {
        match phase {
            // 部件新建时内容已经在了（面板刚打开、上层结构变了重建）：直接显示，不补一次淡入。
            RevealPhase::Content => Self {
                phase,
                fade_from: None,
                veil: 0.0,
            },
            RevealPhase::Waiting => Self::entering(phase, now),
        }
    }

    fn entering(phase: RevealPhase, now: Instant) -> Self {
        let fade_from = match phase {
            RevealPhase::Waiting => now + LOADING_HINT_DELAY,
            RevealPhase::Content => now,
        };
        Self {
            phase,
            fade_from: Some(fade_from),
            veil: 1.0,
        }
    }

    /// 视图换了一帧：从有到等立刻藏起来，从等到有从头淡入。有换成有（下一张图替掉垫着的、
    /// 缩略图换成原图、文件夹刷新）不算切换。
    fn observe(&mut self, phase: RevealPhase, now: Instant) {
        if phase != self.phase {
            *self = Self::entering(phase, now);
        }
    }

    /// 推进到 `now`；还没显完时返回下一次要画的时刻。
    fn advance(&mut self, now: Instant) -> Option<RedrawRequest> {
        let fade_from = self.fade_from?;
        if now < fade_from {
            self.veil = 1.0;
            return Some(RedrawRequest::At(fade_from));
        }
        let progress = elapsed_fraction_at(fade_from, now, FADE_IN_DURATION);
        self.veil = 1.0 - ease_out_cubic(progress);
        if progress >= 1.0 {
            self.fade_from = None;
            return None;
        }
        // 封顶 60 帧：有的环境不按显示器刷新节流，要下一帧会跑到几百帧。
        Some(RedrawRequest::At(now + FRAME_INTERVAL_60HZ))
    }

    /// 还在等、提示还没到显出来的时候：里面只有加载提示，一点都不画。
    fn hides_loading_hint(&self, now: Instant) -> bool {
        self.phase == RevealPhase::Waiting && self.fade_from.is_some_and(|from| now < from)
    }
}

impl<Message> Widget<Message, iced::Theme, iced::Renderer> for PreviewReveal<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<RevealState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(RevealState::new(self.phase, Instant::now()))
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.state
            .downcast_mut::<RevealState>()
            .observe(self.phase, Instant::now());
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
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        // 藏着的加载提示不推它的转圈：不然这半秒里每帧都白白重画一遍所在的窗口。
        if !tree
            .state
            .downcast_ref::<RevealState>()
            .hides_loading_hint(Instant::now())
        {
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
        }
        // iced 每次画之前都先以 RedrawRequested 跑一遍 update，画的时候罩子就是这一帧的。
        if let Event::Window(window::Event::RedrawRequested(now)) = event {
            if let Some(next) = tree.state.downcast_mut::<RevealState>().advance(*now) {
                shell.request_redraw_at(next);
            }
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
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
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let veil = tree.state.downcast_ref::<RevealState>().veil;
        if veil >= 1.0 {
            return;
        }
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
        if veil > 0.0 {
            // 四边各多盖一个逻辑像素。内容的边落在半个物理像素上时，那一列内容只画了一部分，压在
            // 同一位置的罩子也只盖一部分，两次叠起来盖不满；画层的裁剪框还按四舍五入对齐像素，
            // 那一列可能整列不在罩子这一层里。多出的一圈落在同色的留白和标题栏上，窗口外框画在罩子之上。
            let bounds = layout.bounds().expand(1.0);
            renderer.with_layer(bounds, |renderer| {
                renderer.fill_quad(
                    renderer::Quad {
                        bounds,
                        ..renderer::Quad::default()
                    },
                    ui_colors(theme).background.scale_alpha(veil),
                );
            });
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, iced::Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(start: Instant, millis: u64) -> Instant {
        start + Duration::from_millis(millis)
    }

    #[test]
    fn a_quick_load_never_shows_the_loading_hint() {
        let start = Instant::now();
        let mut reveal = RevealState::new(RevealPhase::Content, start);
        reveal.observe(RevealPhase::Waiting, start);
        assert_eq!(
            reveal.advance(at(start, 100)),
            Some(RedrawRequest::At(start + LOADING_HINT_DELAY))
        );
        assert_eq!(reveal.veil, 1.0);
        // 内容 300ms 到了：从底色淡入，「加载中」一次也没露过。
        let arrived = at(start, 300);
        reveal.observe(RevealPhase::Content, arrived);
        assert_eq!(
            reveal.advance(arrived),
            Some(RedrawRequest::At(arrived + FRAME_INTERVAL_60HZ))
        );
        assert_eq!(reveal.veil, 1.0);
        reveal.advance(arrived + FADE_IN_DURATION / 2);
        assert!(reveal.veil > 0.0 && reveal.veil < 1.0);
        assert_eq!(reveal.advance(arrived + FADE_IN_DURATION), None);
        assert_eq!(reveal.veil, 0.0);
    }

    #[test]
    fn a_slow_load_fades_the_loading_hint_in_after_half_a_second() {
        let start = Instant::now();
        let mut reveal = RevealState::new(RevealPhase::Waiting, start);
        assert_eq!(reveal.veil, 1.0);
        // 提示还没到时候：里面的转圈不推（不白画），也不显。
        assert!(reveal.hides_loading_hint(at(start, 499)));
        reveal.advance(at(start, 499));
        assert_eq!(reveal.veil, 1.0);
        let due = start + LOADING_HINT_DELAY;
        assert!(!reveal.hides_loading_hint(due));
        reveal.advance(due + FADE_IN_DURATION / 2);
        assert!(reveal.veil > 0.0 && reveal.veil < 1.0);
        assert_eq!(reveal.advance(due + FADE_IN_DURATION), None);
        assert_eq!(reveal.veil, 0.0);
    }

    #[test]
    fn leaving_content_for_a_new_load_hides_at_once() {
        let start = Instant::now();
        let mut reveal = RevealState::new(RevealPhase::Content, start);
        assert_eq!(reveal.advance(start), None);
        reveal.observe(RevealPhase::Waiting, at(start, 10));
        assert_eq!(reveal.veil, 1.0);
    }

    #[test]
    fn content_replacing_content_is_not_a_reveal() {
        let start = Instant::now();
        // 新建时内容已经在：直接显示，里面的部件照常收事件。
        let mut reveal = RevealState::new(RevealPhase::Content, start);
        assert_eq!(reveal.veil, 0.0);
        assert!(!reveal.hides_loading_hint(start));
        assert_eq!(reveal.advance(start), None);
        // 下一张图替掉垫着的上一张、缩略图换原图：视图一直是有内容，不重新淡入。
        reveal.observe(RevealPhase::Content, at(start, 40));
        assert_eq!(reveal.advance(at(start, 40)), None);
        assert_eq!(reveal.veil, 0.0);
    }

    /// 淡入刚开始（罩子几乎不透明）时画一帧，返回内容露得最多的像素和底色差多少（0–255）。
    /// 内容是铺满的一片红图，左上角放在 `origin`。
    fn most_visible_content(origin: iced::Point, scale_factor: f32) -> u8 {
        use iced::advanced::image::Handle;
        use iced::widget::image;
        use iced::{Color, ContentFit, Font, Pixels};
        use iced_renderer::fallback::Renderer as FallbackRenderer;

        let window = Size::new(80.0, 12.0);
        let red = Handle::from_rgba(4, 1, [255, 0, 0, 255].repeat(4));
        let content = image(red)
            .width(Length::Fill)
            .height(Length::Fill)
            .content_fit(ContentFit::Fill);
        let mut reveal = preview_reveal::<()>(RevealPhase::Content, content.into());
        let mut tree = Tree::new(&reveal);
        tree.state.downcast_mut::<RevealState>().veil = 0.999;
        let mut renderer: iced::Renderer =
            FallbackRenderer::Secondary(iced_tiny_skia::Renderer::new(Font::DEFAULT, Pixels(16.0)));
        let limits = layout::Limits::new(Size::ZERO, Size::new(40.3, 5.0));
        let node = reveal
            .as_widget_mut()
            .layout(&mut tree, &renderer, &limits)
            .move_to(origin);
        let theme = iced::Theme::Light;
        renderer.reset(Rectangle::with_size(window));
        reveal.as_widget().draw(
            &tree,
            &mut renderer,
            &theme,
            &renderer::Style {
                text_color: Color::BLACK,
            },
            Layout::new(&node),
            mouse::Cursor::Unavailable,
            &Rectangle::with_size(window),
        );
        let FallbackRenderer::Secondary(mut software) = renderer else {
            unreachable!("built as the software renderer");
        };
        let physical = Size::new(
            (window.width * scale_factor).ceil() as u32,
            (window.height * scale_factor).ceil() as u32,
        );
        let mut pixels = vec![0_u8; (physical.width * physical.height * 4) as usize];
        software.draw(
            &mut tiny_skia::PixmapMut::from_bytes(&mut pixels, physical.width, physical.height)
                .expect("frame size"),
            &mut iced_tiny_skia::ClipMask::new(physical.width, physical.height).expect("mask"),
            &iced_tiny_skia::graphics::Viewport::with_physical_size(physical, scale_factor),
            &[Rectangle::with_size(window)],
            ui_colors(&theme).background,
        );
        // 左上角离内容很远，是纯底色。
        let background: [u8; 4] = pixels[..4].try_into().expect("one pixel");
        pixels
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|pixel| pixel.iter().zip(background).map(|(&a, b)| a.abs_diff(b)))
            .max()
            .unwrap_or(0)
    }

    #[test]
    fn at_the_start_of_the_fade_no_pixel_of_the_content_shows() {
        // 内容的边落在半个物理像素上：抗锯齿只画了一部分的那一列也得盖住。
        for (x, y, scale_factor) in [
            (10.0, 3.0, 1.0),
            (10.4, 2.3, 1.0),
            (10.6, 2.7, 1.0),
            (10.0, 3.0, 1.25),
            (10.3, 2.5, 1.5),
        ] {
            let shown = most_visible_content(iced::Point::new(x, y), scale_factor);
            assert!(shown <= 1, "at ({x}, {y}) scale {scale_factor}: {shown}");
        }
    }
}
