//! 文件区：详细列表或图标网格，看的是现在这个标签的条目。选中、排序都交给状态机，下次描述照它画。

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use bennu_preview::entry_icons::named_entry_icon;
use bennu_theme::icons::IconSymbol;
use bennu_tondo::entry_parts::{entry_part, EntryPart};
use bennu_tondo::typed_letters::with_typed_letters;
use file_core::{DirectoryEntry, FileKind, SortDirection};
use file_operations::IncomingMember;
use tondo::{DragOrigin, Image, KeyInput, TransferKinds};
use tondo_ui::{
    awaiting, blank, blank_line, button, column, container, details, drop_area, fill, folded_input,
    in_place, layers, list, menu_item, progress_ring, row, see_through, separator, share_line,
    space, swap, tag_strip, text, unfold, Align, Column, Corner, DropArea, Element, List, MenuItem,
    ScrollMotion, Selection, SortOrder, TextSize, Tone,
};

use super::entry_items::{grouped_with_rail, of_entries, pane_shown, unfolding};
use super::entry_line::{column_value, marked_icon, name_with_marks, placeholder_line, NAME_GAP};
use super::menu::{self, with_file_menu};
use super::search_rows;
use super::over_files::held_up;
use super::view::room_under_rail;
use super::{entry_marks, MainShell};
use crate::app::admin_folders::AdminFolderMessage;
use crate::app::asks::{enter_again_label, read_failure_lines};
use crate::app::folder_photos::folder_photo_edge;
use crate::app::placed_items::TransferRing;
use crate::app::FileBrowser;
use crate::formatting::{empty_location, hidden_items_label, EmptyLocation};
use crate::list_view::LIST_HEADER_HEIGHT;
use crate::model::{
    entry_middle_press_message, BrowserLocation, BrowserPaneId, BrowserTab, BrowserViewMode,
    FileDropTarget, ListColumnConfig, ListColumnKind, ListSelection, Message, ReadFailureReason,
    RememberedPlace, SearchDirectoryScope, SearchFilterPick, SearchWorkspaceState,
};
use crate::shortcuts::{KeyArea, KeyPress};
use crate::thumbnail_cache::LIST_THUMBNAIL_EDGE;
use crate::tondo_theme::tag_dot;
use crate::transfer_placeholder_view::{ListRowLayout, ListTransferRow};
use crate::view::typed_over_files;
use crate::visible_entries::VisibleEntryStatusRow;

/// 行高、图标边长在默认密度下多大（逻辑像素），别的密度按比例。
const ROW_HEIGHT: f32 = 34.0;
const ROW_ICON: f32 = 20.0;
/// 文件夹里的东西、搜索的第一批结果多久没到才说在读、在搜：比这快的从原来看着的直接换过去。
pub(super) const WAITING_HINT_DELAY: Duration = Duration::from_millis(500);
/// 改名框最宽多宽，再长就折行：最长的文件名（255 字节）也只折七行上下。
const RENAME_WIDTH: f32 = 320.0;

/// 窗格 `pane` 的文件区。分屏时两个窗格各画一份，键盘归活动的那个。换了地方时旧的淡掉，走进去的从右边挪过来、走出来的从
/// 左边；新的马上就在底下，点得到。搜索的结果淡入。
pub(super) fn files(shell: &MainShell, pane: BrowserPaneId) -> Element<MainShell> {
    let tab = shell.browser.pane_tab(pane);
    let failed = tab.read_failure.is_some();
    // 每个位置一份：换了文件夹是另一份内容，滚动位置、条目都不从上一个文件夹带过来。分栏里换文件夹是各栏自己换。
    let place = match tab.view_mode() == BrowserViewMode::Columns {
        true if !failed => None,
        true | false => Some(tab.location.key()),
    };
    let waiting = matches!(
        emptiness(&shell.browser, tab),
        Some(EmptyLocation::Waiting(_))
    );
    let area = location_area(shell, pane);
    let shown = match place {
        // 一项都还没到：原来看着的（上一个文件夹、搜之前的、上一次的结果）先留着，不空一下，到了直接换过去。底下已经是新的
        // 地方，点得到、放得进、键盘也归它。
        Some(_) if waiting && !failed => awaiting(area, WAITING_HINT_DELAY),
        Some(_) | None => {
            let outer = tab.location.outer_keys().into_iter();
            swap(area.key((place, failed))).nested(outer.map(|outer| (Some(outer), false)))
        }
    };
    let shown = match tab.location.search() {
        Some(_) => shown.fading_in(),
        None => shown,
    };
    let typed = (pane == shell.browser.active_pane_id()).then(|| typed_over_files(&shell.browser));
    let shown = with_typed_letters(shown.into(), typed.flatten(), held_up(shell, tab));
    let notice = tab.location.administrator_directory();
    let notice = notice.map(|directory| administrator_notice(shell, directory));
    column![unfold(notice), shown]
        .width(fill())
        .height(fill())
        .into()
}

