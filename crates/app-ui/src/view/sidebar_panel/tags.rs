//! 侧栏的「标签」一组：搜索服务索引到的全部标签按名字分层排成树（`bennu_sidebar::tag_tree_rows`），
//! 同名不同色合成一行、圆点交叠成一簇；点开是带着这一支标签的文件和文件夹，Ctrl+点加进当前搜索。
//! 有下层的行右边一个箭头展开、收起。标题旁的箭头横着展开用到的颜色，点一个只列这个颜色的标签。
//! 一个都没有（或服务没运行）时不显示这一组。

use iced::alignment::Vertical;
use iced::widget::{button, container, row, Column, Row};
use iced::{Alignment, Element, Length, Padding, Radians, Rotation, Theme};

use super::{icon_button_style, SIDEBAR_LABEL_SPACING};
use super::{SIDEBAR_ROW_HEIGHT, SIDEBAR_ROW_PADDING_X, SIDEBAR_ROW_SPACING};
use crate::app::tags::TagMessage;
use crate::app::FileBrowser;
use crate::model::Message;
use crate::tags::{tag_color_cluster, tag_dot, TagColorLook};
use crate::view::{themed_icon, IconTone, MENU_ICON_SIZE};
use bennu_sidebar::{TagFold, TagTreeRow};
use bennu_theme::controls::{tooltip, tooltip_bubble};
use bennu_theme::icons::IconSymbol;
use bennu_theme::sidebar_rows::{
    ellipsized_with_full_text, sidebar_section_title as section_label_text,
    SIDEBAR_SECTION_LABEL_HEIGHT,
};
use bennu_theme::styles::{hovered_sidebar_item_style, selected_sidebar_item_style};
use bennu_theme::typography::BODY_SIZE;
use file_core::TagColor;
use file_search::TagFilter;
use iced::widget::tooltip::Position as TooltipPosition;

/// 一个颜色的点击范围；圆点本身和标签行里的一样大。
const COLOR_BUTTON_SIZE: f32 = 22.0;

/// 下一层往里缩这么多：下层的圆点对齐上层名字的起点。
const LEVEL_INDENT: f32 = MENU_ICON_SIZE + SIDEBAR_LABEL_SPACING;

pub(super) fn tags_section(browser: &FileBrowser) -> Option<Element<'_, Message>> {
    if browser.known_tags.is_empty() {
        return None;
    }
    let list = browser.sidebar_tags.list(&browser.known_tags);
    let searched = browser.active_search().map(|search| &search.filters);
    let mut section = Column::new()
        .spacing(SIDEBAR_ROW_SPACING)
        .push(tags_header(list.color_row.is_some()));
    if let Some((used, only)) = &list.color_row {
        section = section.push(color_row(used, *only));
    }
    for tree_row in &list.rows {
        let filter = list.filter(tree_row);
        let in_search = searched.is_some_and(|filters| filters.requires_tag(&filter));
        section = section.push(tag_row(tree_row, filter, in_search));
    }
    Some(section.into())
}

/// `[缩进][圆点][名字][箭头]`。箭头和标题旁的那个同样式、同一条竖线上；当前搜索用着的行是选中样子。
fn tag_row(tree_row: &TagTreeRow, filter: TagFilter, in_search: bool) -> Element<'static, Message> {
    let mut label = row![
        container(tag_color_cluster(&tree_row.colors)).center_x(Length::Fixed(MENU_ICON_SIZE)),
        container(ellipsized_with_full_text(tree_row.label.clone(), BODY_SIZE)).width(Length::Fill),
    ]
    .spacing(SIDEBAR_LABEL_SPACING)
    .align_y(Alignment::Center)
    .padding(Padding::ZERO.left(tree_row.depth as f32 * LEVEL_INDENT));
    let mut padding = Padding::from([0.0, SIDEBAR_ROW_PADDING_X]);
    if tree_row.fold != TagFold::Leaf {
        label = label.push(fold_button(tree_row));
        padding = padding.right(0.0);
    }
    button(
        container(label)
            .height(Length::Fill)
            .align_y(Vertical::Center),
    )
    .on_press(Message::Tags(TagMessage::SidebarTagOpened(filter)))
    .padding(padding)
    .height(Length::Fixed(SIDEBAR_ROW_HEIGHT))
    .width(Length::Fill)
    .style(sidebar_choice_style(in_search))
    .into()
}

fn fold_button(tree_row: &TagTreeRow) -> Element<'static, Message> {
    button(chevron(tree_row.fold == TagFold::Unfolded))
        .on_press(Message::Tags(TagMessage::SidebarTagFoldToggled(
            tree_row.key.clone(),
        )))
        .padding([2, 5])
        .style(icon_button_style)
        .into()
}

/// 向右的箭头，展开时朝下。
fn chevron(open: bool) -> iced::widget::Svg<'static, Theme> {
    let turn = if open {
        std::f32::consts::FRAC_PI_2
    } else {
        0.0
    };
    themed_icon(IconSymbol::ChevronRight, IconTone::Normal, MENU_ICON_SIZE)
        .rotation(Rotation::Floating(Radians(turn)))
}

/// 标题和网络那一组一样右边一个小按钮；箭头展开时朝下。
fn tags_header(colors_shown: bool) -> Element<'static, Message> {
    row![
        container(section_label_text(tr!("Tags")))
            .padding([0.0, SIDEBAR_ROW_PADDING_X])
            .width(Length::Fill),
        button(chevron(colors_shown))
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
            .style(sidebar_choice_style(only == Some(color)));
        tooltip(dot, tooltip_bubble(color.label()), TooltipPosition::Bottom)
    }))
    .spacing(SIDEBAR_ROW_SPACING)
    .padding([0.0, indent])
    .height(Length::Fixed(SIDEBAR_ROW_HEIGHT))
    .align_y(Alignment::Center)
    .into()
}

/// 挑中的（颜色排里挑的颜色、当前搜索用着的标签）是选中样子，其余悬停时浅浅一层。
fn sidebar_choice_style(picked: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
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
            text_color: surface
                .text_color
                .unwrap_or_else(|| theme.extended_palette().background.base.text),
            border: surface.border,
            ..button::Style::default()
        }
    }
}
