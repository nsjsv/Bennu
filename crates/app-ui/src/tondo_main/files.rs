//! 文件区：详细列表或图标网格，看的是现在这个标签的条目。选中、排序都交给状态机，下次描述照它画。

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use bennu_preview::entry_icons::file_entry_icon;
use bennu_theme::icons::IconSymbol;
use bennu_theme::scroll_report::ScrollMotion;
use file_core::{DirectoryEntry, FileKind, SortDirection};
use tondo::Transfer;
use tondo_ui::{
    button, column, container, context_menu, details, drop_area, fill, grid, row, space, text,
    text_input, Align, Column, Corner, Element, List, Selection, SortOrder, TextSize, Tone,
};

use super::search_bar::search_bar;
use super::{menu, MainShell};
use crate::app::admin_folders::AdminFolderMessage;
use crate::app::asks::read_failure_lines;
use crate::app::FileBrowser;
use crate::formatting::empty_location;
use crate::list_cell_text::column_text;
use crate::list_view::{ListGeometry, LIST_HEADER_HEIGHT};
use crate::model::{
    BrowserLocation, BrowserPaneId, BrowserViewMode, DirectoryEntrySnapshot, FileDropTarget,
    ListColumnConfig, ListColumnKind, ListSelection, Message,
};
use crate::thumbnail_cache::LIST_THUMBNAIL_EDGE;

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
                dropped_into(note, FileDropTarget::Directory(directory.clone()))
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
    let chosen = browser.list_selection(pane);
    let entries = tab.entries.clone();
    let positions = entries.clone();
    let list = list
        .order(
            move |index| entries[index].path().to_path_buf(),
            move |path: &PathBuf| positions.position(path),
        )
        .selection(Selection::new(chosen.ranges, chosen.anchor, chosen.cursor))
        .on_select(move |shell: &mut MainShell, selection: Selection| {
            let chosen = ListSelection {
                ranges: selection.ranges().to_vec(),
                anchor: selection.anchor(),
                cursor: selection.cursor(),
            };
            shell.dispatch(Message::ListSelectionChosen(pane, chosen));
        })
        .on_activate({
            let entries = tab.entries.clone();
            move |shell: &mut MainShell, index| {
                let entry = &entries[index];
                let path = entry.path().to_path_buf();
                let message = match entry.followed_kind() {
                    FileKind::Directory => Message::NavigateTo(path),
                    _ => Message::OpenPath(path),
                };
                shell.dispatch(message);
            }
        })
        .focused(pane == browser.active_pane_id() && files_take_keys(shell))
        .drag(dragged(tab.entries.clone()))
        .background(Tone::Card);
    // 每个位置一个列表：换了文件夹是另一份内容，滚动位置、条目都不从上一个文件夹带过来。
    let place = (
        tab.id,
        std::mem::discriminant(&tab.location),
        tab.location.directory().map(Path::to_path_buf),
    );
    let area: Element<MainShell> = context_menu(list, menu::file_menu).into();
    // 文件能放进这里：真实的文件夹，或者回收站（扔进去）。搜索结果、网络位置不是放东西的地方。
    let target = match &tab.location {
        BrowserLocation::Directory(directory) => Some(FileDropTarget::Directory(directory.clone())),
        BrowserLocation::Trash => Some(FileDropTarget::Trash),
        BrowserLocation::Search(_)
        | BrowserLocation::Network(_)
        | BrowserLocation::Administrator(_) => None,
    };
    let area = match target {
        Some(target) => dropped_into(area, target),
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
        let paths: Vec<PathBuf> = selection
            .iter()
            .map(|index| entries[index].path().to_path_buf())
            .collect();
        let uris = desktop_linux::serialize_file_uri_list(&paths);
        Transfer::Files(uris.lines().map(str::to_owned).collect())
    }
}

/// 文件放到 `content` 上就是放进 `target`。
pub(super) fn dropped_into(
    content: impl Into<Element<MainShell>>,
    target: FileDropTarget,
) -> Element<MainShell> {
    drop_area(content, move |shell: &mut MainShell, uris| {
        shell.dispatch(Message::FilesDropped(target.clone(), uris));
    })
    .into()
}

