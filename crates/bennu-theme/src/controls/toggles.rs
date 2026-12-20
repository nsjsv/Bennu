//! 复选框、开关、分段选择。

#![allow(clippy::disallowed_methods)]

use iced::widget::{
    button, container, row, text, tooltip as iced_tooltip, Row, Space,
};
use iced::{Alignment, Background, Border, Element, Length, Shadow, Theme, Vector};

use super::feedback::tooltip_bubble;
use super::hint::tooltip;
use super::{foreground_tint, knob_color, raised_surface};
use crate::metrics::{CONTROL_HEIGHT, CONTROL_RADIUS};
use crate::styles::{elevation_shadow_color, muted_text_color};
use crate::ui_colors;

const SWITCH_THUMB: f32 = 16.0;
const SWITCH_PADDING: f32 = 3.0;
/// 轨道高度由圆点和内边距推出：单独写死会让圆点偏离中线（旧实现 22 ≠ 3+14+3）。
pub(crate) const SWITCH_HEIGHT: f32 = SWITCH_THUMB + 2.0 * SWITCH_PADDING;
pub(crate) const SWITCH_WIDTH: f32 = 2.0 * SWITCH_HEIGHT - 2.0 * SWITCH_PADDING;

/// 分段选择底槽与选中块之间的缝；工具栏分段按钮组共用。
pub(crate) const SEGMENT_INSET: f32 = 3.0;

/// 只画开关本身；点击由所在的整行负责（设置行整行就是按钮）。
pub fn switch<'a, Message: 'a>(is_on: bool) -> Element<'a, Message> {
    let thumb = container(Space::new())
        .width(Length::Fixed(SWITCH_THUMB))
        .height(Length::Fixed(SWITCH_THUMB))
        .style(move |theme: &Theme| switch_thumb_style(theme, is_on));
    let spacer = Space::new().width(Length::Fill);
    let content: Row<'a, Message> = if is_on {
        row![spacer, thumb]
    } else {
        row![thumb, spacer]
    };

    container(content.align_y(Alignment::Center))
        .padding(SWITCH_PADDING)
        .width(Length::Fixed(SWITCH_WIDTH))
        .height(Length::Fixed(SWITCH_HEIGHT))
        .style(move |theme: &Theme| switch_track_style(theme, is_on))
        .into()
}

pub struct SegmentedChoice<Message> {
    pub label: String,
    pub selected: bool,
    /// None = 只显示、不可点。
    pub message: Option<Message>,
    /// 悬停补充说明；None = 无。
    pub tooltip: Option<String>,
}

/// 2~4 个短标签的互斥选择，撑满所在宽度、各格等宽：浅灰底槽，选中的那格是一块抬起的浅色块。
pub fn segmented_choice_row<'a, Message: Clone + 'a>(
    choices: Vec<SegmentedChoice<Message>>,
) -> Element<'a, Message> {
    segment_track(choices, Length::Fill, Length::FillPortion(1), 8.0)
}

fn segment_track<'a, Message: Clone + 'a>(
    choices: Vec<SegmentedChoice<Message>>,
    track_width: Length,
    segment_width: Length,
    label_padding_x: f32,
) -> Element<'a, Message> {
    let mut segments = Row::new().spacing(0).align_y(Alignment::Center);
    for choice in choices {
        segments = segments.push(segment(choice, segment_width, label_padding_x));
    }
    container(segments)
        .padding(SEGMENT_INSET)
        .width(track_width)
        .height(Length::Fixed(CONTROL_HEIGHT))
        .style(segment_track_style)
        .into()
}

fn segment<'a, Message: Clone + 'a>(
    choice: SegmentedChoice<Message>,
    width: Length,
    label_padding_x: f32,
) -> Element<'a, Message> {
    let selected = choice.selected;
    // 等宽格里文字居中；按文字宽的格本身就和文字一样宽，标签不能是 Fill，否则把格撑开。
    let label_width = if width == Length::Shrink {
        Length::Shrink
    } else {
        Length::Fill
    };
    let label = container(text(choice.label))
        .width(label_width)
        .center_y(Length::Fill)
        .align_x(Alignment::Center);
    let mut segment = button(label)
        .width(width)
        .height(Length::Fill)
        .padding([0.0, label_padding_x])
        .style(move |theme: &Theme, status| segment_style(theme, status, selected));
    if let Some(message) = choice.message {
        segment = segment.on_press(message);
    }
    match choice.tooltip {
        Some(hint) => tooltip(
            segment,
            tooltip_bubble(hint),
            iced_tooltip::Position::Bottom,
        ),
        None => segment.into(),
    }
}

fn switch_track_style(theme: &Theme, is_on: bool) -> container::Style {
    container::Style {
        background: Some(Background::Color(if is_on {
            ui_colors(theme).primary
        } else {
            foreground_tint(theme, 0.22)
        })),
        border: Border {
            radius: (SWITCH_HEIGHT / 2.0).into(),
            ..Border::default()
        },
        ..container::Style::default()
    }
}

fn switch_thumb_style(theme: &Theme, is_on: bool) -> container::Style {
    container::Style {
        background: Some(Background::Color(if is_on {
            ui_colors(theme).on_primary
        } else {
            knob_color(theme)
        })),
        border: Border {
            radius: (SWITCH_THUMB / 2.0).into(),
            ..Border::default()
        },
        shadow: Shadow {
            color: elevation_shadow_color(theme, 0.2),
            offset: Vector::new(0.0, 1.0),
            blur_radius: 2.0,
        },
        ..container::Style::default()
    }
}

pub(crate) fn segment_track_style(theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(foreground_tint(theme, 0.07))),
        border: Border {
            radius: CONTROL_RADIUS.into(),
            ..Border::default()
        },
        ..container::Style::default()
    }
}

pub(crate) fn segment_style(
    theme: &Theme,
    status: button::Status,
    selected: bool,
) -> button::Style {
    let colors = ui_colors(theme);
    let (background, shadow) = if selected {
        (
            raised_surface(theme),
            Shadow {
                color: elevation_shadow_color(theme, 0.14),
                offset: Vector::new(0.0, 1.0),
                blur_radius: 3.0,
            },
        )
    } else {
        let tint = match status {
            button::Status::Hovered => 0.05,
            button::Status::Pressed => 0.09,
            button::Status::Active | button::Status::Disabled => 0.0,
        };
        (foreground_tint(theme, tint), Shadow::default())
    };
    button::Style {
        background: Some(Background::Color(background)),
        text_color: match status {
            button::Status::Disabled => muted_text_color(theme),
            _ => colors.on_surface,
        },
        border: Border {
            radius: (CONTROL_RADIUS - SEGMENT_INSET).into(),
            ..Border::default()
        },
        shadow,
        ..button::Style::default()
    }
}