/// 这个标签看着的地方一项都没有时写什么；读完了才算空，正在传进来的也算东西。
fn emptiness(browser: &FileBrowser, tab: &BrowserTab) -> Option<EmptyLocation> {
    let is_empty = tab.entries.is_empty()
        && (tab.location.directory())
            .or(tab.location.administrator_directory())
            .is_none_or(|folder| !browser.has_incoming(folder));
    is_empty.then(|| match tab.directory_collection_phase.is_discovering() {
        true => EmptyLocation::Waiting(tr!("Reading the folder...")),
        false => empty_location(&tab.location),
    })
}

/// 现在这个位置的条目。空着时也是同一个列表，上面压一句为什么空着：点得着、有右键菜单、放得进文件，和有东西时一样。
fn location_area(shell: &MainShell, pane: BrowserPaneId) -> Element<MainShell> {
    let browser = &shell.browser;
    let tab = browser.pane_tab(pane);
    if let BrowserLocation::Network(place) = &tab.location {
        return super::network::neighborhood(shell, place);
    }
    if let Some(failure) = &tab.read_failure {
        let nothing = no_entries(pane).on_focus(pane_focused(pane));
        let mut lines = read_failure_lines(&failure.reason).into_iter();
        let why = lines.next().expect("总说得出为什么进不去");
        let directory = (tab.location.directory()).or(tab.location.administrator_directory());
        let (symbol, again) = match &failure.reason {
            ReadFailureReason::Unreadable(_) => (
                IconSymbol::TriangleAlert,
                Some(Message::PaneReloadRequested(pane)),
            ),
            // 问的那一下点了取消，这里还进得去。
            ReadFailureReason::PermissionDenied
            | ReadFailureReason::NotAuthorized
            | ReadFailureReason::AdministratorFailed(_) => {
                let opened = directory.map(|directory| {
                    Message::AdminFolder(AdminFolderMessage::Opened(directory.to_path_buf()))
                });
                (IconSymbol::Lock, opened)
            }
        };
        let mut below: Vec<Element<MainShell>> = lines.map(blank_line).collect();
        below.extend(again.map(|again| {
            button(enter_again_label(&failure.reason))
                .on_press(move |shell: &mut MainShell| {
                    // 打开的是拿着键盘的那个窗格。
                    shell.dispatch(Message::PaneFocused(pane));
                    shell.dispatch(again.clone());
                })
                .into()
        }));
        let symbol = shell.pictures.symbol(symbol);
        return noted(nothing.into(), blank(symbol, why, below));
    }
    let place = tab.seen_places.list(&tab.location);
    let list = match tab.view_mode() {
        // 只有真实文件夹才分栏看（`view_mode` 定的）。
        BrowserViewMode::Columns => {
            let noted = noted(
                super::columns::columns(shell, pane),
                why_nothing(shell, tab),
            );
            // 右键点在正中那句话、那个按钮旁边时，菜单也是这个文件夹的；点在栏里的是那一栏的。
            return with_file_menu(noted, tab.location.directory());
        }
        BrowserViewMode::Icons => super::icon_grid::icon_grid(browser, pane).place(&place),
        BrowserViewMode::Tiles => super::captioned::tile_grid(browser, pane).place(&place),
        BrowserViewMode::Content => super::captioned::content_rows(browser, pane).place(&place),
        BrowserViewMode::List => detail_list(browser, pane)
            .slides_under(room_under_rail(shell, pane))
            .place(&place),
        BrowserViewMode::Compact => super::compact::compact_columns(browser, pane)
            .slides_under(room_under_rail(shell, pane))
            .place(&place),
        BrowserViewMode::Gallery => {
            super::gallery::film(browser, pane).slides_under(room_under_rail(shell, pane))
        }
    };
    let searching = tab.location.search();
    let list = match searching {
        Some(search) => list.from_top((search.session_id(), search.results_generation())),
        None => list,
    };
    let list = list
        .focused(pane == browser.active_pane_id() && files_take_keys(shell))
        .on_focus(pane_focused(pane))
        .shortcut_keys(bound_to_shortcut)
        .on_blank_double_click(blank_double_clicked(pane));
    // 这里就是一个文件夹（真实的、以管理员身份看着的）时，空白处的菜单是它的。
    let (folder, target) = match &tab.location {
        BrowserLocation::Directory(directory) => (
            Some(directory.as_path()),
            Some(FileDropTarget::Directory(directory.clone())),
        ),
        BrowserLocation::Administrator(directory) => (
            Some(directory.as_path()),
            Some(FileDropTarget::AdministratorDirectory(directory.clone())),
        ),
        BrowserLocation::Trash => (None, Some(FileDropTarget::Trash)),
        // 搜索结果不是放东西的地方。
        BrowserLocation::Search(_) | BrowserLocation::Network(_) => (None, None),
    };
    let shown = match tab.view_mode() == BrowserViewMode::Gallery {
        true => super::gallery::gallery(shell, pane, list.into()),
        false => list.into(),
    };
    let area = with_file_menu(noted(shown, why_nothing(shell, tab)), folder);
    match target {
        Some(target) => dropped_into(area, target).into(),
        None => area,
    }
}

