//! 条目图标角上的小标：左下是剪切、复制（还没粘贴），右下是链接（图标画的是链接指向的东西）。两个角
//! 分开，同时有也不互相挡。主程序三种视图和文件选择窗口共用，缩略图和类型图标上一样。

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{container, Stack};
use iced::{Background, Border, Element, Length, Theme};

use crate::icons::IconSymbol;
use crate::ui_colors;

const BADGE_AREA_RATIO: f32 = 0.42;
const BADGE_ICON_RATIO: f32 = 0.66;
const BADGE_MIN_SIZE: f32 = 10.0;
const BADGE_MAX_SIZE: f32 = 24.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryBadge {
    Cut,
    Copied,
    Link,
}

impl EntryBadge {
    fn symbol(self) -> IconSymbol {
        match self {
            Self::Cut => IconSymbol::Scissors,
            Self::Copied => IconSymbol::Copy,
            Self::Link => IconSymbol::ArrowUpRight,
        }
    }

    fn corner(self) -> Horizontal {
        match self {
            Self::Cut | Self::Copied => Horizontal::Left,
            Self::Link => Horizontal::Right,
        }
    }
}

/// 角标的边长：随图标区缩放，小图标上也认得出、大图标上不喧宾夺主；不超过图标区一半，两个角上的标
/// 同时有也不互相挡（列表 18、多栏 16 的图标上最小边长会让两个叠在一起）。
pub fn entry_badge_size(icon_area_size: f32) -> f32 {
    (icon_area_size * BADGE_AREA_RATIO)
        .clamp(BADGE_MIN_SIZE, BADGE_MAX_SIZE)
        .min(icon_area_size / 2.0)
}

/// `content`（`icon_area_size` 见方）叠上角标，大小不变；没有角标原样返回。
pub fn with_entry_badges<'a, Message, Renderer>(
    content: Element<'a, Message, Theme, Renderer>,
    icon_area_size: f32,
    badges: impl IntoIterator<Item = EntryBadge>,
) -> Element<'a, Message, Theme, Renderer>
where
    Message: 'static,
    Renderer: iced::advanced::Renderer + iced::advanced::svg::Renderer + 'static,
{
    let mut badges = badges.into_iter().peekable();
    if badges.peek().is_none() {
        return content;
    }
    Stack::with_children(
        std::iter::once(content).chain(badges.map(|badge| badge_overlay(icon_area_size, badge))),
    )
    .width(Length::Fixed(icon_area_size))
    .height(Length::Fixed(icon_area_size))
    .into()
}

fn badge_overlay<'a, Message, Renderer>(
    icon_area_size: f32,
    badge: EntryBadge,
) -> Element<'a, Message, Theme, Renderer>
where
    Message: 'static,
    Renderer: iced::advanced::Renderer + iced::advanced::svg::Renderer + 'static,
{
    let badge_size = entry_badge_size(icon_area_size);
    let plate = container(
        badge
            .symbol()
            .view(badge_size * BADGE_ICON_RATIO)
            .style(badge_icon_style),
    )
    .width(Length::Fixed(badge_size))
    .height(Length::Fixed(badge_size))
    .center_x(Length::Fixed(badge_size))
    .center_y(Length::Fixed(badge_size))
    .style(badge_plate_style);

    container(plate)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(badge.corner())
        .align_y(Vertical::Bottom)
        .into()
}

/// 不透明的亮底加细边：压在缩略图、彩色图标上都看得清。
fn badge_plate_style(theme: &Theme) -> container::Style {
    let colors = ui_colors(theme);
    container::Style {
        background: Some(Background::Color(colors.surface_bright)),
        border: Border {
            color: colors.outline,
            width: 1.0,
            radius: 3.0.into(),
        },
        ..container::Style::default()
    }
}

fn badge_icon_style(theme: &Theme, _status: iced::widget::svg::Status) -> iced::widget::svg::Style {
    iced::widget::svg::Style {
        color: Some(ui_colors(theme).on_surface),
    }
}
