//! 画廊：中间一张大的，下面写它的名字、大小、时间，底下一条小的（[`tondo_ui::filmstrip`]）。小的选中谁，大的就是谁；
//! 没选着东西时大的是第一项，不替用户选上（[`FileBrowser::gallery_entry`]）。

use std::num::NonZeroUsize;
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use bennu_preview::tondo_panel::{gallery_preview, kept_image};
use bennu_tondo::entry_parts::{entry_part, entry_picture, over_its_icon, EntryPart};
use file_core::{DirectoryEntry, DirectoryMetadataAvailability, FileKind};
use tondo_ui::{
    column, container, delayed, fill, filmstrip, gestures, image, layers, paragraph, progress_ring,
    row, space, stage, swap, text, Align, Element, Length, List, Swap, TextSize, Tone,
};

use super::entry_items::{of_entries, pane_shown};
use super::files::{
    entry_icon, opening, placeholder_icon, renamable, status_line, tag_dots, with_transfer,
};
use super::menu::with_picture_menu;
use super::{entry_marks, MainShell};
use crate::app::gallery::{CAPTION_HEIGHT, FILM_ICON, FILM_PADDING, PICTURE_PADDING};
use crate::app::FileBrowser;
use crate::list_cell_text::column_text;
use crate::model::{BrowserPaneId, ListColumnKind, Message, PreviewState};
use crate::thumbnail_cache::{LIST_THUMBNAIL_EDGE, PREVIEW_THUMBNAIL_MAX_EDGE};
use crate::transfer_placeholder_view::ListTransferRow;

/// 没有预览可看的（文件夹、不认识的文件）画多大的图标。
const LARGE_ICON: f32 = 160.0;
/// 新的一项还没读好时，原来那张再留多久才换成新的图标；读得更久的（大文档要先转一遍）多久以后转圈。
const OLD_PICTURE_STAYS: Duration = Duration::from_millis(200);
const LOADING_DELAY: Duration = Duration::from_millis(500);
const LOADING_RING: f32 = 24.0;
/// 名字和下一行之间：改名的输入框比字高一圈，不压着下一行。
const CAPTION_GAP: f32 = 8.0;
const NAME_LINES: NonZeroUsize = NonZeroUsize::new(1).expect("不是零");

/// 底下那条小的。
pub(super) fn film(browser: &FileBrowser, pane: BrowserPaneId) -> List<MainShell> {
    let items = browser.list_items(pane);
    let built = Rc::clone(&items);
    let side = FILM_ICON + 2.0 * FILM_PADDING;
    let film = filmstrip(
        items.item_count(),
        (side, side),
        move |shell: &MainShell, item| {
            let row = built.row(pane_shown(shell, pane), built.item_row(item));
            match row.expect("项都在行流里") {
                ListTransferRow::Entry { visible } => film_cell(shell, pane, visible.entry),
                ListTransferRow::Placeholder { placeholder, .. } => {
                    let icon = placeholder_icon(shell, placeholder, FILM_ICON);
                    let target = &placeholder.target;
                    centered(entry_part(pane, target, EntryPart::Icon, icon))
                }
                ListTransferRow::DirectoryStatusRow { status, .. } => centered(status_line(status)),
                ListTransferRow::GroupHeader { .. } => unreachable!("组头不是项"),
            }
        },
    )
    .on_shown_runs(
        move |shell: &mut MainShell, shown: &[Range<usize>], motion| {
            shell.dispatch(Message::GridShown(pane, shown.to_vec(), motion));
        },
    );
    of_entries(film, browser, pane, &items)
}

