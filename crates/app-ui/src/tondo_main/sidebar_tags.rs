//! 侧栏的「标签」一组，照 iced 版：搜索服务索引到的标签按名字分层排成树（`bennu_sidebar::tag_tree_rows`），同名不同色
//! 合成一行、圆点交叠成一簇；点一行打开带着这一支标签的文件和文件夹（Ctrl+点加进当前搜索，状态机按按着的键办）；
//! 有下层的行右边一个箭头展开、收起。小标题右边的箭头横着摆出用到的颜色，点一个只列这个颜色的标签。一个标签都
//! 没有（或服务没运行）时不画这一组。行是导航里应用自己画的行（`section_row`），和项一样高；当前搜索用着的那一行、
//! 挑中的颜色垫着选中的底。

use std::iter;

use bennu_sidebar::{TagFold, TagTreeRow};
use file_core::TagColor;
use file_search::TagFilter;
use tondo_ui::{
    container, dots, fill, icon_button, item, row, space, text, tooltip, Align, Corner, Edges,
    Element, Icon, Nav, Tone,
};

use super::super::MainShell;
use super::Place;
use crate::app::tags::TagMessage;
use crate::model::Message;
use crate::tags::TagColorLook;
use crate::tondo_theme::tag_dot;

/// 和导航的项对齐（逻辑像素）：离左边多远、图标那一格多宽、图标和名字隔多远。下一层往里缩一个图标加间隔，
/// 下层的圆点对齐上层名字的起点（和 iced 版一样）。
const INSET: f32 = 16.0;
const ICON: f32 = 20.0;
const ICON_GAP: f32 = 12.0;
const LEVEL_INDENT: f32 = ICON + ICON_GAP;
/// 一簇最多几个点（和 iced 版一样）。
const CLUSTER_DOTS: usize = 3;
/// 颜色那一排一个颜色点的范围多大。
const COLOR_BUTTON: f32 = 28.0;

pub(super) fn tags(
    shell: &MainShell,
    sidebar: Nav<MainShell, Option<Place>>,
) -> Nav<MainShell, Option<Place>> {
    let browser = &shell.browser;
    if browser.known_tags.is_empty() {
        return sidebar;
    }
    let list = browser.sidebar_tags.list(&browser.known_tags);
    let searched = browser.active_search().map(|search| &search.filters);
    let colors = icon_button(chevron(list.color_row.is_some()))
        .on_press(|shell: &mut MainShell| send(shell, TagMessage::SidebarColorsToggled));
    let mut sidebar = sidebar
        .section(tr!("Tags"), iter::empty::<(String, Icon, Option<Place>)>())
        .section_action(colors);
    if let Some((used, only)) = &list.color_row {
        sidebar = sidebar.section_row(color_row(used, *only));
    }
    for tree_row in &list.rows {
        let filter = list.filter(tree_row);
        let in_search = searched.is_some_and(|filters| filters.requires_tag(&filter));
        sidebar = sidebar.section_row(tag_row(tree_row, filter, in_search));
    }
    sidebar
}

/// `[缩进][一簇圆点][名字][箭头]`：箭头和小标题旁的那个同样子、在同一条竖线上。
fn tag_row(tree_row: &TagTreeRow, filter: TagFilter, in_search: bool) -> Element<MainShell> {
    let cluster = tree_row
        .colors
        .iter()
        .take(CLUSTER_DOTS)
        .map(|color| tag_dot(*color))
        .collect();
    let mut line = vec![
        space(tree_row.depth as f32 * LEVEL_INDENT, 0).into(),
        container(dots(cluster))
            .width(ICON)
            .align_x(Align::Center)
            .into(),
        space(ICON_GAP, 0).into(),
        text(tree_row.label.clone()).width(fill()).into(),
    ];
    if tree_row.fold != TagFold::Leaf {
        let key = tree_row.key.clone();
        line.push(
            icon_button(chevron(tree_row.fold == TagFold::Unfolded))
                .on_press(move |shell: &mut MainShell| {
                    send(shell, TagMessage::SidebarTagFoldToggled(key.clone()));
                })
                .into(),
        );
    }
    let content = row(line)
        .align(Align::Center)
        .padding(Edges {
            left: INSET,
            right: INSET / 2.0,
            ..Edges::ZERO
        })
        .width(fill())
        .height(fill());
    item(picked(content.into(), in_search))
        .on_press(move |shell: &mut MainShell| {
            send(shell, TagMessage::SidebarTagOpened(filter.clone()));
        })
        .into()
}

/// 用到的颜色排一排，第一个和下面标签行的圆点对齐；挑中的那个垫着选中的底，鼠标停上去说是什么颜色。
fn color_row(used: &[TagColor], only: Option<TagColor>) -> Element<MainShell> {
    let colors = used
        .iter()
        .map(|&color| {
            let dot = container(dots(vec![tag_dot(color)]))
                .width(COLOR_BUTTON)
                .height(COLOR_BUTTON)
                .align_x(Align::Center)
                .align_y(Align::Center);
            let pressed = item(picked(dot.into(), only == Some(color))).on_press(
                move |shell: &mut MainShell| {
                    send(shell, TagMessage::SidebarColorPicked(color));
                },
            );
            tooltip(pressed, color.label()).into()
        })
        .collect();
    row(colors)
        .gap(2.0)
        .align(Align::Center)
        .padding(Edges {
            left: INSET - (COLOR_BUTTON - ICON) / 2.0,
            ..Edges::ZERO
        })
        .width(fill())
        .height(fill())
        .into()
}

/// 挑中的垫着选中的底。
fn picked(content: Element<MainShell>, picked: bool) -> Element<MainShell> {
    let content = container(content).corner(Corner::Control);
    match picked {
        true => content.background(Tone::AccentSoft).into(),
        false => content.into(),
    }
}

/// 向右的箭头，展开时朝下。
fn chevron(open: bool) -> Icon {
    match open {
        true => Icon::ChevronDown,
        false => Icon::ChevronRight,
    }
}

fn send(shell: &mut MainShell, message: TagMessage) {
    shell.dispatch(Message::Tags(message));
}
