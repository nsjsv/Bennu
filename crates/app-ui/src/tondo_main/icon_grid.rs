//! 大图：图标网格，一格一个根层条目，分组时各组前面网格自己画组名。

use std::ops::Range;
use std::path::Path;
use std::rc::Rc;

use bennu_tondo::entry_parts::{entry_part, EntryPart};
use tondo_ui::{
    column, container, grid, row, text, Align, Element, List, Selection, TextSize, Tone,
};

use super::files::{
    carried, chosen, drops_into_folders, entry_icon, folder, follows_hover, item_order, name,
    opening, opens_on_middle_press, placeholder_icon, rows_take_files, selection_shown, tag_dots,
    with_transfer,
};
use super::{entry_marks, MainShell};
use crate::app::placed_items::PlacedItem;
use crate::app::FileBrowser;
use crate::model::{BrowserPaneId, Message};
use crate::transfer_placeholders::TransferPlaceholder;

/// 图标网格一格一个根层条目（不展开）；分组时格子按组排，和条目的顺序不一样，格子、条目的下标按
/// [`PlacedItems`] 换。
pub(super) fn icon_grid(browser: &FileBrowser, pane: BrowserPaneId) -> List<MainShell> {
    let icon_edge = browser.user_config().icons_icon_edge();
    let thumbnail_edge = bennu_theme::icon_grid_geometry::thumbnail_edge(icon_edge);
    let edge = icon_edge as f32;
    let icon_side = (edge * 0.6).round();
    let entries = browser.pane_tab(pane).entries.clone();
    let items = browser.grid_items(pane);
    let built = Rc::clone(&items);
    let (opened, pressed, pointed) = (Rc::clone(&items), Rc::clone(&items), Rc::clone(&items));
    let (dragged_items, folders) = (Rc::clone(&items), Rc::clone(&items));
    let (opened_entries, pointed_entries, folder_entries) =
        (entries.clone(), entries.clone(), entries.clone());
    let cells_chosen = move |cells| Message::GridSelectionChosen(pane, cells);
    let selection = browser.placed_selection(pane, &entries, &items);
    let (key, position) = item_order(&entries, &items);
    let grid = grid(
        items.count(),
        (edge + 28.0, icon_side + 64.0),
        move |shell: &MainShell, item| match built.get(item) {
            PlacedItem::Entry(index, transfer) => grid_cell(
                shell,
                pane,
                index,
                transfer,
                (edge, icon_side),
                thumbnail_edge,
            ),
            PlacedItem::Placeholder(placeholder) => {
                let name = text(placeholder.name.as_str()).tone(Tone::Muted);
                cell(
                    placeholder_icon(shell, placeholder, icon_side),
                    name.into(),
                    edge,
                )
            }
        },
    )
    .order(key, position)
    .inert(items.placeholder_items())
    .on_shown(move |shell: &mut MainShell, shown: Range<usize>| {
        shell.dispatch(Message::GridShown(pane, shown));
    })
    .selection(selection_shown(selection))
    .on_select(chosen(cells_chosen))
    .on_menu_target(chosen(cells_chosen))
    .on_activate(move |shell: &mut MainShell, item| {
        shell.dispatch(opening(&opened_entries[opened.entry(item)]));
    })
    .drag(move |shell: &MainShell, selection: &Selection| {
        carried(
            &shell.browser,
            pane,
            selection
                .iter()
                .map(|item| entries[dragged_items.entry(item)].path()),
        )
    });
    let groups = items.groups(&tr!("Folders"));
    let grid = match groups.is_empty() {
        true => grid,
        false => grid.groups(groups).group_rail(items.rail().to_vec()),
    };
    let location = &browser.pane_tab(pane).location;
    let grid = opens_on_middle_press(grid, location, pane, move |shell: &MainShell, item| {
        &shell.browser.pane_tab(pane).entries[pressed.entry(item)]
    });
    let grid = follows_hover(grid, browser, pane, move |_: &MainShell, item| {
        pointed.path(&pointed_entries, item).map(Path::to_path_buf)
    });
    match rows_take_files(location) {
        true => drops_into_folders(grid, pane, move |_: &MainShell, item| {
            folder(&folder_entries[folders.entry(item)])
        }),
        false => grid,
    }
}

/// 网格里一个条目：图标在上，名字在下。
fn grid_cell(
    shell: &MainShell,
    pane: BrowserPaneId,
    index: usize,
    transfer: Option<&TransferPlaceholder>,
    (edge, icon_side): (f32, f32),
    thumbnail_edge: u32,
) -> Element<MainShell> {
    let tab = shell.browser.pane_tab(pane);
    let entry = &tab.entries[index];
    let tone = match tab.selected_paths.contains_entry(&tab.entries, index) {
        true => Tone::OnAccentSoft,
        false => Tone::Text,
    };
    let part = |part, content| entry_part(pane, entry, part, content);
    let name = part(EntryPart::Name, name(shell, entry, tone));
    let label = match entry_marks::git_mark(shell, entry, TextSize::Body) {
        Some(mark) => row(vec![name, part(EntryPart::GitMark, mark)]).into(),
        None => name,
    };
    let icon = entry_icon(shell, entry, icon_side, thumbnail_edge);
    let icon = entry_marks::with_pending_badge(shell, icon, entry, icon_side);
    let icon = part(EntryPart::Icon, with_transfer(icon, transfer, icon_side));
    // 标签圆点叠在图标右上角：大图的名字下面没地方放。
    let icon = match tag_dots(shell, entry) {
        Some(dots) => {
            let dots = container(part(EntryPart::TagDots, dots))
                .align_x(Align::End)
                .align_y(Align::Start)
                .width(icon_side)
                .height(icon_side);
            tondo_ui::layers(vec![icon, dots.into()]).into()
        }
        None => icon,
    };
    entry_marks::faded_entry(shell, entry, cell(icon, label, edge))
}

fn cell(icon: Element<MainShell>, label: Element<MainShell>, edge: f32) -> Element<MainShell> {
    column![icon, label]
        .gap(8.0)
        .padding(10)
        .align(Align::Center)
        .width(edge + 16.0)
        .into()
}
