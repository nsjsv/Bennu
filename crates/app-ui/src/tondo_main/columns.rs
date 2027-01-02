//! 分栏视图：左边是现在这个文件夹，每点开一个文件夹右边多一栏。一页几栏照设置里「显示几栏」，再多时横着滚，
//! 键盘在的那一栏和它右边开着的那一栏滑到看得见。每栏是一个列表：点、Ctrl 点、Shift 点、框选、上下键由它认，
//! 认完交给状态机；左右键、回车照快捷键表。栏中间的线拖着改宽。

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use bennu_theme::icons::IconSymbol;
use bennu_tondo::entry_looks::MARK_GAP;
use bennu_tondo::entry_parts::{entry_part, EntryPart};
use tondo_ui::{
    awaiting, container, fill, icon, list, row, see_through, space, strip, swap, text, Align, App,
    Edges, Element, List, Selection, TextSize, TextSizes, Tone,
};

use super::entry_items::selection_shown;
use super::entry_line::marked_icon;
use super::files::{
    blank_double_clicked, bound_to_shortcut, chosen, dropped_into, drops_into_folders,
    files_take_keys, follows_hover, no_entries, noted, opens_on_middle_press, pane_focused,
    placeholder_icon, sized_name, tag_dots, WAITING_HINT_DELAY,
};
use super::menu::with_file_menu;
use super::over_files::covered_below;
use super::shown_item::{shown_item, ShownEntry, ShownItem};
use super::view::room_under_rail;
use super::{entry_marks, MainShell};
use crate::app::placed_items::{PlacedItem, PlacedItems};
use crate::app::FileBrowser;
use crate::formatting::{empty_location, hidden_items_label};
use crate::list_cell_text::place_in_order;
use crate::model::{
    BrowserLocation, BrowserPaneId, DirectoryEntrySnapshot, ExpandedDirectoryStatus,
    FileDropTarget, Message,
};
use crate::three_column_view::{column_directories_for_pane, ColumnGeometry};
use crate::thumbnail_cache::COLUMN_THUMBNAIL_EDGE;
use crate::transfer_placeholder_view::ItemKey;

const ICON: f32 = 20.0;
const NAME_GAP: f32 = 8.0;
const CHEVRON: f32 = 14.0;
const INSET: f32 = 6.0;
const COLUMN_INSET: f32 = 8.0;

pub(super) fn columns(shell: &MainShell, pane_id: BrowserPaneId) -> Element<MainShell> {
    let browser = &shell.browser;
    let pane = browser.pane_view(pane_id).expect("画的窗格都是现在有的");
    let directories = column_directories_for_pane(pane);
    // 键盘归活动窗格里选中的那一项所在的栏；什么都没选时归第一栏。
    let active = pane_id == browser.active_pane_id();
    let focused = browser
        .pane_tab(pane_id)
        .selected
        .as_deref()
        .and_then(Path::parent)
        .and_then(|parent| directories.iter().position(|directory| directory == parent))
        .unwrap_or(0);
    let parts = directories
        .iter()
        .enumerate()
        .map(|(index, directory)| {
            let opened = directories.get(index + 1).map(PathBuf::as_path);
            let list = column(
                shell,
                pane.id,
                directory,
                opened,
                active && focused == index,
            );
            // 点了别的文件夹，这一栏换成它的：旧的盖在上面淡掉。还没读到的先留着旧的，不空一下。
            let list = match awaits_entries(browser, pane.id, directory) {
                true => awaiting(list, WAITING_HINT_DELAY).into(),
                false => swap(list.key(directory)).into(),
            };
            // 第一栏左边有窗格留的空，后面的离分隔线也这么远：条纹、选中的底不贴着线。
            match index {
                0 => list,
                _ => container(list)
                    .padding(Edges {
                        left: COLUMN_INSET,
                        ..Edges::ZERO
                    })
                    .width(fill())
                    .height(fill())
                    .into(),
            }
        })
        .collect();
    let shares = (0..directories.len())
        .map(|index| browser.column_page_share(index))
        .collect();
    strip(parts, browser.user_config().visible_column_count, shares)
        .reveal(focused..directories.len())
        .slides_under(room_under_rail(shell, pane_id))
        .rest(beside_columns(pane.id, &directories[directories.len() - 1]))
        .on_resize(|shell: &mut MainShell, column, share| {
            shell.dispatch(Message::ColumnShareDragged(column, share));
        })
        .on_resized(|shell: &mut MainShell, column, share| {
            shell.dispatch(Message::ColumnShareChosen(column, share));
        })
        .into()
}