/// 一项都没有时正中写的，有东西时什么也没有；换一句、来了东西时淡过去。
fn why_nothing(shell: &MainShell, tab: &BrowserTab) -> Element<MainShell> {
    let note = match emptiness(&shell.browser, tab) {
        Some(EmptyLocation::Waiting(hint)) => waiting_note(hint),
        Some(EmptyLocation::Nothing(symbol, why)) => {
            let listed = tab.listing_source.as_ref();
            match listed.map_or(0, |listed| listed.hidden_entries) {
                0 => {
                    let steps = tab.location.search().map(next_steps).unwrap_or_default();
                    nothing_note(shell, symbol, why, steps)
                }
                hidden => {
                    let show = step(tr!("Show Hidden Files"), Message::ShowHiddenFilesToggled);
                    nothing_note(
                        shell,
                        IconSymbol::Ghost,
                        hidden_items_label(hidden),
                        vec![show],
                    )
                }
            }
        }
        None => space(0, 0).into(),
    };
    swap(note).fading_in().into()
}

/// 还没读到、没搜到时正中写的：转圈和一句话。
fn waiting_note(hint: String) -> Element<MainShell> {
    let waiting = column![progress_ring(None), text(hint.clone()).tone(Tone::Muted)]
        .gap(12.0)
        .align(Align::Center);
    see_through(centered(waiting)).key(hint)
}

/// 一项都没有时正中写的：为什么空着，能做的事。没有能做的，点到的是底下的文件区。
fn nothing_note(
    shell: &MainShell,
    symbol: IconSymbol,
    why: String,
    steps: Vec<Element<MainShell>>,
) -> Element<MainShell> {
    let symbol = shell.pictures.symbol(symbol);
    let note = match steps.is_empty() {
        true => see_through(blank(symbol, why.clone(), Vec::new())),
        false => blank(symbol, why.clone(), vec![row(steps).gap(8.0).into()]),
    };
    note.key(why)
}

fn step(label: String, message: Message) -> Element<MainShell> {
    button(label)
        .on_press(move |shell: &mut MainShell| shell.dispatch(message.clone()))
        .into()
}

/// 没搜到时能做的：范围比主目录小的换成整个主目录，筛过的去掉筛选。
fn next_steps(search: &SearchWorkspaceState) -> Vec<Element<MainShell>> {
    if search.awaits_results() || search.run.active_query.is_none() {
        return Vec::new();
    }
    let within_home = match search.root.selected_scope() {
        SearchDirectoryScope::CurrentFolder | SearchDirectoryScope::LastLocation => true,
        SearchDirectoryScope::Home | SearchDirectoryScope::AllIndexedLocations => false,
    };
    let wider = within_home.then(|| {
        let home = SearchFilterPick::Scope(SearchDirectoryScope::Home);
        step(tr!("Search all of Home"), Message::SearchFilterPicked(home))
    });
    let unfiltered = search
        .is_filtered()
        .then(|| step(tr!("Reset filters"), Message::SearchFiltersReset));
    wider.into_iter().chain(unfiltered).collect()
}

/// 一项都没有的列表：点得着，拿得到键盘。
pub(super) fn no_entries(pane: BrowserPaneId) -> List<MainShell> {
    list(0, ROW_HEIGHT, |_: &MainShell, _| unreachable!("一项都没有"))
        .on_blank_double_click(blank_double_clicked(pane))
}

/// `note` 压在 `list` 上。有了东西、`note` 空了，列表还是同一个，来的自己淡进来。
pub(super) fn noted(list: Element<MainShell>, note: Element<MainShell>) -> Element<MainShell> {
    layers![list, note]
        .width(fill())
        .height(fill())
        .into()
}

