//! 侧栏的「标签」一组：搜索服务索引到的全部标签，彩色圆点加名字，同名不同色各占一行；点开是
//! 带这个标签的文件和文件夹。标题旁的箭头横着展开用到的颜色，点一个只列这个颜色的标签。一个
//! 都没有（或服务没运行）时不显示这一组。

use iced::alignment::Vertical;
use iced::widget::{button, container, row, Column, Row};
use iced::{Alignment, Element, Length, Radians, Rotation, Theme};

use super::{icon_button_style, sidebar_row_button_style, SIDEBAR_LABEL_SPACING};
use super::{SIDEBAR_ROW_HEIGHT, SIDEBAR_ROW_PADDING_X, SIDEBAR_ROW_SPACING};
use crate::app::tags::TagMessage;
use crate::app::FileBrowser;
use crate::model::Message;
use crate::tags::{tag_dot, TagColorLook};
use crate::view::{themed_icon, IconTone, MENU_ICON_SIZE};
use bennu_theme::controls::{tooltip, tooltip_bubble};
use bennu_theme::icons::IconSymbol;
use bennu_theme::sidebar_rows::{
    ellipsized_with_full_text, sidebar_section_title as section_label_text,
    SIDEBAR_SECTION_LABEL_HEIGHT,
};
use bennu_theme::styles::{hovered_sidebar_item_style, selected_sidebar_item_style};
use bennu_theme::typography::BODY_SIZE;
use file_core::TagColor;
use iced::widget::tooltip::Position as TooltipPosition;

/// 一个颜色的点击范围；圆点本身和标签行里的一样大。
const COLOR_BUTTON_SIZE: f32 = 22.0;

pub(super) fn tags_section(browser: &FileBrowser) -> Option<Element<'_, Message>> {
    if browser.known_tags.is_empty() {
        return None;
    }
    let list = browser.sidebar_tag_colors.list(&browser.known_tags);
    let mut section = Column::new()
        .spacing(SIDEBAR_ROW_SPACING)
        .push(tags_header(list.color_row.is_some()));
    if let Some((used, only)) = &list.color_row {
        section = section.push(color_row(used, *only));
    }
    for tag in list.tags {
        let label = row![
            container(tag_dot(tag.color))
                .width(Length::Fixed(MENU_ICON_SIZE))
                .center_x(Length::Fixed(MENU_ICON_SIZE)),
            ellipsized_with_full_text(tag.name.as_str().to_owned(), BODY_SIZE),
        ]
        .spacing(SIDEBAR_LABEL_SPACING)
        .align_y(Alignment::Center);
        let item = button(
            container(label)
                .height(Length::Fill)
                .align_y(Vertical::Center),
        )
        .on_press(Message::Tags(TagMessage::SidebarTagOpened(tag.clone())))
        .padding([0.0, SIDEBAR_ROW_PADDING_X])
        .height(Length::Fixed(SIDEBAR_ROW_HEIGHT))
        .width(Length::Fill)
        .style(sidebar_row_button_style(false));
        section = section.push(item);
    }
    Some(section.into())
}

/// 标题和网络那一组一样右边一个小按钮；箭头展开时朝下。
fn tags_header(colors_shown: bool) -> Element<'static, Message> {
    let turn = if colors_shown {
        std::f32::consts::FRAC_PI_2
    } else {
        0.0
    };
    row![
        container(section_label_text(tr!("Tags")))
            .padding([0.0, SIDEBAR_ROW_PADDING_X])
            .width(Length::Fill),
        button(
            themed_icon(IconSymbol::ChevronRight, IconTone::Normal, MENU_ICON_SIZE)
                .rotation(Rotation::Floating(Radians(turn)))
        )
        .on_press(Message::Tags(TagMessage::SidebarColorsToggled))
        .padding([2, 5])
        .style(icon_button_style),
    ]
    .height(Length::Fixed(SIDEBAR_SECTION_LABEL_HEIGHT))
    .align_y(Alignment::End)
    .into()
}

/// 第一个颜色和下面标签行的圆点对齐。
fn color_row(used: &[TagColor], only: Option<TagColor>) -> Element<'static, Message> {
    let indent = SIDEBAR_ROW_PADDING_X - (COLOR_BUTTON_SIZE - MENU_ICON_SIZE) / 2.0;
    Row::with_children(used.iter().map(|&color| {
        let dot = button(container(tag_dot(color)).center(Length::Fixed(COLOR_BUTTON_SIZE)))
            .on_press(Message::Tags(TagMessage::SidebarColorPicked(color)))
            .padding(0)
            .style(color_button_style(only == Some(color)));
        tooltip(dot, tooltip_bubble(color.label()), TooltipPosition::Bottom)
    }))
    .spacing(SIDEBAR_ROW_SPACING)
    .padding([0.0, indent])
    .height(Length::Fixed(SIDEBAR_ROW_HEIGHT))
    .align_y(Alignment::Center)
    .into()
}

fn color_button_style(picked: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let surface = if picked {
            selected_sidebar_item_style(theme)
        } else if matches!(status, button::Status::Hovered | button::Status::Pressed) {
            hovered_sidebar_item_style(theme)
        } else {
            container::Style::default()
        };
        button::Style {
            background: surface.background,
            border: surface.border,
            ..button::Style::default()
        }
    }
}
