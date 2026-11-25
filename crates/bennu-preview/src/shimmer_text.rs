//! 一道亮光从左往右扫过的一行字（等待时的提示）。
//!
//! 一段字不能整体填渐变色，所以排版只做一次，每帧把同一个段落按竖条裁开画：光在的那几条
//! 用接近正文的颜色，两边渐渐回到灰色。字距和整段排版的一模一样，每帧只换颜色、不重新排版。
//! 自己请求重画，封顶 60 帧。

use std::f32::consts::PI;

use iced::advanced::layout;
use iced::advanced::text::{self, paragraph::Plain, Renderer as _};
use iced::advanced::widget::{tree, Tree};
use iced::advanced::{renderer, Clipboard, Layout, Shell, Widget};
use iced::alignment;
use iced::time::{Duration, Instant};
use iced::{mouse, window, Color, Element, Event, Length, Rectangle, Size};

use bennu_theme::animation::FRAME_INTERVAL_60HZ;
use bennu_theme::styles::muted_text_color;
use bennu_theme::ui_colors;

/// 光从左边外面扫到右边外面一趟的时长。
const SWEEP_PERIOD: Duration = Duration::from_millis(1800);
/// 光的半宽，按行高算（约一个半字）。
const HALF_WIDTH_IN_LINES: f32 = 1.6;
/// 光那一段切成几条：太少看得出一级一级的，多了每帧多画几遍。
const SLICES: usize = 10;

pub(crate) fn shimmer_text<'a, Message: 'a>(content: String) -> Element<'a, Message> {
    Element::new(ShimmerText { content })
}

struct ShimmerText {
    content: String,
}

type ShimmerParagraph = <iced::Renderer as text::Renderer>::Paragraph;

#[derive(Default)]
struct ShimmerState {
    paragraph: Plain<ShimmerParagraph>,
    started_at: Option<Instant>,
    /// 最近一帧的时刻；还没收到过帧（藏着）时光在字外面。
    now: Option<Instant>,
}

impl ShimmerState {
    /// 光的中心离字左边多远：从左边外面一个半宽起，到右边外面一个半宽止。
    fn wave_center(&self, width: f32, half_width: f32) -> f32 {
        let (Some(started_at), Some(now)) = (self.started_at, self.now) else {
            return -half_width;
        };
        let sweeps =
            now.saturating_duration_since(started_at).as_secs_f32() / SWEEP_PERIOD.as_secs_f32();
        -half_width + sweeps.fract() * (width + 2.0 * half_width)
    }
}

/// 一条竖条：离字左边的起止位置和亮度（0 是灰，1 是正文色）。
#[derive(Debug, Clone, Copy, PartialEq)]
struct Band {
    start: f32,
    end: f32,
    intensity: f32,
}

/// 把 `[0, width]` 切成首尾相接的竖条：光外面各一整条灰的，光里面 `SLICES` 条，亮度按余弦
/// 从中心往两边落到 0。
fn shimmer_bands(width: f32, center: f32, half_width: f32) -> Vec<Band> {
    let clamp = |x: f32| x.clamp(0.0, width);
    let mut bands = Vec::with_capacity(SLICES + 2);
    let mut push = |start: f32, end: f32, intensity: f32| {
        let (start, end) = (clamp(start), clamp(end));
        if end > start {
            bands.push(Band {
                start,
                end,
                intensity,
            });
        }
    };
    let wave_start = center - half_width;
    push(0.0, wave_start, 0.0);
    let slice = 2.0 * half_width / SLICES as f32;
    for index in 0..SLICES {
        let start = wave_start + slice * index as f32;
        let distance = (start + slice / 2.0 - center) / half_width;
        push(start, start + slice, 0.5 * (1.0 + (PI * distance).cos()));
    }
    push(center + half_width, width, 0.0);
    bands
}