pub(super) fn blank_double_clicked(pane: BrowserPaneId) -> impl Fn(&mut MainShell) {
    move |shell: &mut MainShell| shell.dispatch(Message::BlankDoubleClicked(pane))
}

/// 以管理员身份看着时顶上一条：这里的改动直接作用到系统；可以换回普通身份。
fn administrator_notice(shell: &MainShell, directory: &Path) -> Element<MainShell> {
    let directory = directory.to_path_buf();
    container(
        row![
            tondo_ui::icon(shell.pictures.symbol(IconSymbol::Lock)).tone(Tone::Danger),
            text(tr!(
                "Browsing as administrator. Changes here affect the system."
            ))
            .width(fill()),
            button(tr!("Open Normally"))
                .plain()
                .on_press(move |shell: &mut MainShell| {
                    shell.dispatch(Message::AdminFolder(AdminFolderMessage::Left(
                        directory.clone(),
                    )));
                }),
        ]
        .gap(8.0)
        .align(Align::Center)
        .padding(10),
    )
    .background(Tone::DangerSoft)
    .corner(Corner::Control)
    .width(fill())
    .into()
}

/// 放在文件区正中。
fn centered(content: impl Into<Element<MainShell>>) -> Element<MainShell> {
    container(content)
        .center()
        .width(fill())
        .height(fill())
        .into()
}

/// 列表认完的那几个（选中的、右键菜单对着的），换成状态机的样子包进 `message` 交给它。
pub(super) fn chosen(
    message: impl Fn(ListSelection) -> Message,
) -> impl Fn(&mut MainShell, Selection) {
    move |shell, selection| {
        shell.dispatch(message(ListSelection {
            ranges: selection.ranges().to_vec(),
            anchor: selection.anchor(),
            cursor: selection.cursor(),
        }))
    }
}

/// 双击、回车：文件夹走进去，别的用默认程序打开。
pub(super) fn opening(entry: &DirectoryEntry) -> Message {
    let path = entry.path().to_path_buf();
    match entry.followed_kind() {
        FileKind::Directory => Message::NavigateTo(path),
        FileKind::File | FileKind::Symlink | FileKind::Other => Message::OpenPath(path),
    }
}

/// 中键按在能当文件夹开的项上：文件夹（链到文件夹的也算）在新标签里开，按着 Ctrl、Shift 是分屏；能当文件夹开的
/// 压缩包直接解开。文件不接。回收站里的是扔掉的东西，列表在那里不接中键（`location`）。`entry_of` 是第几项的条目。
pub(super) fn opens_on_middle_press(
    list: List<MainShell>,
    location: &BrowserLocation,
    pane: BrowserPaneId,
    entry_of: impl Fn(&MainShell, usize) -> &DirectoryEntry + 'static,
) -> List<MainShell> {
    if !location.folder_entries_are_live() {
        return list;
    }
    list.on_middle_press(move |shell: &mut MainShell, item| {
        let entry = entry_of(shell, item);
        if entry.expands_as_directory() {
            let message = entry_middle_press_message(pane, entry);
            shell.dispatch(message);
        }
    })
}

/// 文件能放进窗格 `pane` 列表里的文件夹：拖着停在是文件夹的那一项上它亮起来，放下就放进那个文件夹，停半秒打开它
/// 接着往里拖；停在别的项上照旧放进列表列的那个文件夹。自己拖着的放不进它们自己、它们里面、它们原来就在的那个文件夹
/// （当文件夹用的压缩包也算），在那上面松手哪也不去。`entry_of` 是第几项的条目。
pub(super) fn drops_into_folders(
    list: List<MainShell>,
    pane: BrowserPaneId,
    entry_of: impl Fn(&MainShell, usize) -> DirectoryEntry + 'static,
) -> List<MainShell> {
    let entry_of = Rc::new(entry_of);
    let (dropped_into, rested_on) = (Rc::clone(&entry_of), Rc::clone(&entry_of));
    list.drop_into(
        move |shell: &MainShell, item, origin| {
            let entry = entry_of(shell, item);
            let goes_back = entry.expands_as_directory()
                && origin == DragOrigin::ThisApp
                && !shell.browser.own_drag_fits_into(entry.path());
            match goes_back {
                true => Some(TransferKinds::NONE),
                false => folder(&entry).map(|into| FileDropTarget::Directory(into).takes(origin)),
            }
        },
        move |shell: &mut MainShell, item, content, origin| {
            let folder = folder(&dropped_into(shell, item)).expect("放下的是接了的那一项");
            let target = FileDropTarget::Directory(folder);
            shell.dispatch(Message::Dropped(target, content, origin));
        },
    )
    .on_drag_rest(move |shell: &mut MainShell, item| {
        let folder = folder(&rested_on(shell, item)).expect("停住的是接了的那一项");
        shell.dispatch(Message::DragRestedOnFolder(pane, folder));
    })
}

