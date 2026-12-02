//! 右键菜单的样子（主程序和选择窗共用）：外框、行高、行距、段与段之间的分隔线。菜单里有哪些行、点了做什么
//! 由各自的程序定。

use iced::widget::{container, Column, Space};
use iced::{Background, Element, Length, Theme};

use crate::styles::context_menu_style;
use crate::ui_colors;

pub const CONTEXT_MENU_PADDING: f32 = 8.0;
pub const CONTEXT_MENU_ITEM_SPACING: f32 = 4.0;
pub const CONTEXT_MENU_ITEM_HEIGHT: f32 = 28.0;
/// 菜单行里图标的大小。
pub const CONTEXT_MENU_ICON_SIZE: f32 = 16.0;

/// 分隔线上下各留一点空，加上行间距，段与段比行与行明显分得开。
pub const SECTION_DIVIDER_GAP: f32 = 2.0;
pub const SECTION_DIVIDER_HEIGHT: f32 = 1.0 + SECTION_DIVIDER_GAP * 2.0;

/// 菜单外框：行之间留行距、四周留内边距，浮层底色、细边、阴影。
pub fn menu_frame<'a, Message: 'a>(rows: Column<'a, Message>, width: f32) -> Element<'a, Message> {
    container(
        rows.spacing(CONTEXT_MENU_ITEM_SPACING)
            .padding(CONTEXT_MENU_PADDING),
    )
    .width(Length::Fixed(width))
    .style(context_menu_style)
    .into()
}

pub fn section_divider<Message: 'static>() -> Element<'static, Message> {
    container(
        container(Space::new().width(Length::Fill).height(Length::Fixed(1.0)))
            .width(Length::Fill)
            .style(|theme: &Theme| container::Style {
                background: Some(Background::Color(ui_colors(theme).outline_variant)),
                ..container::Style::default()
            }),
    )
    .padding([SECTION_DIVIDER_GAP, 6.0])
    .width(Length::Fill)
    .into()
}
