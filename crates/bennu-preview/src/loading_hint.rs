//! 加载久了才显出来的「加载中」：转圈加一行有光扫过的灰字，放在内容区正中。窗口和侧边面板共用。
//!
//! 转圈自己请求重画（只重画所在的窗口，不发消息、不重建界面），帧率封顶 60：有的环境
//! 不按显示器刷新节流，任它要下一帧会跑到几百帧。

use std::f32::consts::{FRAC_PI_2, TAU};

use iced::time::{Duration, Instant};
use iced::widget::canvas::{self, path::Arc};
use iced::widget::{column, container};
use iced::{mouse, window, Alignment, Element, Event, Length, Point, Radians, Rectangle, Theme};

use bennu_localization::tr;
use bennu_theme::animation::FRAME_INTERVAL_60HZ;
use bennu_theme::ui_colors;

use crate::shimmer_text::shimmer_text;

const SPINNER_SIZE: f32 = 28.0;
const SPINNER_STROKE_WIDTH: f32 = 3.0;
/// 转一圈的时长。
const SPINNER_PERIOD: Duration = Duration::from_millis(1000);
/// 亮的那段弧占整圈多少。
const SPINNER_ARC_FRACTION: f32 = 0.28;

pub(crate) fn loading_hint<'a, Message: 'a>() -> Element<'a, Message> {
    let spinner = canvas::Canvas::new(LoadingSpinner)
        .width(Length::Fixed(SPINNER_SIZE))
        .height(Length::Fixed(SPINNER_SIZE));
    let label = shimmer_text(tr!("Loading preview..."));
    container(
        column![spinner, label]
            .spacing(12)
            .align_x(Alignment::Center),
    )
    .center(Length::Fill)
    .into()
}

struct LoadingSpinner;

#[derive(Debug, Default)]
struct SpinnerClock {
    started_at: Option<Instant>,
    /// 最近一帧的时刻；画的时候按它定角度。
    now: Option<Instant>,
}

impl SpinnerClock {
    /// 亮弧起点的角度（12 点钟起、顺时针）。
    fn angle(&self) -> f32 {
        let (Some(started_at), Some(now)) = (self.started_at, self.now) else {
            return -FRAC_PI_2;
        };
        let turns =
            now.saturating_duration_since(started_at).as_secs_f32() / SPINNER_PERIOD.as_secs_f32();
        -FRAC_PI_2 + turns.fract() * TAU
    }
}

impl<Message> canvas::Program<Message> for LoadingSpinner {
    type State = SpinnerClock;

    fn update(
        &self,
        clock: &mut SpinnerClock,
        event: &Event,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let Event::Window(window::Event::RedrawRequested(now)) = event else {
            return None;
        };
        clock.started_at.get_or_insert(*now);
        clock.now = Some(*now);
        Some(canvas::Action::request_redraw_at(
            *now + FRAME_INTERVAL_60HZ,
        ))
    }

    fn draw(
        &self,
        clock: &SpinnerClock,
        renderer: &iced::Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let colors = ui_colors(theme);
        let center = Point::new(bounds.width / 2.0, bounds.height / 2.0);
        let radius = (bounds.width.min(bounds.height) - SPINNER_STROKE_WIDTH) / 2.0;
        frame.stroke(
            &canvas::Path::circle(center, radius),
            canvas::Stroke::default()
                .with_color(colors.outline_variant.scale_alpha(0.55))
                .with_width(SPINNER_STROKE_WIDTH),
        );
        let start = clock.angle();
        let arc = canvas::Path::new(|builder| {
            builder.arc(Arc {
                center,
                radius,
                start_angle: Radians(start),
                end_angle: Radians(start + SPINNER_ARC_FRACTION * TAU),
            });
        });
        frame.stroke(
            &arc,
            canvas::Stroke {
                line_cap: canvas::LineCap::Round,
                ..canvas::Stroke::default()
                    .with_color(colors.primary)
                    .with_width(SPINNER_STROKE_WIDTH)
            },
        );
        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_spinner_turns_once_per_period_from_twelve_o_clock() {
        let started_at = Instant::now();
        let mut clock = SpinnerClock::default();
        assert_eq!(clock.angle(), -FRAC_PI_2);
        clock.started_at = Some(started_at);
        clock.now = Some(started_at + SPINNER_PERIOD / 4);
        assert!((clock.angle() - 0.0).abs() < 1e-4);
        clock.now = Some(started_at + SPINNER_PERIOD + SPINNER_PERIOD / 4);
        assert!((clock.angle() - 0.0).abs() < 1e-4);
    }
}
