//! 列表、图标网格、画廊共有的一半：同一份行流里的一项一项是谁、选中了哪些、怎么打开、拖走、放进来、就地展开。一项长什么样
//! 各自画。

use std::path::Path;
use std::rc::Rc;

use tondo_ui::{List, Selection};

use super::files::{
    chosen, drops_into_folders, folder, follows_hover, opening, opens_on_middle_press,
    rows_take_files,
};
use super::MainShell;
use crate::app::panes::BrowserPaneView;
use crate::app::FileBrowser;
use crate::model::{BrowserPaneId, ListSelection, Message};
use crate::transfer_placeholder_view::{ItemKeys, ListRowLayout};

pub(super) fn pane_shown(shell: &MainShell, pane: BrowserPaneId) -> BrowserPaneView<'_> {
    let browser = &shell.browser;
    browser.pane_view(pane).expect("画的窗格都是现在有的")
}

/// 状态机给的选中换成列表认的样子。
pub(super) fn selection_shown(chosen: ListSelection) -> Selection {
    Selection::new(chosen.ranges, chosen.anchor, chosen.cursor)
}

/// `list` 一项一项画的是 `items`。
pub(super) fn of_entries(
    list: List<MainShell>,
    browser: &FileBrowser,
    pane: BrowserPaneId,
    items: &Rc<ListRowLayout>,
) -> List<MainShell> {
    let view = browser.pane_view(pane).expect("画的窗格都是现在有的");
    let location = view.location;
    let keys = Rc::new(ItemKeys::new(Rc::clone(items), view));
    let positions = Rc::clone(&keys);
    let items_chosen = move |items| Message::ListSelectionChosen(pane, items);
    let (opened, dragged) = (Rc::clone(items), Rc::clone(items));
    let list = match browser.pane_tab(pane).lists_everything() {
        true => list.complete(),
        false => list,
    };
    let list = list
        .order(
            move |item| keys.key(item),
            move |key| positions.position(key),
        )
        .inert(items.inert_items())
        .selection(selection_shown(browser.list_selection(pane)))
        .on_select(chosen(items_chosen))
        .menu_on(selection_shown(browser.list_menu_target(pane)))
        .on_menu_target(chosen(move |items| {
            Message::MenuTargeted(pane, None, items)
        }))
        .on_activate(move |shell: &mut MainShell, item| {
            let opened = opening(opened.item_entry(pane_shown(shell, pane), item));
            shell.dispatch(opened);
        })
        .drag(move |shell: &mut MainShell, selection: &Selection| {
            let view = pane_shown(shell, pane);
            let paths = selection.iter().map(|item| dragged.item_path(view, item));
            let paths = paths.map(Path::to_path_buf).collect();
            shell.browser.drag_from_pane(pane, paths)
        });
    let pressed = Rc::clone(items);
    let list = opens_on_middle_press(list, location, pane, move |shell: &MainShell, item| {
        pressed.item_entry(pane_shown(shell, pane), item)
    });
    let pointed = Rc::clone(items);
    let list = follows_hover(list, browser, pane, move |shell: &MainShell, item| {
        let entry = pointed.entry_shown_at(pane_shown(shell, pane), item)?;
        Some(entry.path().to_path_buf())
    });
    match rows_take_files(location) {
        true => {
            let (folders, nested) = (Rc::clone(items), Rc::clone(items));
            drops_into_folders(list, pane, move |shell: &MainShell, item| {
                folder(folders.item_entry(pane_shown(shell, pane), item))
            })
            .drop_counts_as(move |shell: &MainShell, item| {
                nested.item_a_drop_lands_on(pane_shown(shell, pane), item)
            })
        }
        false => list,
    }
}

/// 往下排的 `list` 里文件夹能就地展开、按组分开（列表、图标网格）。
pub(super) fn unfolding_in_groups(
    list: List<MainShell>,
    browser: &FileBrowser,
    pane: BrowserPaneId,
    items: &Rc<ListRowLayout>,
) -> List<MainShell> {
    let location = &browser.pane_tab(pane).location;
    let list = match location.expands_entries_in_place() {
        true => {
            let (shape, toggled) = (Rc::clone(items), Rc::clone(items));
            list.outline(
                move |shell: &MainShell, item| shape.item_branch(pane_shown(shell, pane), item),
                move |shell: &mut MainShell, item| {
                    let directory = toggled.item_path(pane_shown(shell, pane), item);
                    let directory = Path::to_path_buf(directory);
                    shell.dispatch(Message::ListDirectoryToggled(pane, directory));
                },
            )
        }
        false => list,
    };
    let groups = items.item_groups(&tr!("Folders"));
    // 索引栏按组头列，最前面那段没有组头的文件夹不在栏上：栏上第一格是它后面那组。
    let skipped = groups.len().saturating_sub(items.rail_entries().len());
    let rail: Vec<(usize, String)> = items
        .rail_entries()
        .iter()
        .enumerate()
        .map(|(index, entry)| (skipped + index, entry.index_label.clone()))
        .collect();
    match groups.is_empty() {
        true => list,
        false => list.groups(groups).group_rail(rail),
    }
}
