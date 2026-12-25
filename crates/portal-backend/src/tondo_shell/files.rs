//! 文件区：详细列表或图标网格，画的是会话现在的行（`session.rows()`）。选中、展开、排序都交给会话，下次描述照它画；
//! 列表自己认点、Ctrl 点、Shift 点、框选，认完的选中整个交给会话（`EntriesChosen`）。读的时候、读不了、空着时
//! 正中几行灰字。

use std::num::NonZeroUsize;
use std::path::PathBuf;

use bennu_localization::tr;
use bennu_preview::entry_icons::file_entry_icon;
use bennu_preview::formatting::{entry_kind_label, format_file_size, format_system_time};
use bennu_theme::icons::IconSymbol;
use bennu_tondo::entry_parts::{entry_part, EntryPart};
use bennu_ui_types::window;
use file_core::entry::{DirectoryEntry, FileKind};
use file_core::{DirectoryMetadataAvailability, SortDirection};
use tondo_ui::{
    awaiting, column, container, details, fill, grid, icon, paragraph, row, swap, text, Align,
    Branch, Column, Element, Fold, Length, List, ScrollMotion, Selection, SortOrder, TextSize,
    Tone,
};

use super::PortalShell;
use crate::picker_session::{
    DirectoryListing, ListColumn, PickerLocation, PickerSession, PickerViewMode, SessionMessage,
    ICON_GRID_EDGE,
};

const ROW_HEIGHT: f32 = 34.0;
/// 搜到正文的搜索结果一行多高：名字一行、摘要一行（和主窗口一样）。
const TWO_LINE_HEIGHT: f32 = 52.0;
/// 读得这么久还没读完才说在读（和预览的「加载中」一样）。
const WAITING_DELAY: std::time::Duration = std::time::Duration::from_millis(500);
const ROW_ICON: f32 = 20.0;
/// 大图一格：照主窗口的算法（图标占格边的六成，左右各留 14，下面留出三行名字，说明字号的行高 17），格边是门户大图
/// 那一档。
const GRID_EDGE: f32 = ICON_GRID_EDGE as f32;
const GRID_ICON: f32 = (GRID_EDGE * 0.6).round();
const GRID_CELL: (f32, f32) = (
    GRID_EDGE + 28.0,
    GRID_ICON + GRID_GAP + 17.0 * NAME_LINES.get() as f32 + 2.0 * GRID_PADDING,
);
const GRID_GAP: f32 = 8.0;
const GRID_PADDING: f32 = 10.0;
const NAME_LINES: NonZeroUsize = NonZeroUsize::new(3).expect("不是零");

/// `under` 是横着滚的内容能滑到左边多远（[`tondo_ui::Strip::slides_under`]）。
pub(super) fn files(
    portal: window::Id,
    session: &PickerSession,
    under: f32,
) -> Element<PortalShell> {
    // 分栏和列表、大图是两种控件，整块换；列表和大图之间由列表自己变。条目都从原来的地方飞过去
    // （[`bennu_tondo::entry_parts`]）。
    let in_columns = session.view_mode() == PickerViewMode::Columns;
    let shown = container(content(portal, session, under))
        .width(fill())
        .height(fill());
    swap(Element::from(shown).key(in_columns)).flying().into()
}

/// 文件区里画的是哪一种：换了一种，旧的淡掉。
#[derive(Clone, Copy, Hash)]
enum Shown {
    Failed,
    Empty,
    Entries,
}

/// 换了地方时旧的留着，读好了才淡掉；走进去的从右边挪过来，走出来的从左边。
fn content(portal: window::Id, session: &PickerSession, under: f32) -> Element<PortalShell> {
    let searching = matches!(session.location(), PickerLocation::Search(_));
    let (kind, shown) = match session.listing() {
        // 稍等才出现：瞬间读完就不闪。
        DirectoryListing::Pending => {
            let reading = notice(vec![match searching {
                true => tr!("Searching..."),
                false => tr!("Reading the folder..."),
            }]);
            return awaiting(reading, WAITING_DELAY).into();
        }
        DirectoryListing::Failed(details) => {
            let failed = match searching {
                true => tr!("Search failed"),
                false => tr!("Could not open this folder"),
            };
            (Shown::Failed, notice(vec![failed, details.clone()]))
        }
        DirectoryListing::Ready(_) if session.rows().is_empty() => {
            (Shown::Empty, notice(vec![session.empty_message()]))
        }
        DirectoryListing::Ready(_) => {
            let list = match session.view_mode() {
                PickerViewMode::Icons => icon_grid(portal, session),
                PickerViewMode::List => detail_list(portal, session).slides_under(under),
                PickerViewMode::Columns => {
                    return super::columns::columns(portal, session, under);
                }
            };
            (Shown::Entries, super::editing::with_file_menu(portal, list))
        }
    };
    // 换了位置是另一份内容：滚动位置、条目都不从上一处带过来。分栏里换文件夹是各栏自己换。
    let place = match session.view_mode() {
        PickerViewMode::Columns => None,
        PickerViewMode::List | PickerViewMode::Icons => session.location().directory(),
    };
    let outer = place
        .into_iter()
        .flat_map(|place| place.ancestors().skip(1));
    let outer = outer.flat_map(|outer| {
        let kinds = [Shown::Failed, Shown::Empty, Shown::Entries];
        kinds.map(|kind| (kind, Some(outer)))
    });
    swap(shown.key((kind, place))).nested(outer).into()
}

