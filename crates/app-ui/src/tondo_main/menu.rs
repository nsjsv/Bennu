//! 文件区的右键菜单：有哪些行由 `context_menu_rows` 定，这里只画。回收站里是另一套（恢复、永久删除、属性、清空
//! 回收站），项和顺序照设置里摆的。

use std::path::Path;

use bennu_theme::icons::IconSymbol;
use file_core::Tag;
use tondo::{Key, KeyInput};
use tondo_ui::{
    context_menu, menu_buttons, menu_dot, menu_dots, menu_item, row_button, separator, ContextMenu,
    Element, MenuDot, MenuItem, RowButton, Selection,
};

use super::entry_items::selection_shown;
use super::files::chosen;
use super::MainShell;
use crate::app::tags::{TagMessage, TagPresence};
use crate::context_menu_rows::{MenuRow, MenuRowKind};
use crate::model::{
    BrowserLocation, BrowserPaneId, FilePropertiesMessage, Message, RememberedPlace, TrashMenuItem,
};
use crate::shortcuts::LetterMode;
use crate::tondo_theme::tag_dot;

/// 在 `content` 上按右键（或者按菜单键）弹出对着选中的那几个的菜单；没有选中的是 `blank` 这个文件夹本身的。
pub(super) fn with_file_menu(
    content: impl Into<Element<MainShell>>,
    blank: Option<&Path>,
) -> Element<MainShell> {
    file_menu(content, blank).on_open(menu_opened).into()
}

/// 画廊的大图上按右键：菜单对着它画的第 `item` 项；它在选中的里面时对着选中的那几个，和右键按在底下那条的它上面一样。
pub(super) fn with_picture_menu(
    content: impl Into<Element<MainShell>>,
    pane: BrowserPaneId,
    item: usize,
) -> Element<MainShell> {
    file_menu(content, None)
        .on_open(move |shell: &mut MainShell| {
            let selection = selection_shown(shell.browser.list_selection(pane));
            let target = match selection.contains(item) {
                true => selection.focused_on(item),
                false => Selection::only(item),
            };
            chosen(move |items| Message::MenuTargeted(pane, None, items))(shell, target);
            menu_opened(shell);
        })
        .into()
}

fn file_menu(
    content: impl Into<Element<MainShell>>,
    blank: Option<&Path>,
) -> ContextMenu<MainShell> {
    let blank = blank.map(Path::to_path_buf);
    context_menu(content, move |shell: &MainShell| {
        if shell.browser.tab().location == BrowserLocation::Trash {
            return trash_menu(shell);
        }
        items(shell, shell.browser.list_menu_rows(blank.as_deref()))
    })
    .on_close(|shell: &mut MainShell| shell.dispatch(Message::FileMenuClosed))
    .keys(letter_arrows)
}

fn menu_opened(shell: &mut MainShell) {
    if shell.browser.tab().location != BrowserLocation::Trash {
        shell.dispatch(Message::FileMenuOpened);
    }
}

/// vim 方式下 h j k l 在菜单里是方向键；别的方式里打字跳到以它开头的那一项。
fn letter_arrows(shell: &MainShell, input: &KeyInput) -> Option<Key> {
    if shell.browser.user_config().letter_mode != LetterMode::Vim {
        return None;
    }
    match input.text.as_deref()? {
        "h" => Some(Key::Left),
        "j" => Some(Key::Down),
        "k" => Some(Key::Up),
        "l" => Some(Key::Right),
        _ => None,
    }
}

/// 同一段的挨在一起，段和段之间一道线。
fn items(shell: &MainShell, rows: Vec<MenuRow>) -> Vec<MenuItem<MainShell>> {
    let mut items = Vec::with_capacity(rows.len());
    let mut section = None;
    for row in rows {
        if section.is_some_and(|section| section != row.section) {
            items.push(separator());
        }
        section = Some(row.section);
        items.push(item(shell, row));
    }
    items
}

fn item(shell: &MainShell, row: MenuRow) -> MenuItem<MainShell> {
    let mut item = menu_item(row.label.as_str());
    if let Some(symbol) = row.icon {
        item = item.icon(shell.pictures.symbol(symbol));
    }
    let keys = row
        .shortcut
        .and_then(|target| shell.browser.keymap().keys(target).first().copied());
    if let Some(keys) = keys {
        item = item.shortcut(keys.display_label());
    }
    match row.kind {
        MenuRowKind::Action(message) => item.on_press(acts(message)),
        MenuRowKind::Toggle { checked, message } => item.checked(checked).on_toggle(sends(message)),
        MenuRowKind::TagDots(tags) => {
            menu_dots(row.label, tags.into_iter().map(favorite_dot).collect())
        }
        MenuRowKind::Buttons { buttons, named } => {
            let buttons = buttons.into_iter().map(|row| button(shell, row));
            menu_buttons(row.label, buttons.collect()).named(named)
        }
        MenuRowKind::Note => item,
        MenuRowKind::Submenu { on_press, members } => {
            let item = item.submenu(items(shell, members));
            match on_press {
                Some(message) => item.on_press(acts(message)),
                None => item,
            }
        }
    }
}

/// 最上面那排里的一个：图标、名字、做的事、子菜单都是那一行的。
fn button(shell: &MainShell, row: MenuRow) -> RowButton<MainShell> {
    let message = row.press_message().expect("放得上来的都有事做").clone();
    let icon = row.icon.expect("放得上来的都有图标");
    let members = items(shell, row.members().to_vec());
    row_button(shell.pictures.symbol(icon), row.label, acts(message)).submenu(members)
}

/// 常用标签的一个圆点：选中的都有的打勾，只有一部分有的画横。
fn favorite_dot((tag, presence): (Tag, TagPresence)) -> MenuDot<MainShell> {
    let name = tag.name.as_str().to_owned();
    let toggled = Message::Tags(TagMessage::MenuTagToggled(tag.clone()));
    let dot = menu_dot(tag_dot(tag.color), name, sends(toggled));
    match presence {
        TagPresence::All => dot.checked(true),
        TagPresence::Some => dot.mixed(),
        TagPresence::None => dot,
    }
}

/// 点了菜单里的一项：菜单对着的那几个这才成了选中的，再做这件事。
fn acts(message: Message) -> impl Fn(&mut MainShell) + 'static {
    move |shell: &mut MainShell| {
        shell.dispatch(Message::FileMenuActed);
        shell.dispatch(message.clone());
    }
}

fn sends(message: Message) -> impl Fn(&mut MainShell) + 'static {
    move |shell: &mut MainShell| shell.dispatch(message.clone())
}

/// 回收站里按右键：选中的就是菜单对着的（菜单开着时借用选中，见 `app::menu_target`）；对着东西时才有恢复、
/// 永久删除、属性，对着空白处时才有排序、分组、显示方式。
fn trash_menu(shell: &MainShell) -> Vec<MenuItem<MainShell>> {
    let tab = shell.browser.tab();
    let target = tab
        .selected
        .as_deref()
        .or_else(|| tab.selected_paths.iter().next());
    let action = |item: TrashMenuItem, symbol: IconSymbol, message: Message| {
        menu_item(item.label())
            .icon(shell.pictures.symbol(symbol))
            .on_press(acts(message))
    };
    let mut items: Vec<_> = shell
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
        .collect();
    if target.is_none() {
        // 「清空回收站」能在设置里关掉，那时怎么看的那几项就在最前面。
        if !items.is_empty() {
            items.push(separator());
        }
        let rows = shell.browser.display_menu_rows(&RememberedPlace::Trash);
        items.extend(rows.into_iter().map(|row| item(shell, row)));
    }
    items
}
