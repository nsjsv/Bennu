//! 分栏以外的几种看法共有的一半：同一份行流里的一项一项是谁、选中了哪些、怎么打开、拖走、放进来、就地展开。一项长什么样
//! 各自画。

use std::path::Path;
use std::rc::Rc;

use bennu_tondo::entry_parts::arrow_tag;
use tondo_ui::{List, Selection};

use super::files::{
    chosen, drops_into_folders, folder, follows_hover, opening, opens_on_middle_press,
    rows_take_files,
};
use super::over_files::covered_below;
use super::MainShell;
use crate::app::panes::BrowserPaneView;
use crate::app::FileBrowser;
use crate::list_cell_text::place_in_order;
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
            let items = dragged.item_targets(pane_shown(shell, pane), selection.ranges());
            shell.drag_out(|browser| browser.drag_from_pane(pane, items))
        });
    let list = list.covered_below(covered_below(browser, pane));
    let pressed = Rc::clone(items);
    let list = opens_on_middle_press(list, location, pane, move |shell: &MainShell, item| {
        pressed.item_entry(pane_shown(shell, pane), item)
    });
    let pointed = Rc::clone(items);
    let list = follows_hover(list, browser, pane, move |shell: &MainShell, item| {
        let entry = pointed.entry_shown_at(pane_shown(shell, pane), item)?;
        Some(entry.path().to_path_buf())
    });
    // 搜到的照搜索给的先后，说不出拖到哪了。
    let list = match location.search() {
        Some(_) => list,
        None => {
            let (beside, field) = (Rc::clone(items), browser.root_sort(location).field);
            list.scroll_says(move |shell: &MainShell, item| {
                let entry = beside.entry_shown_at(pane_shown(shell, pane), item)?;
                place_in_order(entry, field)
            })
        }
    };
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

/// `list` 里的文件夹能就地展开（分栏、画廊以外的）。
pub(super) fn unfolding(
    list: List<MainShell>,
    browser: &FileBrowser,
    pane: BrowserPaneId,
    items: &Rc<ListRowLayout>,
) -> List<MainShell> {
    let location = &browser.pane_tab(pane).location;
    if !location.expands_entries_in_place() {
        return list;
    }
    let (shape, toggled, arrows) = (Rc::clone(items), Rc::clone(items), Rc::clone(items));
    list.outline(
        move |shell: &MainShell, item| shape.item_branch(pane_shown(shell, pane), item),
        move |shell: &mut MainShell, item| {
            let directory = toggled.item_path(pane_shown(shell, pane), item);
            let directory = Path::to_path_buf(directory);
            shell.dispatch(Message::ListDirectoryToggled(pane, directory));
        },
    )
    .arrows_fly_as(move |shell: &MainShell, item| {
        arrow_tag(pane, arrows.item_path(pane_shown(shell, pane), item))
    })
}

/// 按组分开，写着组名。
pub(super) fn grouped(list: List<MainShell>, items: &ListRowLayout) -> List<MainShell> {
    let groups = items.item_groups(&tr!("Folders"));
    match groups.is_empty() {
        true => list,
        false => list.groups(groups),
    }
}

/// 同 [`grouped`]，右边还有一列索引（竖着滚的）。
pub(super) fn grouped_with_rail(list: List<MainShell>, items: &ListRowLayout) -> List<MainShell> {
    // 索引栏按组头列，最前面那段没有组头的文件夹不在栏上：栏上第一格是它后面那组。
    let skipped = (items.item_groups("").len()).saturating_sub(items.rail_entries().len());
    let rail = items.rail_entries().iter().enumerate();
    let rail: Vec<(usize, String)> = rail
        .map(|(index, entry)| (skipped + index, entry.index_label.clone()))
        .collect();
    let list = grouped(list, items);
    match rail.is_empty() {
        true => list,
        false => list.group_rail(rail),
    }
}
