//! 滑块、进度条、提示气泡。

#![allow(clippy::disallowed_methods)]

use std::ops::RangeInclusive;

use iced::widget::slider::{self, Slider};
use iced::{Background, Border, Theme};

use super::{foreground_tint, knob_color};
use crate::ui_colors;

const SLIDER_RAIL_WIDTH: f32 = 4.0;
const SLIDER_HANDLE_RADIUS: f32 = 8.0;

pub fn slider<'a, T, Message>(
    range: RangeInclusive<T>,
    value: T,
    on_change: impl Fn(T) -> Message + 'a,
) -> Slider<'a, T, Message>
where
    T: Copy + From<u8> + PartialOrd,
    Message: Clone,
{
    iced::widget::slider(range, value, on_change)
        .height(2.0 * SLIDER_HANDLE_RADIUS)
        .style(slider_style)
}

pub(crate) fn slider_style(theme: &Theme, status: slider::Status) -> slider::Style {
    let colors = ui_colors(theme);
    let handle_border = match status {
        slider::Status::Active => foreground_tint(theme, 0.18),
        slider::Status::Hovered | slider::Status::Dragged => foreground_tint(theme, 0.3),
    };
    slider::Style {
        rail: slider::Rail {
            backgrounds: (
                Background::Color(colors.primary),
                Background::Color(foreground_tint(theme, 0.15)),
            ),
            width: SLIDER_RAIL_WIDTH,
            border: Border {
                radius: (SLIDER_RAIL_WIDTH / 2.0).into(),
                ..Border::default()
            },
        },
        handle: slider::Handle {
            shape: slider::HandleShape::Circle {
                radius: SLIDER_HANDLE_RADIUS,
            },
            background: Background::Color(knob_color(theme)),
            border_width: 1.0,
            border_color: handle_border,
        },
    }
}