/// 一行或几行灰字，放在文件区正中。
fn notice(lines: Vec<String>) -> Element<PortalShell> {
    let lines = lines
        .into_iter()
        .map(|line| text(line).tone(Tone::Muted).into())
        .collect();
    container(tondo_ui::column(lines).gap(12.0).align(Align::Center))
        .center()
        .width(fill())
        .height(fill())
        .into()
}

fn session_of(shell: &PortalShell, portal: window::Id) -> Option<&PickerSession> {
    shell.daemon.windows.get(&portal)
}

/// 会话的选中、键盘光标换成列表认的样子：连着的选中并成一段。
fn shown_selection(session: &PickerSession) -> Selection {
    let mut ranges: Vec<std::ops::Range<usize>> = Vec::new();
    for (index, row) in session.rows().iter().enumerate() {
        if !session.entry_selected(row.entry.path()) {
            continue;
        }
        match ranges.last_mut() {
            Some(last) if last.end == index => last.end = index + 1,
            _ => ranges.push(index..index + 1),
        }
    }
    let cursor = session.cursor_path().and_then(|cursor| {
        session
            .rows()
            .iter()
            .position(|row| row.entry.path() == cursor)
    });
    Selection::new(ranges, cursor, cursor)
}

/// 右键菜单对着、又没选中的那一行。
fn menu_ring(session: &PickerSession) -> Selection {
    let rows = session.rows();
    session
        .unselected_menu_target(None)
        .and_then(|target| rows.iter().position(|row| row.entry.path() == target))
        .map_or_else(Selection::default, Selection::only)
}

/// 列表认完的选中交给会话：按行换成路径。
fn chosen(portal: window::Id) -> impl Fn(&mut PortalShell, Selection) + 'static {
    picked(portal, |paths, cursor| SessionMessage::EntriesChosen {
        paths,
        cursor,
    })
}

/// 右键菜单对着的那几个交给会话。
fn menu_target(portal: window::Id) -> impl Fn(&mut PortalShell, Selection) + 'static {
    picked(portal, |paths, _| SessionMessage::MenuTargeted {
        lane: None,
        paths,
    })
}

/// 列表认完的那几行换成路径（和刚点的那一个），包进 `message` 交给会话。
fn picked(
    portal: window::Id,
    message: fn(Vec<PathBuf>, Option<PathBuf>) -> SessionMessage,
) -> impl Fn(&mut PortalShell, Selection) + 'static {
    move |shell: &mut PortalShell, selection: Selection| {
        let Some(session) = session_of(shell, portal) else {
            return;
        };
        let path = |index: usize| {
            session
                .rows()
                .get(index)
                .map(|row| row.entry.path().to_path_buf())
        };
        let paths: Vec<PathBuf> = selection.iter().filter_map(path).collect();
        let cursor = selection.cursor().and_then(path);
        shell.session_message(portal, message(paths, cursor));
    }
}

/// 双击、回车：文件夹走进去，文件选中确认（会话按选择器的种类定）。
fn activated(portal: window::Id) -> impl Fn(&mut PortalShell, usize) + 'static {
    move |shell: &mut PortalShell, index| {
        let Some(path) = session_of(shell, portal)
            .and_then(|session| session.rows().get(index))
            .map(|row| row.entry.path().to_path_buf())
        else {
            return;
        };
        shell.session_message(portal, SessionMessage::EntryDoubleClicked { path });
    }
}