/// 看得见的行交给状态机：缩略图、文件信息、搜索结果往下读都按它。状态机还是照 iced 列表的几何从滚动位置
/// 算看得见哪几行，这里把行号换成那套几何下的位置交进去（阶段 4 改成直接收行号）。
fn rows_shown(browser: &FileBrowser, pane: BrowserPaneId) -> impl Fn(&mut MainShell, Range<usize>) {
    let row_height = ListGeometry::for_level(browser.user_config().list_view_density).row_height;
    move |shell: &mut MainShell, rows: Range<usize>| {
        let viewport = iced::Rectangle {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: rows.len() as f32 * row_height,
        };
        let offset_y = LIST_HEADER_HEIGHT + rows.start as f32 * row_height;
        shell.dispatch(Message::ListScrolled(
            pane,
            offset_y,
            viewport,
            ScrollMotion::Resting,
        ));
    }
}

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
    let row_height = (ROW_HEIGHT * scale).round();
    let icon_side = (ROW_ICON * scale).round();
    let cells = Rc::clone(&kinds);
    let list = details(
        browser.pane_tab(pane).entries.len(),
        row_height,
        columns,
        move |shell: &MainShell, index, column| {
            let browser = &shell.browser;
            let entry = &browser.pane_tab(pane).entries[index];
            let selected = browser
                .pane_tab(pane)
                .selected_paths
                .contains_entry(&browser.pane_tab(pane).entries, index);
            let tone = match selected {
                true => Tone::OnAccentSoft,
                false => Tone::Text,
            };
            match cells[column] {
                ListColumnKind::Name => row![
                    entry_icon(shell, entry, icon_side, LIST_THUMBNAIL_EDGE),
                    space(NAME_GAP, 0),
                    name(shell, entry, tone),
                ]
                .align(Align::Center)
                .into(),
                kind => text(column_text(browser, entry, &entry.metadata(), kind))
                    .size(TextSize::Caption)
                    .tone(match selected {
                        true => Tone::OnAccentSoft,
                        false => Tone::Muted,
                    })
                    .into(),
            }
        },
    )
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
    .on_shown(rows_shown(browser, pane));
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

/// 列表报的各列宽配上是哪一列。
fn with_kinds(kinds: &[ListColumnKind], widths: &[f32]) -> Vec<(ListColumnKind, f32)> {
    kinds.iter().copied().zip(widths.iter().copied()).collect()
}

fn icon_grid(browser: &FileBrowser, pane: BrowserPaneId) -> List<MainShell> {
    let icon_edge = browser.user_config().icons_icon_edge();
    let thumbnail_edge = crate::icon_grid_geometry::thumbnail_edge(icon_edge);
    let edge = icon_edge as f32;
    let icon_side = (edge * 0.6).round();
    grid(
        browser.pane_tab(pane).entries.len(),
        (edge + 28.0, icon_side + 64.0),
        move |shell: &MainShell, index| {
            let browser = &shell.browser;
            let entry = &browser.pane_tab(pane).entries[index];
            let tone = match browser
                .pane_tab(pane)
                .selected_paths
                .contains_entry(&browser.pane_tab(pane).entries, index)
            {
                true => Tone::OnAccentSoft,
                false => Tone::Text,
            };
            column![
                entry_icon(shell, entry, icon_side, thumbnail_edge),
                name(shell, entry, tone),
            ]
            .gap(8.0)
            .padding(10)
            .align(Align::Center)
            .width(edge + 16.0)
            .into()
        },
    )
}

/// 文字框（搜索、改名、编辑地址）开着时键盘归它，不然归文件列表。
pub(super) fn files_take_keys(shell: &MainShell) -> bool {
    let browser = &shell.browser;
    !shell.search_focused && browser.renaming.is_none() && browser.address_editing.is_none()
}

/// 条目的名字；正在改名的那个是改名框。
pub(super) fn name(shell: &MainShell, entry: &DirectoryEntry, tone: Tone) -> Element<MainShell> {
    let browser = &shell.browser;
    if browser.renaming.as_deref() != Some(entry.path()) {
        return text(entry.name().to_string_lossy()).tone(tone).into();
    }
    let mut input = text_input(browser.rename_input.as_str());
    let focus = shell
        .rename_focus
        .as_ref()
        .filter(|(path, _)| path == entry.path());
    if let Some((_, Some(range))) = focus {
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

/// 条目的缩略图（做好了的话），不然是类型图标。`edge` 是向状态机要的缩略图多大。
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
    if let Some(thumbnail) = thumbnail {
        return tondo_ui::image(thumbnail)
            .corner(Corner::Control)
            .width(side)
            .height(side)
            .into();
    }
    let icon = file_entry_icon(browser.user_config().file_icon_style, entry);
    shell.pictures.entry_icon(icon, browser.is_dark(), side)
}