/// 栏右边空出来的那块：是紧挨着它的最后一栏的空白处，那一栏总在屏上，放进来的看得见落在哪。在这里点一下不动选中的。
fn beside_columns(pane: BrowserPaneId, directory: &Path) -> Element<MainShell> {
    let blank = no_entries(pane)
        .on_select(|_: &mut MainShell, _| {})
        .on_focus(pane_focused(pane));
    column_area(blank, pane, directory)
}

/// 栏里（或者栏旁边）的列表：右键菜单、放进来的文件都对着 `directory`。
fn column_area(list: List<MainShell>, pane: BrowserPaneId, directory: &Path) -> Element<MainShell> {
    let menu_at = directory.to_path_buf();
    let list = list.on_menu_target(chosen(move |rows| {
        Message::MenuTargeted(pane, Some(menu_at.clone()), rows)
    }));
    dropped_into(
        with_file_menu(list, Some(directory)),
        FileDropTarget::Directory(directory.to_path_buf()),
    )
    .into()
}

/// `directory` 那一栏；`opened` 是它右边那一栏开着的文件夹（在这一栏里亮着）。空的、还没读到的也是一个列表
/// （一项都没有），上面压一句为什么空着。
fn column(
    shell: &MainShell,
    pane: BrowserPaneId,
    directory: &Path,
    opened: Option<&Path>,
    focused: bool,
) -> Element<MainShell> {
    let browser = &shell.browser;
    let items = Rc::new(browser.column_items(pane, directory));
    let entries = browser.column_listing(pane, directory).cloned();
    let list = match entries {
        Some(entries) => entry_list(shell, pane, directory, opened, &entries, &items),
        None => no_entries(pane),
    };
    let (at, settled_at) = (directory.to_path_buf(), directory.to_path_buf());
    let list = list
        .on_select(chosen(move |rows| {
            Message::ColumnMarked(pane, at.clone(), rows)
        }))
        .on_settled(move |shell: &mut MainShell, _| {
            shell.dispatch(Message::ColumnChoiceSettled(pane, settled_at.clone()));
        })
        .focused(focused && files_take_keys(shell))
        .on_focus(pane_focused(pane))
        .shortcut_keys(bound_to_shortcut)
        .on_blank_double_click(blank_double_clicked(pane));
    let area = column_area(list, pane, directory);
    let note = match items.count() {
        0 => column_message(browser, pane, directory),
        _ => space(0, 0).into(),
    };
    noted(area, see_through(swap(note).fading_in()))
}