fn detail_list(portal: window::Id, session: &PickerSession) -> List<PortalShell> {
    let columns = session.list_columns();
    let shown_columns = columns
        .iter()
        .map(|column| {
            let shown = Column::new(column.label(), column.width());
            match column {
                ListColumn::Name => shown.grow(),
                ListColumn::Size => shown.align(Align::End),
                ListColumn::Location | ListColumn::Modified | ListColumn::Kind => shown,
            }
        })
        .collect();
    let row_height = match session.shows_search_snippets() {
        true => TWO_LINE_HEIGHT,
        false => ROW_HEIGHT,
    };
    let list = details(
        session.rows().len(),
        row_height,
        shown_columns,
        move |shell: &PortalShell, index, column| {
            let Some(session) = session_of(shell, portal) else {
                return tondo_ui::space(0, 0).into();
            };
            let row = &session.rows()[index];
            cell(shell, portal, session, &row.entry, columns[column])
        },
    )
    .striped()
    .selection(shown_selection(session))
    .on_select(chosen(portal))
    .menu_on(menu_ring(session))
    .on_menu_target(menu_target(portal))
    .on_activate(activated(portal))
    .on_shown(shown(portal))
    .on_sort(move |shell: &mut PortalShell, column| {
        shell.session_message(
            portal,
            SessionMessage::SortColumnClicked {
                column: columns[column],
            },
        );
    })
    .outline(
        move |shell: &PortalShell, index| {
            let Some(row) = session_of(shell, portal).and_then(|session| session.rows().get(index))
            else {
                return Branch {
                    depth: 0,
                    fold: Fold::Leaf,
                };
            };
            let fold = match row.entry.followed_kind() {
                FileKind::Directory if row.is_open => Fold::Open,
                FileKind::Directory => Fold::Closed,
                FileKind::File | FileKind::Symlink | FileKind::Other => Fold::Leaf,
            };
            Branch {
                depth: row.depth,
                fold,
            }
        },
        move |shell: &mut PortalShell, index| {
            let Some(path) = session_of(shell, portal)
                .and_then(|session| session.rows().get(index))
                .map(|row| row.entry.path().to_path_buf())
            else {
                return;
            };
            shell.session_message(portal, SessionMessage::EntryExpandToggled { path });
        },
    );
    let sorted = session.active_sort().and_then(|sort| {
        let column = columns
            .iter()
            .position(|column| sort.direction_of(*column).is_some())?;
        let order = match sort.direction_of(columns[column])? {
            SortDirection::Ascending => SortOrder::Ascending,
            SortDirection::Descending => SortOrder::Descending,
        };
        Some((column, order))
    });
    match sorted {
        Some((column, order)) => list.sorted(column, order),
        None => list,
    }
}

/// 名字的颜色：选中的垫着淡底，用那上面看得清的；选不了的（选文件夹时的文件）淡下去。
fn name_tone(session: &PickerSession, entry: &DirectoryEntry) -> Tone {
    match session.entry_selected(entry.path()) {
        true => Tone::OnAccentSoft,
        false if session.entry_dimmed(entry) => Tone::Faint,
        false => Tone::Text,
    }
}

/// 一行的一格：名字那一格是图标和名字，别的格是这一列的值。
fn cell(
    shell: &PortalShell,
    portal: window::Id,
    session: &PickerSession,
    entry: &DirectoryEntry,
    column: ListColumn,
) -> Element<PortalShell> {
    let metadata = entry.metadata();
    let known = metadata.filesystem_availability == DirectoryMetadataAvailability::Complete;
    let value = |value: String| {
        entry_part(
            (),
            entry.path(),
            EntryPart::Column(column as usize),
            text(value).tone(match session.entry_selected(entry.path()) {
                true => Tone::OnAccentSoft,
                false => Tone::Muted,
            }),
        )
    };
    match column {
        ListColumn::Name => {
            let part = |part, content| entry_part((), entry.path(), part, content);
            let tone = name_tone(session, entry);
            let name = super::editing::entry_name(shell, portal, session, entry, tone);
            let mut parts = vec![
                part(EntryPart::Icon, entry_icon(shell, session, entry, ROW_ICON)),
                part(EntryPart::Name, name),
            ];
            let dots = shell.pictures.tag_dots(entry, shell.dark());
            parts.extend(dots.map(|dots| part(EntryPart::TagDots, dots)));
            row(parts).gap(10.0).align(Align::Center).into()
        }
        ListColumn::Location => {
            let folder = entry.path().parent().unwrap_or(entry.path());
            let shown = match folder.strip_prefix(session.home_dir()) {
                Ok(inside) if inside.as_os_str().is_empty() => "~".to_owned(),
                Ok(inside) => format!("~/{}", inside.display()),
                Err(_) => folder.display().to_string(),
            };
            value(shown)
        }
        ListColumn::Modified => {
            let modified = metadata
                .modified
                .filter(|_| known)
                .map_or_else(|| "-".to_owned(), format_system_time);
            value(modified)
        }
        // 调用方不收这种格式、但能转换过去的文件：大小一栏写要转成什么（确认时先转换）。
        ListColumn::Size => {
            let size = match session.conversion_target(entry) {
                Some(target) => tr!("Convert to %1", target.extension().to_ascii_uppercase()),
                None if entry.kind() == FileKind::Directory || !known => "-".to_owned(),
                None => format_file_size(metadata.len),
            };
            value(size)
        }
        ListColumn::Kind => value(entry_kind_label(entry)),
    }
}

