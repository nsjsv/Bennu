//! 分栏视图：左边是现在这个文件夹，每点开一个文件夹右边多一栏。一页几栏照设置里「显示几栏」，再多时横着滚，
//! 键盘在的那一栏和它右边开着的那一栏滑到看得见。每栏是一个列表：点、Ctrl 点、Shift 点、框选、上下键由它认，
//! 认完交给状态机；左右键、回车照快捷键表。栏中间的线拖着改宽。

use std::ops::Range;
use std::path::{Path, PathBuf};

use bennu_theme::icons::IconSymbol;
use bennu_theme::scroll_report::ScrollMotion;
use file_core::FileKind;
use tondo_ui::{
    container, fill, icon, list, row, space, strip, text, Align, App, Edges, Element, Selection,
    TextSize, TextSizes, Tone,
};

use super::files::{
    chosen, dragged, dropped_into, drops_into_folders, entry_icon, files_take_keys, folder,
    follows_hover, opens_on_middle_press, pane_focused, sized_name, tag_dots,
};
use super::menu::with_file_menu;
use super::{entry_marks, MainShell};
use crate::app::FileBrowser;
use crate::formatting::empty_location;
use crate::model::{
    BrowserPaneId, DirectoryEntrySnapshot, ExpandedDirectoryStatus, FileDropTarget, Message,
};
use crate::three_column_view::{column_directories_for_pane, ColumnGeometry};
use crate::thumbnail_cache::COLUMN_THUMBNAIL_EDGE;

const ICON: f32 = 20.0;
const NAME_GAP: f32 = 8.0;
const CHEVRON: f32 = 14.0;
const INSET: f32 = 6.0;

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
            column(
                shell,
                pane.id,
                directory,
                opened,
                active && focused == index,
            )
        })
        .collect();
    let shares = (0..directories.len())
        .map(|index| browser.column_page_share(index))
        .collect();
    strip(parts, browser.user_config().visible_column_count, shares)
        .reveal(focused..directories.len())
        .on_resize(|shell: &mut MainShell, column, share| {
            shell.dispatch(Message::ColumnShareDragged(column, share));
        })
        .on_resized(|shell: &mut MainShell, column, share| {
            shell.dispatch(Message::ColumnShareChosen(column, share));
        })
        .into()
}

/// `directory` 那一栏；`opened` 是它右边那一栏开着的文件夹（在这一栏里亮着）。
fn column(
    shell: &MainShell,
    pane: BrowserPaneId,
    directory: &Path,
    opened: Option<&Path>,
    focused: bool,
) -> Element<MainShell> {
    let browser = &shell.browser;
    let Some(entries) = browser
        .column_listing(pane, directory)
        .filter(|entries| !entries.is_empty())
    else {
        return dropped_into(
            column_message(browser, pane, directory),
            FileDropTarget::Directory(directory.to_path_buf()),
        )
        .into();
    };
    let density = browser.user_config().columns_view_density.scale();
    let size = density_text(&shell.theme().text, density);
    let geometry = ColumnGeometry::for_level(browser.user_config().columns_view_density);
    let row_height = geometry.entry_scroll_height;
    let selection = column_selection(browser, pane, entries, opened);
    let (rows, keys, positions) = (entries.clone(), entries.clone(), entries.clone());
    let (at, menu_at) = (directory.to_path_buf(), directory.to_path_buf());
    let shown_at = directory.to_path_buf();
    let list = list(
        entries.len(),
        row_height,
        move |shell: &MainShell, index| column_row(shell, pane, &rows, index, (density, size)),
    )
    .order(
        move |index| keys[index].path().to_path_buf(),
        move |path: &PathBuf| positions.position(path),
    )
    .selection(selection)
    .on_select(chosen(move |rows| {
        Message::ColumnSelectionChosen(pane, at.clone(), rows)
    }))
    .on_menu_target(chosen(move |rows| {
        Message::ColumnMenuTargeted(pane, menu_at.clone(), rows)
    }))
    .on_activate({
        let entries = entries.clone();
        move |shell: &mut MainShell, index| {
            shell.dispatch(Message::OpenPath(entries[index].path().to_path_buf()));
        }
    })
    // 状态机按滚动位置算看得见哪几行，读缩略图、补文件信息都按它。
    .on_shown(move |shell: &mut MainShell, shown: Range<usize>| {
        shell.dispatch(Message::ColumnScrolled(
            pane,
            shown_at.clone(),
            shown.start as f32 * row_height,
            shown.len() as f32 * row_height,
            ScrollMotion::Resting,
        ));
    })
    .focused(focused && files_take_keys(shell))
    .on_focus(pane_focused(pane))
    .drag(dragged(entries.clone()));
    let listed = directory.to_path_buf();
    let location = &browser.pane_tab(pane).location;
    let list = opens_on_middle_press(list, location, pane, move |shell: &MainShell, index| {
        let entries = shell
            .browser
            .column_listing(pane, &listed)
            .expect("按中键的那一栏是画着的");
        &entries[index]
    });
    let pointed = entries.clone();
    let list = follows_hover(list, browser, pane, move |_: &MainShell, index| {
        Some(pointed[index].path().to_path_buf())
    });
    // 分栏只看真实文件夹，栏里的文件夹都接放进来的文件。
    let folders = entries.clone();
    let list = drops_into_folders(list, pane, move |_: &MainShell, index| {
        folder(&folders[index])
    });
    dropped_into(
        with_file_menu(list, Some(directory)),
        FileDropTarget::Directory(directory.to_path_buf()),
    )
    .into()
}

