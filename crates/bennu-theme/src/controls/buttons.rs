//! 四种按钮：普通（淡灰实底）、主按钮（强调色）、危险（红）、纯图标（透明）。
//! 种类是不同概念，所以拆成不同函数而不是一个带种类参数的函数。

use iced::widget::{button, container, Button};
use iced::{Background, Border, Color, Element, Length, Theme};

use super::{foreground_tint};
use crate::metrics::{CONTROL_HEIGHT, CONTROL_RADIUS};
use crate::styles::muted_text_color;
use crate::ui_colors;

/// 方形透明按钮，图标在正中。
pub fn icon_button<'a, Message: 'a>(icon: impl Into<Element<'a, Message>>) -> Button<'a, Message> {
    button(container(icon).center(Length::Fill))
        .width(Length::Fixed(CONTROL_HEIGHT))
        .height(Length::Fixed(CONTROL_HEIGHT))
        .padding(0)
        .style(icon_button_style)
}

pub(crate) fn icon_button_style(theme: &Theme, status: button::Status) -> button::Style {
    let background = match status {
        button::Status::Active | button::Status::Disabled => Color::TRANSPARENT,
        button::Status::Hovered => foreground_tint(theme, 0.08),
        button::Status::Pressed => foreground_tint(theme, 0.14),
    };
    filled_button(
        background,
        enabled_text(theme, status, ui_colors(theme).on_surface),
    )
}

fn enabled_text(theme: &Theme, status: button::Status, color: Color) -> Color {
    match status {
        button::Status::Disabled => muted_text_color(theme),
        _ => color,
    }
}

fn filled_button(background: Color, text_color: Color) -> button::Style {
    button::Style {
        background: Some(Background::Color(background)),
        text_color,
        border: Border {
            radius: CONTROL_RADIUS.into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}
