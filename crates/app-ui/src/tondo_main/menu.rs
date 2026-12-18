//! 文件区的右键菜单：行和 iced 版是同一份（`context_menu_rows`），点了发的消息也一样。

use tondo_ui::{menu_item, separator, MenuItem};

use super::MainShell;
use crate::context_menu_rows::{MenuRow, MenuRowKind, RowMark};

pub(super) fn file_menu(shell: &MainShell) -> Vec<MenuItem<MainShell>> {
    let mut items = Vec::new();
    let mut section = None;
    for row in shell.browser.list_menu_rows() {
        // 同一段的挨在一起，段和段之间一道线。
        if section.is_some_and(|section| section != row.section) {
            items.push(separator());
        }
        section = Some(row.section);
        items.push(item(shell, row));
    }
    items
}

fn item(shell: &MainShell, row: MenuRow) -> MenuItem<MainShell> {
    let mut item = menu_item(row.label).checked(row.mark == RowMark::Checked);
    if let Some(symbol) = row.icon {
        item = item.icon(shell.pictures.symbol(symbol));
    }
    match row.kind {
        MenuRowKind::Action(message) => {
            item.on_press(move |shell: &mut MainShell| shell.dispatch(message.clone()))
        }
        MenuRowKind::Submenu { members, .. } => item.submenu(
            members
                .into_iter()
                .map(|member| self::item(shell, member))
                .collect(),
        ),
    }
}