fn entry_list(
    shell: &MainShell,
    pane: BrowserPaneId,
    directory: &Path,
    opened: Option<&Path>,
    entries: &DirectoryEntrySnapshot,
    items: &Rc<PlacedItems>,
) -> List<MainShell> {
    let browser = &shell.browser;
    let density = browser.user_config().columns_view_density.scale();
    let size = density_text(&shell.theme().text, density);
    let geometry = ColumnGeometry::for_level(browser.user_config().columns_view_density);
    let row_height = geometry.entry_scroll_height;
    let selection = column_selection(browser, pane, (entries, items), opened);
    let (rows, built) = (entries.clone(), Rc::clone(items));
    let (opened_entries, opened_items) = (entries.clone(), Rc::clone(items));
    let (dragged_entries, dragged_items) = (entries.clone(), Rc::clone(items));
    let shown_at = directory.to_path_buf();
    let (key, position) = item_order(entries, items);
    let list = list(items.count(), row_height, move |shell: &MainShell, item| {
        let side = (ICON * density).round();
        let shown = match built.get(item) {
            PlacedItem::Entry(index) => {
                let chosen = shell.browser.shown_selected_paths(pane);
                let selected = chosen.contains_entry(&rows, index);
                let sides = (side, COLUMN_THUMBNAIL_EDGE);
                ShownItem::entry(shell, &rows[index], selected, sides)
            }
            PlacedItem::Placeholder(placeholder) => ShownItem::incoming(shell, placeholder),
        };
        shown_item(pane, shown, (density, size), column_item)
    })
    .order(key, position);
    let tab = browser.pane_tab(pane);
    let list = list.place(&tab.seen_places.column(directory));
    let list = match tab.lists_everything_in(directory) {
        true => list.complete(),
        false => list,
    };
    let list = list
        .inert(items.placeholder_items())
        .striped()
        .covered_below(covered_below(browser, pane))
        .selection(selection)
        .menu_on(selection_shown(
            browser.placed_menu_target(pane, entries, items),
        ))
        .on_activate(move |shell: &mut MainShell, item| {
            let entry = &opened_entries[opened_items.entry(item)];
            shell.dispatch(Message::OpenPath(entry.path().to_path_buf()));
        })
        // 状态机按滚动位置算看得见哪几行，读缩略图、补文件信息都按它。
        .on_shown(move |shell: &mut MainShell, shown: Range<usize>, motion| {
            shell.dispatch(Message::ColumnScrolled(
                pane,
                shown_at.clone(),
                shown.start as f32 * row_height,
                shown.len() as f32 * row_height,
                motion,
            ));
        })
        .drag(move |shell: &mut MainShell, selection: &Selection| {
            let items = dragged_items.targets(&dragged_entries, selection.ranges());
            shell.drag_out(|browser| browser.drag_from_pane(pane, items))
        });
    let listed = directory.to_path_buf();
    let location = &browser.pane_tab(pane).location;
    let pressed = Rc::clone(items);
    let list = opens_on_middle_press(list, location, pane, move |shell: &MainShell, item| {
        let entries = shell
            .browser
            .column_listing(pane, &listed)
            .expect("按中键的那一栏是画着的");
        &entries[pressed.entry(item)]
    });
    let (pointed_entries, pointed) = (entries.clone(), Rc::clone(items));
    let list = follows_hover(list, browser, pane, move |_: &MainShell, item| {
        pointed.path(&pointed_entries, item).map(Path::to_path_buf)
    });
    let here = BrowserLocation::Directory(directory.to_path_buf());
    let (beside_entries, beside) = (entries.clone(), Rc::clone(items));
    let field = browser.root_sort(&here).field;
    let list = list.scroll_says(move |_: &MainShell, item| match beside.get(item) {
        PlacedItem::Entry(entry) => place_in_order(&beside_entries[entry], field),
        PlacedItem::Placeholder(_) => None,
    });
    // 分栏只看真实文件夹，栏里的文件夹都接放进来的文件。
    let (folder_entries, folders) = (entries.clone(), Rc::clone(items));
    drops_into_folders(list, pane, move |_: &MainShell, item| {
        folder_entries[folders.entry(item)].clone()
    })
}