fn icon_grid(portal: window::Id, session: &PickerSession) -> List<PortalShell> {
    grid(
        session.rows().len(),
        GRID_CELL,
        move |shell: &PortalShell, index| {
            let Some(session) = session_of(shell, portal) else {
                return tondo_ui::space(0, 0).into();
            };
            let entry = &session.rows()[index].entry;
            let name = paragraph(entry.name().to_string_lossy())
                .max_lines(NAME_LINES)
                .align(Align::Center)
                .width(Length::Hug)
                .size(TextSize::Caption)
                .tone(name_tone(session, entry));
            let name =
                super::editing::renamable(shell, portal, session, entry, Align::Center, name);
            column![
                grid_icon(shell, session, entry),
                entry_part((), entry.path(), EntryPart::Name, name),
            ]
            .gap(GRID_GAP)
            .padding(GRID_PADDING)
            .align(Align::Center)
            .width(GRID_CELL.0)
            // 占满这一格：几行的名字挨在一起时，图标照样在一条线上。
            .height(fill())
            .into()
        },
    )
    .selection(shown_selection(session))
    .on_select(chosen(portal))
    .menu_on(menu_ring(session))
    .on_menu_target(menu_target(portal))
    .on_activate(activated(portal))
    .on_shown(shown(portal))
}

/// 大图的图标；标签圆点叠在右上角（名字是居中的，旁边放不下）。
fn grid_icon(
    shell: &PortalShell,
    session: &PickerSession,
    entry: &DirectoryEntry,
) -> Element<PortalShell> {
    let part = |part, content| entry_part((), entry.path(), part, content);
    let icon = entry_icon(shell, session, entry, GRID_ICON);
    let icon = part(EntryPart::Icon, icon);
    let Some(dots) = shell.pictures.tag_dots(entry, shell.dark()) else {
        return icon;
    };
    let dots = container(part(EntryPart::TagDots, dots))
        .align_x(Align::End)
        .align_y(Align::Start)
        .width(GRID_ICON)
        .height(GRID_ICON);
    tondo_ui::layers(vec![icon, dots.into()]).into()
}

/// 列表或大图生成了哪几项：会话照它排缩略图、读扩展属性。
fn shown(
    portal: window::Id,
) -> impl Fn(&mut PortalShell, std::ops::Range<usize>, ScrollMotion) + 'static {
    move |shell: &mut PortalShell, shown, motion| {
        let shown = SessionMessage::EntriesShown {
            lane: None,
            shown,
            motion,
        };
        shell.session_message(portal, shown);
    }
}

/// 条目的图标：做好了缩略图（图片、视频、设了封面的文件夹）就画缩略图，坏链接画警告，其余按设置里的文件图标风格。
pub(super) fn entry_icon(
    shell: &PortalShell,
    session: &PickerSession,
    entry: &DirectoryEntry,
    side: f32,
) -> Element<PortalShell> {
    let thumbnail = session.entry_thumbnail(entry).and_then(|(ready, smaller)| {
        shell.thumbnail(&ready.image_handle()).or_else(|| {
            let mut thumbnails = shell.thumbnails.borrow_mut();
            thumbnails.at_hand(&smaller?.image_handle())
        })
    });
    if let Some(thumbnail) = thumbnail {
        let picture = tondo_ui::image(thumbnail).width(side).height(side).into();
        return shell.pictures.with_link_badge(picture, entry, side);
    }
    if entry.is_broken_symlink() {
        return icon(shell.pictures.symbol(IconSymbol::TriangleAlert))
            .size(side)
            .tone(Tone::Danger)
            .into();
    }
    let look = &shell.daemon.look;
    let icon = shell.pictures.styled_entry_icon(
        file_entry_icon(look.file_icon_style, entry),
        entry.folder_style(),
        shell.dark(),
        side,
    );
    shell.pictures.with_link_badge(icon, entry, side)
}