/// 停靠栏跟着指针停着的那一项时（设置里开着、信息或预览显示着）列表报指针停在哪一项上，交给状态机；不跟时不报，
/// 指针挪动不用经过状态机。`path_of` 是第几项的路径（只给人看的项没有）。
pub(super) fn follows_hover(
    list: List<MainShell>,
    browser: &FileBrowser,
    pane: BrowserPaneId,
    path_of: impl Fn(&MainShell, usize) -> Option<PathBuf> + 'static,
) -> List<MainShell> {
    if !browser.dock_follows_hover() {
        return list;
    }
    list.on_hover(move |shell: &mut MainShell, item| {
        match item.and_then(|item| path_of(shell, item)) {
            Some(path) => shell.dispatch(Message::EntryHovered(pane, path)),
            None => {
                if let Some(left) = shell.browser.hovered_entry.clone() {
                    shell.dispatch(Message::EntryHoverCleared(pane, left));
                }
            }
        }
    })
}

/// `folder` 收 `origin` 拖来的哪几种：自己拖着的文件放不进它们自己、它们里面、它们原来就在的那个文件夹。
pub(super) fn folder_takes(
    shell: &MainShell,
    folder: PathBuf,
    origin: DragOrigin,
) -> TransferKinds {
    if origin == DragOrigin::ThisApp && !shell.browser.own_drag_fits_into(&folder) {
        return TransferKinds::NONE;
    }
    FileDropTarget::Directory(folder).takes(origin)
}

/// 条目是文件夹（链到文件夹的也算）时是它的路径。
fn folder(entry: &DirectoryEntry) -> Option<PathBuf> {
    (entry.followed_kind() == FileKind::Directory).then(|| entry.path().to_path_buf())
}

/// 列表里的文件夹接不接放进来的文件：真实文件夹、搜索结果里列着的接；回收站里的是扔掉的东西；以管理员身份看着
/// 的只放得进看着的那个文件夹（文件区接）。
pub(super) fn rows_take_files(location: &BrowserLocation) -> bool {
    match location {
        BrowserLocation::Directory(_) | BrowserLocation::Search(_) => true,
        BrowserLocation::Trash
        | BrowserLocation::Network(_)
        | BrowserLocation::Administrator(_) => false,
    }
}

/// 东西放到 `content` 上就是放进 `target`。
pub(super) fn dropped_into(
    content: impl Into<Element<MainShell>>,
    target: FileDropTarget,
) -> DropArea<MainShell> {
    let taker = target.clone();
    drop_area(
        content,
        move |_: &MainShell, origin| taker.takes(origin),
        move |shell: &mut MainShell, content, origin| {
            shell.dispatch(Message::Dropped(target.clone(), content, origin));
        },
    )
}

/// 看得见的项交给状态机：缩略图、文件信息、搜索结果往下读都按它。状态机按固定的列表几何从滚动位置
/// 算看得见哪几行，这里把项换成那套几何下的位置交进去（阶段 4 改成直接收项）。
fn items_shown(
    items: Rc<ListRowLayout>,
    pane: BrowserPaneId,
) -> impl Fn(&mut MainShell, Range<usize>, ScrollMotion) {
    move |shell: &mut MainShell, shown: Range<usize>, motion| {
        let (top, height) = items.items_span(shown);
        let viewport = bennu_ui_types::Rectangle {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height,
        };
        shell.dispatch(Message::ListScrolled(
            pane,
            LIST_HEADER_HEIGHT + top,
            viewport,
            motion,
        ));
    }
}