fn film_cell(shell: &MainShell, pane: BrowserPaneId, entry: &DirectoryEntry) -> Element<MainShell> {
    let thumbnail = shell.entry_thumbnail(entry, LIST_THUMBNAIL_EDGE);
    let icon = entry_icon(shell, entry, thumbnail, FILM_ICON);
    let icon = entry_marks::with_pending_badge(shell, icon, entry, FILM_ICON);
    let transfer = shell.browser.transfer_ring(entry.path());
    let icon = with_transfer(icon, transfer, FILM_ICON);
    let icon = entry_part(pane, entry.path(), EntryPart::Icon, icon);
    entry_marks::faded_entry(shell, entry, centered(icon))
}

/// 大的那张、它的名字，和底下那条 `film`。一项都没有时只有一条空的。
pub(super) fn gallery(
    shell: &MainShell,
    pane: BrowserPaneId,
    film: Element<MainShell>,
) -> Element<MainShell> {
    let item = shell.browser.gallery_item(pane);
    let shown = match item {
        Some(item) => looked_at(shell, pane, item),
        None => space(fill(), fill()).into(),
    };
    let both = column![swap(shown.key(item.is_some())).crossfading(), film];
    stage(both.width(fill()).height(fill()))
}

/// 大的那张（第 `item` 项）和它的名字。
fn looked_at(shell: &MainShell, pane: BrowserPaneId, item: usize) -> Element<MainShell> {
    let items = shell.browser.list_items(pane);
    let entry = items.item_entry(pane_shown(shell, pane), item);
    let picture = container(picture(shell, pane, entry))
        .padding(PICTURE_PADDING)
        .width(fill())
        .height(fill());
    let caption = container(swap(caption(shell, pane, entry)).crossfading())
        .width(fill())
        .height(CAPTION_HEIGHT);
    let both = column![picture, caption].width(fill()).height(fill());
    let focuses = focuses(pane);
    let both = gestures(both).on_press(move |shell: &mut MainShell, _, _| focuses(shell));
    with_picture_menu(both, pane, item)
}

/// 点大图、点它旁边，都换成用这个窗格。
fn focuses(pane: BrowserPaneId) -> impl Fn(&mut MainShell) {
    move |shell: &mut MainShell| shell.dispatch(Message::PaneFocused(pane))
}

/// 大的那张：正在用的窗格画主窗口里那一份预览；没有预览可看的画它的图标，别的窗格画手上最清楚的那张图。
fn picture(shell: &MainShell, pane: BrowserPaneId, entry: &DirectoryEntry) -> Swap<MainShell> {
    let browser = &shell.browser;
    let framed = |path: &Path, picture| entry_picture(pane, path, picture);
    let homed = |path: &Path, shown| over_its_icon(pane, path, shown);
    if let Some(kept) = browser.kept_gallery_picture(pane) {
        return kept_image(shell, kept, framed, homed, focuses(pane));
    }
    let previewed = pane == browser.active_pane_id() && browser.main_window_shows_preview();
    if let Some(preview) = previewed
        .then(|| gallery_preview(shell, framed, homed))
        .flatten()
    {
        return preview;
    }
    let still = homed(entry.path(), swap(still(shell, pane, entry)));
    let state = browser.preview_engine.preview.as_ref();
    if previewed && matches!(state, Some(PreviewState::Loading(_))) {
        let loading = layers![still, waiting()].width(fill()).height(fill());
        let loading = Element::from(loading).key("还没读好");
        let loading = swap(loading).crossfading().holding(OLD_PICTURE_STAYS);
        return homed(entry.path(), loading);
    }
    still
}