/// 按什么认条目：和列表、图标网格同一种键，换了看法认得出是同一个条目，从原来的地方滑过去。
fn item_order(
    entries: &DirectoryEntrySnapshot,
    items: &Rc<PlacedItems>,
) -> (
    impl Fn(usize) -> ItemKey + 'static,
    impl Fn(&ItemKey) -> Option<usize> + 'static,
) {
    let (keys, key_entries) = (Rc::clone(items), entries.clone());
    let (positions, position_entries) = (Rc::clone(items), entries.clone());
    (
        move |item| match keys.get(item) {
            PlacedItem::Entry(entry) => ItemKey::Entry(key_entries[entry].path().to_path_buf()),
            PlacedItem::Placeholder(placeholder) => {
                ItemKey::Entry(placeholder.target.to_path_buf())
            }
        },
        move |key: &ItemKey| match key {
            ItemKey::Entry(path) => match position_entries.position(path) {
                Some(entry) => Some(positions.item(entry)),
                None => positions.placeholder_item(path),
            },
            // 只有列表、图标网格里原地展开的文件夹有状态行。
            ItemKey::Status(_) => None,
        },
    )
}

/// 这一栏里选中的；没选这一栏里的东西时，右边开着的那个文件夹亮着（没有键盘焦点）。
fn column_selection(
    browser: &FileBrowser,
    pane: BrowserPaneId,
    (entries, items): (&DirectoryEntrySnapshot, &PlacedItems),
    opened: Option<&Path>,
) -> Selection {
    let chosen = browser.placed_selection(pane, entries, items);
    if chosen.ranges.is_empty() {
        let opened = opened
            .and_then(|path| entries.position(path))
            .map(|entry| items.item(entry));
        return Selection::new(
            opened.map(|item| item..item + 1).into_iter().collect(),
            None,
            None,
        );
    }
    Selection::new(chosen.ranges, chosen.anchor, chosen.cursor)
}

fn column_item(
    shell: &MainShell,
    pane: BrowserPaneId,
    item: &ShownItem,
    look: &(f32, TextSize),
) -> Element<MainShell> {
    let &(density, size) = look;
    match item {
        ShownItem::Entry(shown) => column_row(shell, pane, shown, *look),
        ShownItem::Incoming { member, .. } => {
            let icon = placeholder_icon(shell, member, (ICON * density).round());
            let name = text(member.name().to_string_lossy());
            let name = name.size(size).tone(Tone::Muted);
            let part = |part, content| entry_part(pane, &member.target, part, content);
            column_line(vec![
                part(EntryPart::Icon, icon),
                space(NAME_GAP, 0).into(),
                container(part(EntryPart::Name, name.into()))
                    .width(fill())
                    .into(),
            ])
        }
        ShownItem::Status(..) => unreachable!("分栏不就地展开，没有状态行"),
    }
}

/// 一行：图标、名字，点了会在右边开一栏的（文件夹、当文件夹用的压缩包）后面一个小箭头；图标、箭头和行高一样跟着密度缩放（`density` 是倍数），名字按
/// 跟着密度挑的那一档字号。
fn column_row(
    shell: &MainShell,
    pane: BrowserPaneId,
    shown: &ShownEntry,
    (density, size): (f32, TextSize),
) -> Element<MainShell> {
    let (entry, selected) = (shown.entry(), shown.selected);
    let tone = match selected {
        true => Tone::OnAccentSoft,
        false => Tone::Text,
    };
    let side = (ICON * density).round();
    let part = |part, content| entry_part(pane, entry.path(), part, content);
    let name = part(EntryPart::Name, sized_name(shell, entry, tone, size));
    let mut parts = vec![
        marked_icon(shell, pane, entry, shown.thumbnail.clone(), side),
        space(NAME_GAP, 0).into(),
        container(name).width(fill()).into(),
    ];
    if let Some(mark) = entry_marks::git_mark(shell, entry, size) {
        parts.extend([space(MARK_GAP, 0).into(), part(EntryPart::GitMark, mark)]);
    }
    if let Some(dots) = tag_dots(shell, entry) {
        parts.extend([space(MARK_GAP, 0).into(), part(EntryPart::TagDots, dots)]);
    }
    if entry.expands_as_directory() {
        let chevron = icon(shell.pictures.symbol(IconSymbol::ChevronRight))
            .size((CHEVRON * density).round())
            .tone(match selected {
                true => Tone::OnAccentSoft,
                false => Tone::Faint,
            });
        parts.push(part(EntryPart::Chevron, chevron.into()));
    }
    entry_marks::faded_entry(shell, entry, column_line(parts))
}