/// 详细列表画的是行流里的项：根层的条目、原地展开的文件夹里的条目和它的状态行、传入中的占位；分组时
/// 各组前面列表自己画组名。
fn detail_list(browser: &FileBrowser, pane: BrowserPaneId) -> List<MainShell> {
    let preferences = &browser.user_config().list_view_preferences;
    let location = &browser.pane_tab(pane).location;
    let visible: Vec<&ListColumnConfig> = preferences
        .visible_columns()
        .filter(|column| column.kind.applies_at(location))
        .collect();
    let kinds: Rc<[ListColumnKind]> = visible.iter().map(|column| column.kind).collect();
    let columns = visible
        .iter()
        .map(|config| {
            let column = Column::new(config.kind.label(), config.width);
            match config.kind {
                ListColumnKind::Name => column.grow().branches(),
                ListColumnKind::Size => column.align(Align::End),
                _ => column,
            }
        })
        .collect();
    let scale = browser.user_config().list_view_density.scale();
    let row_height = (search_rows::row_height(location, ROW_HEIGHT) * scale).round();
    let icon_side = (ROW_ICON * scale).round();
    let items = browser.list_items(pane);
    let largest = browser.largest_listed(pane);
    let list = details(items.item_count(), row_height, columns, {
        let items = Rc::clone(&items);
        let kinds = Rc::clone(&kinds);
        move |shell: &MainShell, item, column| {
            let view = pane_shown(shell, pane);
            let kind = kinds[column];
            match items.row(view, items.item_row(item)).expect("项都在行流里") {
                ListTransferRow::Entry { visible } => {
                    let cell = entry_cell(shell, pane, visible.entry, kind, icon_side);
                    match kind {
                        ListColumnKind::Size => {
                            let share = |largest| shell.browser.share_of(largest, visible.entry);
                            share_line(cell, largest.map(share))
                        }
                        _ => cell,
                    }
                }
                ListTransferRow::DirectoryStatusRow { status, .. } => match kind {
                    ListColumnKind::Name => status_line(status),
                    _ => space(0, 0).into(),
                },
                ListTransferRow::Placeholder { placeholder, .. } => match kind {
                    ListColumnKind::Name => placeholder_line(shell, pane, placeholder, icon_side),
                    _ => space(0, 0).into(),
                },
                ListTransferRow::GroupHeader { .. } => unreachable!("组头不是项"),
            }
        }
    })
    .on_sort({
        let kinds = Rc::clone(&kinds);
        move |shell: &mut MainShell, column| {
            shell.dispatch(Message::ListSortColumnChosen(pane, kinds[column]));
        }
    })
    .on_reorder({
        let kinds = Rc::clone(&kinds);
        move |shell: &mut MainShell, from, to| {
            let mut rest = kinds.to_vec();
            let moved = rest.remove(from);
            shell.dispatch(Message::ListColumnMoved(moved, rest.get(to).copied()));
        }
    })
    .on_resize({
        let kinds = Rc::clone(&kinds);
        move |shell: &mut MainShell, widths| {
            shell.dispatch(Message::ListColumnsResized(with_kinds(&kinds, widths)));
        }
    })
    .on_resized(move |shell: &mut MainShell, widths| {
        shell.dispatch(Message::ListColumnsResizeChosen(with_kinds(&kinds, widths)));
    })
    .on_shown(items_shown(Rc::clone(&items), pane))
    .header_menu(move |shell: &MainShell| column_menu(shell, pane));
    let list = of_entries(list, browser, pane, &items);
    let list = unfolding(list, browser, pane, &items);
    let list = grouped_with_rail(list, &items).striped();
    // 搜索里是这次搜索的顺序，按相关度排时哪一列都没有。
    let direction = |kind: ListColumnKind| match location.search() {
        Some(search) => search.column_sort_direction(kind),
        None => {
            let sort = browser.root_sort(location);
            (kind.sort_field() == Some(sort.field)).then_some(sort.direction)
        }
    };
    let sorted = visible
        .iter()
        .enumerate()
        .find_map(|(index, column)| Some((index, direction(column.kind)?)));
    match sorted {
        Some((column, SortDirection::Ascending)) => list.sorted(column, SortOrder::Ascending),
        Some((column, SortDirection::Descending)) => list.sorted(column, SortOrder::Descending),
        None => list,
    }
}

/// 在列头上按右键：设置里摆在菜单里的各列，勾着的是显示着的，点了显示、藏起来；名称列一直在。下面是空白处菜单末尾
/// 管怎么看的那几项：文件铺满一屏时没有空白可以按。搜索结果的排法是搜索自己的，没有这几项。
fn column_menu(shell: &MainShell, pane: BrowserPaneId) -> Vec<MenuItem<MainShell>> {
    let browser = &shell.browser;
    let location = &browser.pane_tab(pane).location;
    let columns = browser.user_config().list_view_preferences.columns();
    let mut items: Vec<_> = browser
        .user_config()
        .context_menus
        .list_column_items()
        .into_iter()
        .filter(|kind| kind.applies_at(location))
        .map(|kind| {
            let visible = columns
                .iter()
                .find(|column| column.kind == kind)
                .is_some_and(|column| column.visible);
            let item = menu_item(kind.label()).checked(visible);
            match kind {
                ListColumnKind::Name => item,
                _ => item.on_toggle(move |shell: &mut MainShell| {
                    shell.dispatch(Message::ListColumnVisibilityToggled(kind));
                }),
            }
        })
        .collect();
    if let Some(place) = RememberedPlace::of_location(location) {
        items.push(separator());
        items.extend(menu::items(shell, browser.display_menu_rows(&place)));
    }
    items
}