fn mix(from: Color, to: Color, amount: f32) -> Color {
    let lerp = |a: f32, b: f32| a + (b - a) * amount;
    Color {
        r: lerp(from.r, to.r),
        g: lerp(from.g, to.g),
        b: lerp(from.b, to.b),
        a: lerp(from.a, to.a),
    }
}

impl<Message> Widget<Message, iced::Theme, iced::Renderer> for ShimmerText {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<ShimmerState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(ShimmerState::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let state = tree.state.downcast_mut::<ShimmerState>();
        state.paragraph.update(text::Text {
            content: &self.content,
            bounds: limits.max(),
            size: renderer.default_size(),
            line_height: text::LineHeight::default(),
            font: renderer.default_font(),
            align_x: text::Alignment::Left,
            align_y: alignment::Vertical::Top,
            // 和界面其它文字一样：非 ASCII 要 Advanced，不然中文是方框。
            shaping: if self.content.is_ascii() {
                text::Shaping::Basic
            } else {
                text::Shaping::Advanced
            },
            wrapping: text::Wrapping::None,
        });
        layout::Node::new(limits.resolve(
            Length::Shrink,
            Length::Shrink,
            state.paragraph.min_bounds(),
        ))
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        _layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        if let Event::Window(window::Event::RedrawRequested(now)) = event {
            let state = tree.state.downcast_mut::<ShimmerState>();
            state.started_at.get_or_insert(*now);
            state.now = Some(*now);
            shell.request_redraw_at(window::RedrawRequest::At(*now + FRAME_INTERVAL_60HZ));
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<ShimmerState>();
        let bounds = layout.bounds();
        let base = muted_text_color(theme);
        let peak = ui_colors(theme).on_background;
        let half_width = HALF_WIDTH_IN_LINES * state.paragraph.min_height();
        let center = state.wave_center(bounds.width, half_width);
        for band in shimmer_bands(bounds.width, center, half_width) {
            // 上下多留一点：裁的只是左右，字形冒出行框的笔画不能被切掉。
            let slice = Rectangle {
                x: bounds.x + band.start,
                y: bounds.y - bounds.height,
                width: band.end - band.start,
                height: bounds.height * 3.0,
            };
            let Some(clip) = slice.intersection(viewport) else {
                continue;
            };
            renderer.fill_paragraph(
                state.paragraph.raw(),
                bounds.position(),
                mix(base, peak, band.intensity),
                clip,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bands_tile_the_text_and_peak_under_the_light() {
        let bands = shimmer_bands(120.0, 50.0, 20.0);
        assert_eq!(bands.first().unwrap().start, 0.0);
        assert_eq!(bands.last().unwrap().end, 120.0);
        for pair in bands.windows(2) {
            assert!((pair[0].end - pair[1].start).abs() < 1e-4);
        }
        let brightest = bands
            .iter()
            .max_by(|a, b| a.intensity.total_cmp(&b.intensity))
            .unwrap();
        assert!(brightest.start <= 50.0 && 50.0 <= brightest.end);
        assert!(brightest.intensity > 0.9);
        // 离光远的两头是灰的。
        assert_eq!(bands.first().unwrap().intensity, 0.0);
        assert_eq!(bands.last().unwrap().intensity, 0.0);
    }

    #[test]
    fn the_light_outside_the_text_leaves_it_gray() {
        let bands = shimmer_bands(120.0, -20.0, 20.0);
        assert!(bands.iter().all(|band| band.intensity < 1e-3));
        // 还没收到过帧：光在左边外面。
        let state = ShimmerState::default();
        assert_eq!(state.wave_center(120.0, 20.0), -20.0);
    }

    #[test]
    fn the_light_sweeps_across_once_per_period() {
        let started_at = Instant::now();
        let state = ShimmerState {
            started_at: Some(started_at),
            now: Some(started_at + SWEEP_PERIOD / 2),
            ..ShimmerState::default()
        };
        // 半程正好在字中间。
        assert!((state.wave_center(120.0, 20.0) - 60.0).abs() < 1e-3);
    }
}
