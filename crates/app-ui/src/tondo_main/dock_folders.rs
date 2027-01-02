//! 停靠栏里的文件夹树：只列文件夹，跟着当前目录展开，当前目录那一行是选中的样子。点一行（上下键走到一行）当前
//! 窗格去那里，中键在新标签里开；小箭头、← → 展开收起；拖着文件停在一行上放进那个文件夹。右键在栏的菜单后面多一项「只限主目录」。

use std::path::PathBuf;
use std::rc::Rc;

use bennu_preview::entry_icons::path_entry_icon;
use file_core::FileKind;
use tondo::DragOrigin;
use tondo_ui::{
    container, context_menu, fill, list, row, separator, space, text, Align, Branch, Edges,
    Element, Fold, MenuItem, Selection, Tone,
};

use super::dock::dock_menu;
use super::files::folder_takes;
use super::MainShell;
use crate::app::folder_tree::FolderTreeMessage;
use crate::folder_tree::{Expander, FOLDER_ROW_HEIGHT};
use crate::model::{FileDropTarget, Message};

const ICON: f32 = 18.0;
const ICON_GAP: f32 = 8.0;
const INSET: f32 = 6.0;

/// 树里的一行，画这一回的时候从状态机抄下来：列表按行号来要，一回里不变。
struct Folder {
    path: PathBuf,
    name: String,
    branch: Branch,
}

pub(super) fn folders(shell: &MainShell) -> Element<MainShell> {
    let browser = &shell.browser;
    let Some(tree) = &browser.folder_tree else {
        return space(fill(), fill()).into();
    };
    let rows: Rc<[Folder]> = tree
        .rows()
        .iter()
        .map(|row| Folder {
            path: row.path.to_path_buf(),
            name: row.name.to_owned(),
            branch: Branch {
                depth: row.depth,
                fold: match row.expander {
                    Expander::Empty => Fold::Leaf,
                    Expander::Collapsed => Fold::Closed,
                    Expander::Expanded | Expander::Loading => Fold::Open,
                },
            },
        })
        .collect();
    let current = browser
        .tab()
        .current_directory()
        .and_then(|current| rows.iter().position(|folder| folder.path == current));
    let selection = current.map(Selection::only).unwrap_or_default();
    let (drawn, shapes, toggled, chosen, pressed, takes, dropped) = (
        Rc::clone(&rows),
        Rc::clone(&rows),
        Rc::clone(&rows),
        Rc::clone(&rows),
        Rc::clone(&rows),
        Rc::clone(&rows),
        rows,
    );
    let pane = browser.active_pane_id();
    let tree = list(
        drawn.len(),
        FOLDER_ROW_HEIGHT,
        move |shell: &MainShell, index| folder_row(shell, &drawn[index], current == Some(index)),
    )
    .outline(
        move |_: &MainShell, index| shapes[index].branch,
        move |shell: &mut MainShell, index| {
            let path = toggled[index].path.clone();
            shell.dispatch(Message::FolderTree(FolderTreeMessage::ExpanderPressed(
                path,
            )));
        },
    )
    .selection(selection)
    .on_select(move |shell: &mut MainShell, selection: Selection| {
        if let Some(index) = selection.cursor() {
            shell.dispatch(Message::NavigateTo(chosen[index].path.clone()));
        }
    })
    .on_middle_press(move |shell: &mut MainShell, index| {
        shell.dispatch(Message::OpenDirectoryFromMiddleClick(
            pane,
            pressed[index].path.clone(),
        ));
    })
    .drop_into(
        move |shell: &MainShell, index, origin: DragOrigin| {
            Some(folder_takes(shell, takes[index].path.clone(), origin))
        },
        move |shell: &mut MainShell, index, content, origin| {
            let target = FileDropTarget::Directory(dropped[index].path.clone());
            shell.dispatch(Message::Dropped(target, content, origin));
        },
    );
    let tree = container(tree)
        .padding(Edges {
            left: INSET,
            right: INSET,
            top: INSET,
            bottom: INSET,
        })
        .width(fill())
        .height(fill());
    context_menu(tree, folders_menu).into()
}

/// 一行：文件夹图标（展开着的是打开的样子）、名字。
fn folder_row(shell: &MainShell, folder: &Folder, selected: bool) -> Element<MainShell> {
    let browser = &shell.browser;
    let icon = path_entry_icon(
        browser.user_config().file_icon_style,
        FileKind::Directory,
        &folder.path,
    );
    let icon = match folder.branch.fold {
        Fold::Open => icon.opened(),
        Fold::Closed | Fold::Leaf => icon,
    };
    let tone = match selected {
        true => Tone::OnAccentSoft,
        false => Tone::Text,
    };
    row![
        shell.pictures.entry_icon(icon, browser.is_dark(), ICON),
        space(ICON_GAP, 0),
        container(text(folder.name.clone()).tone(tone)).width(fill()),
    ]
    .align(Align::Center)
    .padding(Edges {
        right: INSET,
        ..Edges::ZERO
    })
    .width(fill())
    .into()
}

fn folders_menu(shell: &MainShell) -> Vec<MenuItem<MainShell>> {
    let mut items = dock_menu(shell);
    items.push(separator());
    items.push(
        tondo_ui::menu_item(tr!("Limit to Home Folder"))
            .checked(shell.browser.user_config().folder_tree_limit_to_home)
            .on_press(|shell: &mut MainShell| {
                shell.dispatch(Message::FolderTree(FolderTreeMessage::LimitToHomeToggled));
            }),
    );
    items
}
