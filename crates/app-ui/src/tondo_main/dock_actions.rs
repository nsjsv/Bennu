//! 停靠栏里的快捷操作：对选中的能做的转换、压缩、解压和自定义动作，一行一个，点了就做；行和右键菜单里的是同一份
//! （`quick_action_rows`）。菜单里收进子菜单的在这里摊开，子菜单名是一行小标题。

use tondo_ui::{
    container, context_menu, fill, gathering, icon, item, row, scroll, space, text, Align, Element,
    TextSize, Tone,
};

use super::dock::dock_menu;
use super::MainShell;
use crate::app::main_window_preview::PANEL_CONTENT_PADDING;
use crate::context_menu_rows::{quick_action_rows, MenuRow, MenuRowKind};
use crate::model::Message;

/// 一行多高、图标多大、图标和字隔多远、行里两头留多少（逻辑像素）。
const ROW_HEIGHT: f32 = 32.0;
const ICON: f32 = 16.0;
const ICON_GAP: f32 = 10.0;
const ROW_INSET: f32 = 8.0;

pub(super) fn actions(shell: &MainShell) -> Element<MainShell> {
    let browser = &shell.browser;
    let rows = browser
        .quick_actions
        .menu()
        .map(|menu| quick_action_rows(menu, &browser.user_config().context_menus))
        .unwrap_or_default();
    let mut lines: Vec<Element<MainShell>> = Vec::new();
    for menu_row in &rows {
        match &menu_row.kind {
            MenuRowKind::Action(message) => lines.push(action(shell, menu_row, message)),
            MenuRowKind::Toggle { .. }
            | MenuRowKind::TagDots(_)
            | MenuRowKind::Buttons { .. }
            | MenuRowKind::Note => {
                unreachable!("快捷操作里没有勾上、去掉的行，也没有标签、横按钮")
            }
            MenuRowKind::Submenu { members, .. } => {
                let label = text(menu_row.label.clone())
                    .size(TextSize::Caption)
                    .tone(Tone::Muted);
                let label = container(label).padding(tondo_ui::Edges::symmetric(6.0, ROW_INSET));
                lines.push(Element::from(label).key(("小标题", &menu_row.label)));
                lines.extend(members.iter().map(|member| {
                    let message = member.press_message().expect("子菜单里都是能点的");
                    action(shell, member, message)
                }));
            }
        }
    }
    if lines.is_empty() {
        let nothing = text(tr!("No quick actions for these items")).tone(Tone::Muted);
        lines.push(Element::from(nothing).key("没有"));
    }
    let content = container(gathering(lines).gap(2.0))
        .padding(PANEL_CONTENT_PADDING)
        .width(fill());
    context_menu(scroll(content), dock_menu).into()
}

/// 能点的一行：图标（没有时空着，字照样对齐）、名字。
fn action(shell: &MainShell, menu_row: &MenuRow, message: &Message) -> Element<MainShell> {
    let mark: Element<MainShell> = match menu_row.icon {
        Some(symbol) => icon(shell.pictures.symbol(symbol)).size(ICON).into(),
        None => space(ICON, 0).into(),
    };
    let message = message.clone();
    let line = item(
        row![mark, space(ICON_GAP, 0), text(menu_row.label.clone())]
            .align(Align::Center)
            .padding(tondo_ui::Edges {
                left: ROW_INSET,
                right: ROW_INSET,
                ..tondo_ui::Edges::ZERO
            })
            .width(fill())
            .height(ROW_HEIGHT),
    )
    .on_press(move |shell: &mut MainShell| shell.dispatch(message.clone()));
    Element::from(line).key(&menu_row.label)
}