/// 这一栏里选中的；没选这一栏里的东西时，右边开着的那个文件夹亮着（没有键盘焦点）。
fn column_selection(
    browser: &FileBrowser,
    pane: BrowserPaneId,
    entries: &DirectoryEntrySnapshot,
    opened: Option<&Path>,
) -> Selection {
    let tab = browser.pane_tab(pane);
    let position = |path: Option<&Path>| path.and_then(|path| entries.position(path));
    let ranges = tab.selected_paths.ranges_in(entries);
    if ranges.is_empty() {
        let opened = position(opened).map(|index| index..index + 1);
        return Selection::new(opened.into_iter().collect(), None, None);
    }
    Selection::new(
        ranges,
        position(tab.selection_anchor.as_deref()),
        position(tab.selected.as_deref()),
    )
}

/// 一行：图标、名字，文件夹后面一个小箭头；图标、箭头和行高一样跟着密度缩放（`density` 是倍数），名字按
/// 跟着密度挑的那一档字号。
fn column_row(
    shell: &MainShell,
    pane: BrowserPaneId,
    entries: &DirectoryEntrySnapshot,
    index: usize,
    (density, size): (f32, TextSize),
) -> Element<MainShell> {
    let entry = &entries[index];
    let selected = shell
        .browser
        .pane_tab(pane)
        .selected_paths
        .contains_entry(entries, index);
    let tone = match selected {
        true => Tone::OnAccentSoft,
        false => Tone::Text,
    };
    let side = (ICON * density).round();
    let picture = entry_icon(shell, entry, side, COLUMN_THUMBNAIL_EDGE);
    let mut parts = vec![
        entry_marks::with_pending_badge(shell, picture, entry, side),
        space(NAME_GAP, 0).into(),
        container(sized_name(shell, entry, tone, size))
            .width(fill())
            .into(),
    ];
    parts.extend(entry_marks::git_mark(shell, entry, size));
    parts.extend(tag_dots(shell, entry));
    if entry.followed_kind() == FileKind::Directory {
        parts.push(
            icon(shell.pictures.symbol(IconSymbol::ChevronRight))
                .size((CHEVRON * density).round())
                .tone(Tone::Faint)
                .into(),
        );
    }
    // 上下不留边，图标在格子里竖着居中：一格按密度是 26 高（默认），上下再各留 6 就放不下 20 的图标。
    let line = row(parts)
        .align(Align::Center)
        .padding(Edges {
            left: INSET,
            right: INSET,
            ..Edges::ZERO
        })
        .width(fill());
    entry_marks::faded_entry(shell, entry, line.into())
}

/// 没有条目的栏：进不去、空的；还在读时什么都不写。
fn column_message(
    browser: &FileBrowser,
    pane: BrowserPaneId,
    directory: &Path,
) -> Element<MainShell> {
    let tab = browser.pane_tab(pane);
    let status = tab
        .expanded_directories
        .get(directory)
        .map(|expanded| &expanded.status);
    let message = match status {
        Some(ExpandedDirectoryStatus::AccessDenied) => tr!("No permission to view this folder"),
        Some(ExpandedDirectoryStatus::Loading) => String::new(),
        Some(
            ExpandedDirectoryStatus::Loaded
            | ExpandedDirectoryStatus::Refreshing
            | ExpandedDirectoryStatus::Error,
        ) => empty_location(&tab.location).into_text(),
        // 第一栏：这个标签的文件夹。读完了才说空。
        None if tab.directory_collection_phase.is_discovering() => String::new(),
        None => empty_location(&tab.location).into_text(),
    };
    container(text(message).tone(Tone::Muted))
        .padding(16)
        .width(fill())
        .height(fill())
        .into()
}

/// 名字的字号跟着密度：照 iced 版（正文 × 密度）要多大，取离它最近的一档。字号是几档的：最挤的密度下一格 16 高，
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