/// 上下不留边，图标在格子里竖着居中：一格按密度是 26 高（默认），上下再各留 6 就放不下 20 的图标。
fn column_line(parts: Vec<Element<MainShell>>) -> Element<MainShell> {
    row(parts)
        .align(Align::Center)
        .padding(Edges {
            left: INSET,
            right: INSET,
            ..Edges::ZERO
        })
        .width(fill())
        .into()
}

/// `directory` 那一栏还没读到，也没有正在传进来的。
fn awaits_entries(browser: &FileBrowser, pane: BrowserPaneId, directory: &Path) -> bool {
    let tab = browser.pane_tab(pane);
    let reading = match tab.expanded_directories.get(directory) {
        Some(expanded) => matches!(expanded.status, ExpandedDirectoryStatus::Loading),
        // 第一栏：这个标签的文件夹。
        None => tab.entries.is_empty() && tab.directory_collection_phase.is_discovering(),
    };
    reading && !browser.has_incoming(directory)
}

/// 没有条目的栏：进不去、空的、还在读。
fn column_message(
    browser: &FileBrowser,
    pane: BrowserPaneId,
    directory: &Path,
) -> Element<MainShell> {
    let tab = browser.pane_tab(pane);
    let expanded = tab.expanded_directories.get(directory);
    let message = match expanded.map(|expanded| &expanded.status) {
        Some(ExpandedDirectoryStatus::AccessDenied) => tr!("No permission to view this folder"),
        Some(ExpandedDirectoryStatus::Loading) => tr!("Reading the folder..."),
        Some(ExpandedDirectoryStatus::Error) => tr!("Could not open this folder"),
        Some(ExpandedDirectoryStatus::Loaded | ExpandedDirectoryStatus::Refreshing) => {
            match expanded.and_then(|expanded| expanded.listing_source.as_ref()) {
                Some(listed) if listed.hidden_entries > 0 => {
                    hidden_items_label(listed.hidden_entries)
                }
                _ => empty_location(&tab.location).into_text(),
            }
        }
        // 第一栏就是这个标签的文件夹，为什么空着写在整块的正中，和别的视图一样。
        None => return space(0, 0).into(),
    };
    let line = container(text(message.clone()).tone(Tone::Muted))
        .padding(16)
        .width(fill())
        .height(fill());
    Element::from(line).key(message)
}

/// 名字的字号跟着密度：按正文 × 密度算要多大，取离它最近的一档。字号是几档的：最挤的密度下一格 16 高，
/// 小字刚好放得下。
fn density_text(sizes: &TextSizes, density: f32) -> TextSize {
    let wanted = sizes.body * density;
    [
        (TextSize::Caption, sizes.caption),
        (TextSize::Body, sizes.body),
        (TextSize::Heading, sizes.heading),
        (TextSize::Title, sizes.title),
        (TextSize::Headline, sizes.headline),
        (TextSize::Display, sizes.display),
    ]
    .into_iter()
    .min_by(|(_, one), (_, other)| (one - wanted).abs().total_cmp(&(other - wanted).abs()))
    .map(|(size, _)| size)
    .expect("几档字号不是空的")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn column_names_grow_and_shrink_with_the_density() {
        let sizes = TextSizes::default();
        assert_eq!(density_text(&sizes, 64.0 / 96.0), TextSize::Caption);
        assert_eq!(density_text(&sizes, 1.0), TextSize::Body);
        assert_eq!(density_text(&sizes, 128.0 / 96.0), TextSize::Title);
        assert_eq!(density_text(&sizes, 2.0), TextSize::Display);
    }
}