/// 文件列表里这个键绑着快捷键：Alt+↑ 去上级、Ctrl+PageDown 换标签，都不是在列表里走。
pub(super) fn bound_to_shortcut(shell: &MainShell, key: &KeyInput) -> bool {
    KeyPress::from_tondo(key).is_some_and(|press| {
        let keymap = shell.browser.keymap();
        keymap.target_for(KeyArea::FileBrowser, &press).is_some()
    })
}

/// 条目那一项的一格：名字那一格是图标和名字（同名的正在传进来时图标上一圈进度），别的格是这一列的值。
fn entry_cell(
    shell: &MainShell,
    pane: BrowserPaneId,
    entry: &DirectoryEntry,
    kind: ListColumnKind,
    icon_side: f32,
) -> Element<MainShell> {
    let browser = &shell.browser;
    let selected = browser.pane_tab(pane).selected_paths.contains(entry.path());
    match kind {
        ListColumnKind::Name => {
            let thumbnail = shell.entry_thumbnail(entry, LIST_THUMBNAIL_EDGE);
            let icon = marked_icon(shell, pane, entry, thumbnail, icon_side);
            let tone = match selected {
                true => Tone::OnAccentSoft,
                false => Tone::Text,
            };
            let search = browser
                .pane_view(pane)
                .and_then(|view| view.location.search());
            let detail = search.and_then(|search| search.detail(entry.path()));
            let name = search_rows::name_lines(shell, detail, entry, tone, selected);
            let name = name_with_marks(shell, pane, entry, name);
            let line = row![icon, space(NAME_GAP, 0), name].align(Align::Center);
            entry_marks::faded_entry(shell, entry, line.into())
        }
        ListColumnKind::Tags => {
            // 还没读到时先空着。
            let tags = entry.tags().unwrap_or_default().iter();
            let tags = tags.map(|tag| (tag.name.as_str().to_owned(), tag_dot(tag.color)));
            let strip = tag_strip(tags.collect());
            entry_part(pane, entry.path(), EntryPart::Column(kind as usize), strip)
        }
        kind => {
            let faint = match selected {
                true => Tone::OnAccentSoft,
                false => Tone::Muted,
            };
            column_value(browser, pane, entry, kind, faint)
        }
    }
}

/// 展开的文件夹是空的、读不了时，它下面那一项：一句灰字。
pub(super) fn status_line(status: VisibleEntryStatusRow) -> Element<MainShell> {
    let line = match status {
        VisibleEntryStatusRow::Error => tr!("Could not load"),
        VisibleEntryStatusRow::Empty => tr!("No items"),
    };
    text(line).size(TextSize::Caption).tone(Tone::Muted).into()
}

/// 正在传进来的那一项的图标，上面一圈进度。
pub(super) fn placeholder_icon(
    shell: &MainShell,
    placeholder: &IncomingMember,
    side: f32,
) -> Element<MainShell> {
    let browser = &shell.browser;
    let kind = match placeholder.is_directory {
        true => FileKind::Directory,
        false => FileKind::File,
    };
    let icon = named_entry_icon(
        browser.user_config().file_icon_style,
        kind,
        placeholder.name(),
    );
    let icon = shell.pictures.entry_icon(icon, browser.is_dark(), side);
    let fraction = browser.placeholder_fraction(placeholder);
    with_transfer(icon, TransferRing::Writing(fraction), side)
}

/// 正在写着的条目，图标上叠一圈传输进度，写完了淡掉。
pub(super) fn with_transfer(
    icon: Element<MainShell>,
    ring: TransferRing,
    side: f32,
) -> Element<MainShell> {
    let ring = match ring {
        TransferRing::Writing(fraction) => progress_ring(Some(f64::from(fraction))),
        TransferRing::Done => progress_ring(Some(1.0)).done(),
        TransferRing::Never => return icon,
    };
    layers(vec![icon, ring.size(side).into()]).into()
}

/// 列表报的各列宽配上是哪一列。
fn with_kinds(kinds: &[ListColumnKind], widths: &[f32]) -> Vec<(ListColumnKind, f32)> {
    kinds.iter().copied().zip(widths.iter().copied()).collect()
}

/// 点进、Tab 进窗格里的文件列表时，这个窗格成了活动的：按下已经选中的那一项（选中没变）也算。
pub(super) fn pane_focused(pane: BrowserPaneId) -> impl Fn(&mut MainShell, bool) {
    move |shell: &mut MainShell, focused| {
        if focused {
            shell.dispatch(Message::PaneFocused(pane));
        }
    }
}

