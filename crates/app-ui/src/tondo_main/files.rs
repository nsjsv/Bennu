//! 文件区：详细列表或图标网格，看的是现在这个标签的条目。选中、排序都交给状态机，下次描述照它画。

use std::ffi::OsStr;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use bennu_preview::entry_icons::{file_entry_icon, named_entry_icon};
use bennu_theme::icons::IconSymbol;
use bennu_theme::scroll_report::ScrollMotion;
use file_core::{DirectoryEntry, FileKind, SortDirection};
use tondo::{DragOrigin, Transfer, TransferKinds};
use tondo_ui::{
    button, column, container, details, drop_area, fill, grid, layers, menu_item, progress_ring,
    row, space, text, text_input, Align, Column, Corner, DropArea, Element, List, MenuItem,
    Selection, SortOrder, TextSize, Tone,
};

use super::menu::with_file_menu;
use super::search_bar::search_bar;
use super::search_rows;
use super::{entry_marks, MainShell};
use crate::app::admin_folders::AdminFolderMessage;
use crate::app::asks::read_failure_lines;
use crate::app::FileBrowser;
use crate::formatting::empty_location;
use crate::list_cell_text::column_text;
use crate::list_view::LIST_HEADER_HEIGHT;
use crate::model::{
    entry_middle_press_message, BrowserLocation, BrowserPaneId, BrowserViewMode,
    DirectoryEntrySnapshot, FileDropTarget, ListColumnConfig, ListColumnKind, ListSelection,
    Message,
};
use crate::thumbnail_cache::LIST_THUMBNAIL_EDGE;
use crate::transfer_placeholder_view::{ItemKey, ItemKeys, ListRowLayout, ListTransferRow};
use crate::transfer_placeholders::TransferPlaceholder;
use crate::visible_entries::VisibleEntryStatusRow;

/// 行高、图标边长在默认密度下多大（逻辑像素），别的密度按比例。
const ROW_HEIGHT: f32 = 34.0;
const ROW_ICON: f32 = 20.0;
const NAME_GAP: f32 = 10.0;

/// 窗格 `pane` 的文件区。分屏时两个窗格各画一份，键盘归活动的那个。
pub(super) fn files(shell: &MainShell, pane: BrowserPaneId) -> Element<MainShell> {
    let browser = &shell.browser;
    let tab = browser.pane_tab(pane);
    if let BrowserLocation::Network(place) = &tab.location {
        return super::network::neighborhood(shell, place);
    }
    if let Some(failure) = &tab.read_failure {
        return notice(read_failure_lines(&failure.reason));
    }
    // 空的（读完了才算）：说一句为什么空着，搜索还在搜时说在搜。文件照样能放进来。
    if tab.entries.is_empty() && !tab.directory_collection_phase.is_discovering() {
        let note = notice(vec![empty_location(&tab.location).into_text()]);
        return match &tab.location {
            BrowserLocation::Directory(directory) => {
                dropped_into(note, FileDropTarget::Directory(directory.clone())).into()
            }
            BrowserLocation::Trash
            | BrowserLocation::Search(_)
            | BrowserLocation::Network(_)
            | BrowserLocation::Administrator(_) => note,
        };
    }
    let list = match tab.view_mode() {
        // 只有真实文件夹才分栏看（`view_mode` 定的）。
        BrowserViewMode::Columns => return super::columns::columns(shell, pane),
        BrowserViewMode::Icons => icon_grid(browser, pane),
        BrowserViewMode::List => detail_list(browser, pane),
    };
    let list = list
        .focused(pane == browser.active_pane_id() && files_take_keys(shell))
        .on_focus(pane_focused(pane));
    // 每个位置一个列表：换了文件夹是另一份内容，滚动位置、条目都不从上一个文件夹带过来。
    let place = (
        tab.id,
        std::mem::discriminant(&tab.location),
        tab.location.directory().map(Path::to_path_buf),
    );
    let area: Element<MainShell> = with_file_menu(list, tab.current_directory());
    // 文件能放进这里：真实的文件夹、以管理员身份看着的，或者回收站（扔进去）。搜索结果、网络位置不是放东西的地方。
    let target = match &tab.location {
        BrowserLocation::Directory(directory) => Some(FileDropTarget::Directory(directory.clone())),
        BrowserLocation::Trash => Some(FileDropTarget::Trash),
        BrowserLocation::Administrator(directory) => {
            Some(FileDropTarget::AdministratorDirectory(directory.clone()))
        }
        BrowserLocation::Search(_) | BrowserLocation::Network(_) => None,
    };
    let area = match target {
        Some(target) => dropped_into(area, target).into(),
        None => area,
    };
    let area = area.key(place);
    match &tab.location {
        BrowserLocation::Administrator(directory) => {
            column![administrator_notice(shell, directory), area].into()
        }
        BrowserLocation::Search(search) => {
            column![search_bar(shell, search, tab.entries.len()), area].into()
        }
        BrowserLocation::Directory(_) | BrowserLocation::Trash | BrowserLocation::Network(_) => {
            area
        }
    }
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

/// 文件区正中几行灰字（为什么空着、为什么进不去）。
fn notice(lines: Vec<String>) -> Element<MainShell> {
    let lines = lines
        .into_iter()
        .map(|line| text(line).tone(Tone::Muted).into())
        .collect();
    container(column(lines).gap(12.0).align(Align::Center))
        .center()
        .width(fill())
        .height(fill())
        .into()
}

/// 按住选中的拖出去时拖走的：选中的那些文件的地址（`entries` 是这个列表照着画的那份）。
pub(super) fn dragged(
    entries: DirectoryEntrySnapshot,
) -> impl Fn(&MainShell, &Selection) -> Transfer + 'static {
    move |_: &MainShell, selection: &Selection| {
        carried(selection.iter().map(|index| entries[index].path()))
    }
}