/// 没有预览时的样子，双击打开它。
fn still(shell: &MainShell, pane: BrowserPaneId, entry: &DirectoryEntry) -> Element<MainShell> {
    let thumbnail = shell.entry_thumbnail(entry, PREVIEW_THUMBNAIL_MAX_EDGE);
    let look = (entry.path().to_path_buf(), thumbnail.is_some());
    // 飞过来、飞走时从画着的那一块算：图铺满给它的地方，图标只有中间那么大。
    let still = match thumbnail {
        Some(thumbnail) => {
            let picture = image(thumbnail).width(fill()).height(fill());
            entry_picture(pane, entry.path(), picture)
        }
        None => {
            let icon = entry_icon(shell, entry, None, LARGE_ICON);
            let icon = entry_picture(pane, entry.path(), icon);
            centered(entry_marks::faded_entry(shell, entry, icon))
        }
    };
    let opened = opening(entry);
    let focuses = focuses(pane);
    let still = gestures(still)
        .on_press(move |shell: &mut MainShell, _, _| focuses(shell))
        .on_double_click(move |shell: &mut MainShell, _, _| shell.dispatch(opened.clone()));
    Element::from(still).key(look)
}

/// 读得久的：大图标下面转圈。
fn waiting() -> Element<MainShell> {
    let ring = delayed(progress_ring(None).size(LOADING_RING), LOADING_DELAY);
    container(ring)
        .align_x(Align::Center)
        .align_y(Align::End)
        .padding(PICTURE_PADDING)
        .width(fill())
        .height(fill())
        .into()
}

/// 名字（只选着它一个时点一下就改）和它后面的标记，下一行是文件夹还是多大、什么时候改的。
fn caption(shell: &MainShell, pane: BrowserPaneId, entry: &DirectoryEntry) -> Element<MainShell> {
    let part = |part, content| entry_part(pane, entry.path(), part, content);
    let name = paragraph(entry.name().to_string_lossy())
        .width(Length::Shrink)
        .max_lines(NAME_LINES)
        .selectable(false);
    let path = entry.path().to_path_buf();
    let focuses = focuses(pane);
    let name = gestures(renamable(shell, entry, Align::Center, name)).on_press(
        move |shell: &mut MainShell, _, _| {
            let browser = &shell.browser;
            let chosen = &browser.tab().selected_paths;
            if browser.active_pane_id() == pane && chosen.len() == 1 && chosen.contains(&path) {
                shell.dispatch(Message::BeginRename(path.clone()));
            } else {
                focuses(shell);
            }
        },
    );
    let name = part(EntryPart::Name, name.into());
    let mark = entry_marks::git_mark(shell, entry, TextSize::Body)
        .map(|mark| part(EntryPart::GitMark, mark));
    let dots = tag_dots(shell, entry).map(|dots| part(EntryPart::TagDots, dots));
    let name = row(std::iter::once(name).chain(mark).chain(dots).collect())
        .gap(6.0)
        .align(Align::Center);
    let facts = facts(&shell.browser, entry);
    let details = text(facts.clone())
        .size(TextSize::Caption)
        .tone(Tone::Muted);
    // 文件信息读到了才写全：一整行化成新的，不往两边跳开。
    let details = swap(Element::from(details).key(facts)).crossfading();
    let lines = column![name, details].gap(CAPTION_GAP).align(Align::Center);
    centered(lines).key(entry.path())
}

/// 名字下面那一行：文件夹说是文件夹，文件说多大；再是什么时候改的。文件信息还没读到时先不写。
fn facts(browser: &FileBrowser, entry: &DirectoryEntry) -> String {
    let metadata = entry.metadata();
    let read = metadata.filesystem_availability == DirectoryMetadataAvailability::Complete;
    let written = |kind| column_text(browser, entry, &metadata, kind);
    let what = match entry.followed_kind() {
        FileKind::Directory => Some(tr!("Folder")),
        FileKind::File | FileKind::Symlink | FileKind::Other => {
            read.then(|| written(ListColumnKind::Size))
        }
    };
    let changed = read.then(|| written(ListColumnKind::Modified));
    let facts: Vec<String> = what.into_iter().chain(changed).collect();
    facts.join(" · ")
}

fn centered(content: impl Into<Element<MainShell>>) -> Element<MainShell> {
    container(content)
        .center()
        .width(fill())
        .height(fill())
        .into()
}

#[cfg(test)]
#[path = "gallery_tests.rs"]
mod tests;