/// 文字框（搜索、改名、编辑地址、超级输入框、给标签打名字、「标签…」浮窗）开着时键盘归它，不然归文件列表。摆工具栏时也不归文件列表：
/// 文件区压暗了，键归面板（筛选框）。
pub(super) fn files_take_keys(shell: &MainShell) -> bool {
    let browser = &shell.browser;
    !shell.search_focused
        && browser.renaming.is_none()
        && browser.address_editing.is_none()
        && browser.super_box.is_none()
        && !browser.tag_name_takes_keys()
        && browser.tag_editor.is_none()
        && browser.toolbar_editing.is_none()
        // 终端拿着键盘，或者开着它的回看搜索（键在搜索框里）：都不是文件区的。
        && !browser.terminal_panel.is_focused()
}

/// 条目的名字，按 `size` 那一档的字号（分栏的字跟着密度）。
pub(super) fn sized_name(
    shell: &MainShell,
    entry: &DirectoryEntry,
    tone: Tone,
    size: TextSize,
) -> Element<MainShell> {
    let name = text(entry.name().to_string_lossy())
        .size(size)
        .tone(tone)
        .elide_middle()
        .whole_when_cut();
    renamable(shell, entry, Align::Start, name)
}

/// 画着条目名字的 `name`：已经选中了再点一下它就改名，改名框浮在它上面，几种看法、搜索结果都一样。框比名字宽时按
/// `align` 往一边、往两边长。
pub(super) fn renamable(
    shell: &MainShell,
    entry: &DirectoryEntry,
    align: Align,
    name: impl Into<Element<MainShell>>,
) -> Element<MainShell> {
    let browser = &shell.browser;
    let path = entry.path().to_path_buf();
    let name = in_place(name)
        .align(align)
        .on_pressed_again(move |shell: &mut MainShell| {
            shell.dispatch(Message::BeginRename(path.clone()));
        });
    if browser.renaming.as_deref() != Some(entry.path()) {
        return name.into();
    }
    let focus = shell
        .rename_focus
        .as_ref()
        .filter(|(path, _)| path == entry.path());
    let mut input = folded_input(browser.rename_input.as_str(), RENAME_WIDTH);
    if let Some((_, range)) = focus {
        input = input.select_on_focus(range.clone());
    }
    let input = input
        .placeholder(tr!("New name"))
        .focused(focus.is_some())
        .on_change(|shell: &mut MainShell, name| shell.dispatch(Message::RenameInputChanged(name)))
        .on_submit(|shell: &mut MainShell| shell.dispatch(Message::RenameSelected))
        .on_cancel(|shell: &mut MainShell| shell.dispatch(Message::RenameCanceled));
    let problem = browser.rename_hint();
    let problem = problem.map(|problem| problem.message(browser.active_language()));
    name.editing(input, problem).into()
}

/// 条目画的样子，和文件选择窗口是同一套（`bennu_tondo::entry_looks`）。
pub(super) fn entry_icon(
    shell: &MainShell,
    entry: &DirectoryEntry,
    thumbnail: Option<Image>,
    side: f32,
) -> Element<MainShell> {
    let browser = &shell.browser;
    let (icons, dark) = (browser.user_config().file_icon_style, browser.is_dark());
    (shell.pictures).entry_picture(entry, thumbnail, icons, dark, side)
}

/// 一行一行写字的以外，条目画的样子：图标够大的文件夹露出里面的照片。
pub(super) fn peeking_icon(
    shell: &MainShell,
    entry: &DirectoryEntry,
    thumbnail: Option<Image>,
    side: f32,
) -> Element<MainShell> {
    let covered = thumbnail.is_some();
    let icon = entry_icon(shell, entry, thumbnail, side);
    let folder = entry.followed_kind() == FileKind::Directory;
    let Some(edge) = folder_photo_edge(side).filter(|_| folder) else {
        return icon;
    };
    let photos = match covered {
        true => Vec::new(),
        false => shell.folder_photos(entry.path(), edge),
    };
    let browser = &shell.browser;
    let (icons, dark) = (browser.user_config().file_icon_style, browser.is_dark());
    (shell.pictures).folder_with_photos(entry, icon, photos, icons, dark, side)
}

/// 文件名旁的标签圆点，没有标签时没有。
pub(super) fn tag_dots(shell: &MainShell, entry: &DirectoryEntry) -> Option<Element<MainShell>> {
    shell.pictures.tag_dots(entry, shell.browser.is_dark())
}

#[cfg(test)]
#[path = "files_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "typed_letters_tests.rs"]
mod typed_letters_tests;