/// 拖走这些文件。
fn carried<'p>(paths: impl Iterator<Item = &'p Path>) -> Transfer {
    let paths: Vec<PathBuf> = paths.map(Path::to_path_buf).collect();
    let uris = desktop_linux::serialize_file_uri_list(&paths);
    Transfer::Files(uris.lines().map(str::to_owned).collect())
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
fn opening(entry: &DirectoryEntry) -> Message {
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

/// 文件能放进窗格 `pane` 列表里的文件夹：拖着停在 `folder_of` 说是文件夹的那一项上它亮起来，放下就放进那个
/// 文件夹，停半秒打开它接着往里拖；停在别的项上照旧放进列表列的那个文件夹。自己拖着的放不进它们自己、它们里面、
/// 它们原来就在的那个文件夹。
pub(super) fn drops_into_folders(
    list: List<MainShell>,
    pane: BrowserPaneId,
    folder_of: impl Fn(&MainShell, usize) -> Option<PathBuf> + 'static,
) -> List<MainShell> {
    let folder_of = Rc::new(folder_of);
    let (dropped_into, rested_on) = (Rc::clone(&folder_of), Rc::clone(&folder_of));
    list.drop_into(
        move |shell: &MainShell, item, origin| {
            folder_of(shell, item).map_or(TransferKinds::NONE, |folder| {
                folder_takes(shell, folder, origin)
            })
        },
        move |shell: &mut MainShell, item, content, origin| {
            let folder = dropped_into(shell, item).expect("放下的是接了的那一项");
            let target = FileDropTarget::Directory(folder);
            shell.dispatch(Message::Dropped(target, content, origin));
        },
    )
    .on_drag_rest(move |shell: &mut MainShell, item| {
        let folder = rested_on(shell, item).expect("停住的是接了的那一项");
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
pub(super) fn folder(entry: &DirectoryEntry) -> Option<PathBuf> {
    (entry.followed_kind() == FileKind::Directory).then(|| entry.path().to_path_buf())
}

/// 列表里的文件夹接不接放进来的文件：真实文件夹、搜索结果里列着的接；回收站里的是扔掉的东西；以管理员身份看着
/// 的只放得进看着的那个文件夹（文件区接）。
fn rows_take_files(location: &BrowserLocation) -> bool {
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

/// 看得见的项交给状态机：缩略图、文件信息、搜索结果往下读都按它。状态机还是照 iced 列表的几何从滚动位置
/// 算看得见哪几行，这里把项换成那套几何下的位置交进去（阶段 4 改成直接收项）。
fn items_shown(
    items: Rc<ListRowLayout>,
    pane: BrowserPaneId,
) -> impl Fn(&mut MainShell, Range<usize>) {
    move |shell: &mut MainShell, shown: Range<usize>| {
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
            ScrollMotion::Resting,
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
                ListColumnKind::Name => column.grow(),
                ListColumnKind::Size => column.align(Align::End),
                _ => column,
            }
        })
        .collect();
    let scale = browser.user_config().list_view_density.scale();
    let row_height = (search_rows::row_height(location, ROW_HEIGHT) * scale).round();
    let icon_side = (ROW_ICON * scale).round();
    let items = browser.list_items(pane);
    let view = browser.pane_view(pane).expect("画的窗格都是现在有的");
    let list = details(items.item_count(), row_height, columns, {
        let items = Rc::clone(&items);
        let kinds = Rc::clone(&kinds);
        move |shell: &MainShell, item, column| {
            let view = shell.browser.pane_view(pane).expect("画的窗格都是现在有的");
            let kind = kinds[column];
            match items.row(view, items.item_row(item)).expect("项都在行流里") {
                ListTransferRow::Entry {
                    visible, transfer, ..
                } => entry_cell(shell, pane, visible.entry, transfer, kind, icon_side),
                ListTransferRow::DirectoryStatusRow { status, .. } => status_cell(status, kind),
                ListTransferRow::Placeholder { placeholder, .. } => {
                    placeholder_cell(shell, placeholder, kind, icon_side)
                }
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
    let keys = Rc::new(ItemKeys::new(Rc::clone(&items), view));
    let positions = Rc::clone(&keys);
    let rows_chosen = move |rows| Message::ListSelectionChosen(pane, rows);
    let list = list
        .order(
            move |item| keys.key(item),
            move |key| positions.position(key),
        )
        .selection(selection_shown(browser.list_selection(pane)))
        .on_select(chosen(rows_chosen))
        .on_menu_target(chosen(rows_chosen))
        .on_activate({
            let items = Rc::clone(&items);
            move |shell: &mut MainShell, item| {
                let view = shell.browser.pane_view(pane).expect("画的窗格都是现在有的");
                let opened = opening(items.item_entry(view, item));
                shell.dispatch(opened);
            }
        })
        .drag({
            let items = Rc::clone(&items);
            move |shell: &MainShell, selection: &Selection| {
                let view = shell.browser.pane_view(pane).expect("画的窗格都是现在有的");
                carried(selection.iter().map(|item| items.item_path(view, item)))
            }
        });
    let list = list.inert(items.inert_items());
    let pressed = Rc::clone(&items);
    let list = opens_on_middle_press(list, location, pane, move |shell: &MainShell, item| {
        let view = shell.browser.pane_view(pane).expect("画的窗格都是现在有的");
        pressed.item_entry(view, item)
    });
    let pointed = Rc::clone(&items);
    let list = follows_hover(list, browser, pane, move |shell: &MainShell, item| {
        let view = shell.browser.pane_view(pane).expect("画的窗格都是现在有的");
        pointed.pointed_path(view, item).map(Path::to_path_buf)
    });
    let list = match rows_take_files(location) {
        true => {
            let folders = Rc::clone(&items);
            drops_into_folders(list, pane, move |shell: &MainShell, item| {
                let view = shell.browser.pane_view(pane).expect("画的窗格都是现在有的");
                folder(folders.item_entry(view, item))
            })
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
    let list = match groups.is_empty() {
        true => list,
        false => list.groups(groups).group_rail(rail),
    };
    let list = match location.expands_entries_in_place() {
        true => {
            let toggled = Rc::clone(&items);
            list.outline(
                move |shell: &MainShell, item| {
                    let view = shell.browser.pane_view(pane).expect("画的窗格都是现在有的");
                    items.item_branch(view, item)
                },
                move |shell: &mut MainShell, item| {
                    let view = shell.browser.pane_view(pane).expect("画的窗格都是现在有的");
                    let directory = toggled.item_path(view, item).to_path_buf();
                    shell.dispatch(Message::ListDirectoryToggled(pane, directory));
                },
            )
        }
        false => list,
    };
    let sort = preferences.sort();
    let order = match sort.direction {
        SortDirection::Ascending => SortOrder::Ascending,
        SortDirection::Descending => SortOrder::Descending,
    };
    let sorted = visible
        .iter()
        .position(|column| column.kind.sort_field() == Some(sort.field));
    match sorted {
        Some(column) => list.sorted(column, order),
        None => list,
    }
}

/// 在列头上按右键：设置里摆在菜单里的各列，勾着的是显示着的，点了显示、藏起来；名称列一直在。
fn column_menu(shell: &MainShell, pane: BrowserPaneId) -> Vec<MenuItem<MainShell>> {
    let browser = &shell.browser;
    let location = &browser.pane_tab(pane).location;
    let columns = browser.user_config().list_view_preferences.columns();
    browser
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
                _ => item.on_press(move |shell: &mut MainShell| {
                    shell.dispatch(Message::ListColumnVisibilityToggled(kind));
                }),
            }
        })
        .collect()
}

/// 状态机给的选中换成列表认的样子。
fn selection_shown(chosen: ListSelection) -> Selection {
    Selection::new(chosen.ranges, chosen.anchor, chosen.cursor)
}

/// 条目那一项的一格：名字那一格是图标和名字（同名的正在传进来时图标上一圈进度），别的格是这一列的值。
fn entry_cell(
    shell: &MainShell,
    pane: BrowserPaneId,
    entry: &DirectoryEntry,
    transfer: Option<&TransferPlaceholder>,
    kind: ListColumnKind,
    icon_side: f32,
) -> Element<MainShell> {
    let browser = &shell.browser;
    let selected = browser.pane_tab(pane).selected_paths.contains(entry.path());
    match kind {
        ListColumnKind::Name => {
            let icon = entry_icon(shell, entry, icon_side, LIST_THUMBNAIL_EDGE);
            let icon = entry_marks::with_pending_badge(shell, icon, entry, icon_side);
            let icon = match transfer {
                Some(transfer) => with_progress(icon, transfer, icon_side),
                None => icon,
            };
            let tone = match selected {
                true => Tone::OnAccentSoft,
                false => Tone::Text,
            };
            let search = browser
                .pane_view(pane)
                .and_then(|view| view.location.search());
            let detail = search.and_then(|search| search.detail(entry.path()));
            let name = search_rows::name_lines(shell, detail, entry, tone, selected);
            let mut parts = vec![icon, space(NAME_GAP, 0).into(), name];
            parts.extend(entry_marks::git_mark(shell, entry, TextSize::Body));
            if let Some(dots) = tag_dots(shell, entry) {
                parts.extend([space(NAME_GAP, 0).into(), dots]);
            }
            entry_marks::faded_entry(shell, entry, row(parts).align(Align::Center).into())
        }
        kind => text(column_text(browser, entry, &entry.metadata(), kind))
            .size(TextSize::Caption)
            .tone(match selected {
                true => Tone::OnAccentSoft,
                false => Tone::Muted,
            })
            .into(),
    }
}

/// 展开的文件夹是空的、读不了时，它下面那一项：名字那一格一句灰字。
fn status_cell(status: VisibleEntryStatusRow, kind: ListColumnKind) -> Element<MainShell> {
    let line = match status {
        VisibleEntryStatusRow::Error => tr!("Could not load"),
        VisibleEntryStatusRow::Empty => tr!("No items"),
    };
    match kind {
        ListColumnKind::Name => text(line).size(TextSize::Caption).tone(Tone::Muted).into(),
        _ => space(0, 0).into(),
    }
}

/// 正在传进来、还没落地的那一项：图标上一圈进度，名字是灰的，别的格空着。
fn placeholder_cell(
    shell: &MainShell,
    placeholder: &TransferPlaceholder,
    kind: ListColumnKind,
    icon_side: f32,
) -> Element<MainShell> {
    match kind {
        ListColumnKind::Name => {
            let browser = &shell.browser;
            let file_kind = match placeholder.is_directory {
                true => FileKind::Directory,
                false => FileKind::File,
            };
            let icon = named_entry_icon(
                browser.user_config().file_icon_style,
                file_kind,
                OsStr::new(&placeholder.name),
            );
            let icon = shell
                .pictures
                .entry_icon(icon, browser.is_dark(), icon_side);
            row![
                with_progress(icon, placeholder, icon_side),
                space(NAME_GAP, 0),
                text(placeholder.name.as_str()).tone(Tone::Muted),
            ]
            .align(Align::Center)
            .into()
        }
        _ => space(0, 0).into(),
    }
}

/// 图标上叠一圈传输进度；还没开始、不知道多大时是空的一圈。
fn with_progress(
    icon: Element<MainShell>,
    transfer: &TransferPlaceholder,
    side: f32,
) -> Element<MainShell> {
    let fraction = f64::from(transfer.progress.unwrap_or(0.0));
    layers(vec![icon, progress_ring(Some(fraction)).size(side).into()]).into()
}

/// 列表报的各列宽配上是哪一列。
fn with_kinds(kinds: &[ListColumnKind], widths: &[f32]) -> Vec<(ListColumnKind, f32)> {
    kinds.iter().copied().zip(widths.iter().copied()).collect()
}

/// 图标网格一格一个根层条目（不展开）；分组时格子按组排，和条目的顺序不一样，格子、条目的下标按
/// [`GridItems`](crate::app::grid_items::GridItems) 换。
fn icon_grid(browser: &FileBrowser, pane: BrowserPaneId) -> List<MainShell> {
    let icon_edge = browser.user_config().icons_icon_edge();
    let thumbnail_edge = crate::icon_grid_geometry::thumbnail_edge(icon_edge);
    let edge = icon_edge as f32;
    let icon_side = (edge * 0.6).round();
    let entries = browser.pane_tab(pane).entries.clone();
    let items = browser.grid_items(pane);
    let (built, keys, positions) = (Rc::clone(&items), Rc::clone(&items), Rc::clone(&items));
    let (opened, pressed, pointed) = (Rc::clone(&items), Rc::clone(&items), Rc::clone(&items));
    let (dragged_items, folders) = (Rc::clone(&items), Rc::clone(&items));
    let (key_entries, position_entries) = (entries.clone(), entries.clone());
    let (opened_entries, pointed_entries, folder_entries) =
        (entries.clone(), entries.clone(), entries.clone());
    let cells_chosen = move |cells| Message::GridSelectionChosen(pane, cells);
    let grid = grid(
        entries.len(),
        (edge + 28.0, icon_side + 64.0),
        move |shell: &MainShell, item| {
            let browser = &shell.browser;
            let index = built.entry(item);
            let entry = &browser.pane_tab(pane).entries[index];
            let tone = match browser
                .pane_tab(pane)
                .selected_paths
                .contains_entry(&browser.pane_tab(pane).entries, index)
            {
                true => Tone::OnAccentSoft,
                false => Tone::Text,
            };
            let label = match entry_marks::git_mark(shell, entry, TextSize::Body) {
                Some(mark) => row(vec![name(shell, entry, tone), mark]).into(),
                None => name(shell, entry, tone),
            };
            let cell = column![grid_icon(shell, entry, icon_side, thumbnail_edge), label]
                .gap(8.0)
                .padding(10)
                .align(Align::Center)
                .width(edge + 16.0);
            entry_marks::faded_entry(shell, entry, cell.into())
        },
    )
    // 和详细列表用同一种键：两种看法之间切换时认得出是同一个条目，从原来的地方滑过去。
    .order(
        move |item| ItemKey::Entry(key_entries[keys.entry(item)].path().to_path_buf()),
        move |key| match key {
            ItemKey::Entry(path) => position_entries
                .position(path)
                .map(|entry| positions.item(entry)),
            ItemKey::Placeholder(_) | ItemKey::Status(_) => None,
        },
    )
    .selection(selection_shown(browser.grid_selection_in(pane, &items)))
    .on_select(chosen(cells_chosen))
    .on_menu_target(chosen(cells_chosen))
    .on_activate(move |shell: &mut MainShell, item| {
        shell.dispatch(opening(&opened_entries[opened.entry(item)]));
    })
    .drag(move |_: &MainShell, selection: &Selection| {
        carried(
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
        Some(pointed_entries[pointed.entry(item)].path().to_path_buf())
    });
    match rows_take_files(location) {
        true => drops_into_folders(grid, pane, move |_: &MainShell, item| {
            folder(&folder_entries[folders.entry(item)])
        }),
        false => grid,
    }
}

/// 点进、Tab 进窗格里的文件列表时，这个窗格成了活动的：按下已经选中的那一项（选中没变）也算。
pub(super) fn pane_focused(pane: BrowserPaneId) -> impl Fn(&mut MainShell, bool) {
    move |shell: &mut MainShell, focused| {
        if focused {
            shell.dispatch(Message::PaneFocused(pane));
        }
    }
}

/// 文字框（搜索、改名、编辑地址、超级输入框）开着时键盘归它，不然归文件列表。摆工具栏时也不归文件列表：
/// 文件区压暗了，键归面板（筛选框）。
pub(super) fn files_take_keys(shell: &MainShell) -> bool {
    let browser = &shell.browser;
    !shell.search_focused
        && browser.renaming.is_none()
        && browser.address_editing.is_none()
        && browser.super_box.is_none()
        && browser.toolbar_editing.is_none()
        // 终端拿着键盘，或者开着它的回看搜索（键在搜索框里）：都不是文件区的。
        && !browser.terminal_panel.is_focused()
}

/// 条目的名字；正在改名的那个是改名框。
pub(super) fn name(shell: &MainShell, entry: &DirectoryEntry, tone: Tone) -> Element<MainShell> {
    sized_name(shell, entry, tone, TextSize::Body)
}

/// 同 [`name`]，名字按 `size` 那一档的字号（分栏的字跟着密度）。改名框照常大小。
pub(super) fn sized_name(
    shell: &MainShell,
    entry: &DirectoryEntry,
    tone: Tone,
    size: TextSize,
) -> Element<MainShell> {
    let browser = &shell.browser;
    if browser.renaming.as_deref() != Some(entry.path()) {
        return text(entry.name().to_string_lossy())
            .size(size)
            .tone(tone)
            .into();
    }
    let mut input = text_input(browser.rename_input.as_str());
    let focus = shell
        .rename_focus
        .as_ref()
        .filter(|(path, _)| path == entry.path());
    if let Some((_, range)) = focus {
        input = input.select_on_focus(range.clone());
    }
    input
        .focused(focus.is_some())
        .invalid(browser.rename_hint().is_some())
        .on_change(|shell: &mut MainShell, name| shell.dispatch(Message::RenameInputChanged(name)))
        .on_submit(|shell: &mut MainShell| shell.dispatch(Message::RenameSelected))
        .on_cancel(|shell: &mut MainShell| shell.dispatch(Message::RenameCanceled))
        .width(fill())
        .into()
}

/// 条目的缩略图（做好了的话），不然是类型图标（文件夹设了颜色、小图标就按样式画）；画的是链接指向的东西时右下角
/// 叠小箭头角标。和 iced 版、文件选择窗口是同一套（`bennu_tondo::entry_looks`）。`edge` 是向状态机要的缩略图多大。
pub(super) fn entry_icon(
    shell: &MainShell,
    entry: &DirectoryEntry,
    side: f32,
    edge: u32,
) -> Element<MainShell> {
    let browser = &shell.browser;
    let thumbnail = browser
        .thumbnail_cache
        .ready_for_entry(entry, edge)
        .and_then(|ready| shell.thumbnail(ready));
    let picture = match thumbnail {
        Some(thumbnail) => tondo_ui::image(thumbnail).width(side).height(side).into(),
        None => shell.pictures.styled_entry_icon(
            file_entry_icon(browser.user_config().file_icon_style, entry),
            entry.folder_style(),
            browser.is_dark(),
            side,
        ),
    };
    shell.pictures.with_link_badge(picture, entry, side)
}

/// 大图的图标：标签圆点叠在图标右上角（大图的名字下面没地方放）。
fn grid_icon(
    shell: &MainShell,
    entry: &DirectoryEntry,
    side: f32,
    edge: u32,
) -> Element<MainShell> {
    let icon = entry_icon(shell, entry, side, edge);
    let icon = entry_marks::with_pending_badge(shell, icon, entry, side);
    let Some(dots) = tag_dots(shell, entry) else {
        return icon;
    };
    let dots = container(dots)
        .align_x(Align::End)
        .align_y(Align::Start)
        .width(side)
        .height(side);
    tondo_ui::layers(vec![icon, dots.into()]).into()
}

/// 文件名旁的标签圆点，没有标签时没有。
pub(super) fn tag_dots(shell: &MainShell, entry: &DirectoryEntry) -> Option<Element<MainShell>> {
    shell.pictures.tag_dots(entry, shell.browser.is_dark())
}
