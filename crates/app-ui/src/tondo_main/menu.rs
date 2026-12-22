//! 文件区的右键菜单：行和 iced 版是同一份（`context_menu_rows`），点了发的消息也一样。回收站里是另一套（恢复、
//! 永久删除、属性、清空回收站），项和顺序照设置里摆的。

use std::path::Path;

use bennu_theme::icons::IconSymbol;
use tondo_ui::{menu_item, separator, MenuItem};

use super::MainShell;
use crate::context_menu_rows::{MenuRow, MenuRowKind, RowMark};
use crate::model::{BrowserLocation, FilePropertiesMessage, Message, TrashMenuItem};

/// 对着选中的那几个的菜单；没有选中的是 `blank` 这个文件夹本身的。
pub(super) fn file_menu(
    blank: Option<&Path>,
) -> impl Fn(&MainShell) -> Vec<MenuItem<MainShell>> + 'static {
    let blank = blank.map(Path::to_path_buf);
    move |shell: &MainShell| {
        if shell.browser.tab().location == BrowserLocation::Trash {
            return trash_menu(shell);
        }
        let mut items = Vec::new();
        let mut section = None;
        for row in shell.browser.list_menu_rows(blank.as_deref()) {
            // 同一段的挨在一起，段和段之间一道线。
            if section.is_some_and(|section| section != row.section) {
                items.push(separator());
            }
            section = Some(row.section);
            items.push(item(shell, row));
        }
        items
    }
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

/// 回收站里按右键：列表已经先把点到的选上了（点在空白处是清空），选中的就是菜单对着的；对着东西时才有恢复、
/// 永久删除、属性。
fn trash_menu(shell: &MainShell) -> Vec<MenuItem<MainShell>> {
    let tab = shell.browser.tab();
    let target = tab
        .selected
        .as_deref()
        .or_else(|| tab.selected_paths.iter().next());
    let action = |item: TrashMenuItem, symbol: IconSymbol, message: Message| {
        menu_item(item.label())
            .icon(shell.pictures.symbol(symbol))
            .on_press(move |shell: &mut MainShell| shell.dispatch(message.clone()))
    };
    shell
        .browser
        .user_config()
        .context_menus
        .trash_items(target.is_some())
        .into_iter()
        .map(|item| match item {
            TrashMenuItem::Restore => action(item, IconSymbol::ArrowLeft, Message::RestoreSelected),
            TrashMenuItem::DeletePermanently => {
                action(item, IconSymbol::Trash, Message::TrashSelected)
            }
            TrashMenuItem::Properties => {
                let path = target.map(Path::to_path_buf).expect("对着东西时才有属性");
                action(
                    item,
                    IconSymbol::FileText,
                    Message::FileProperties(FilePropertiesMessage::Requested(path)),
                )
            }
            TrashMenuItem::EmptyTrash => {
                action(item, IconSymbol::Trash, Message::EmptyTrashRequested)
            }
        })
        .collect()
}
