//! 图标在左，名字在右，名字下面一行小字写是什么、多大：平铺一行排几个，内容一行一个、还写什么时候改的。文件夹都能就地
//! 展开：平铺里的排在它那一行下面，内容里的接在它下面。

use std::num::NonZeroUsize;
use std::ops::Range;
use std::rc::Rc;

use bennu_preview::formatting::entry_kind_label;
use bennu_tondo::entry_parts::{entry_part, EntryPart};
use file_core::DirectoryEntry;
use tondo_ui::{
    awaited, column, container, fill, list, paragraph, row, tiles, Align, Edges, Element, Length,
    List, TextSize, Tone,
};

use super::entry_items::{grouped_with_rail, of_entries, pane_shown, unfolding};
use super::entry_line::{
    column_value, facts, name_with_marks, placeholder_line, with_marks, ColumnWords,
};
use super::files::{peeking_icon, renamable, status_line};
use super::shown_item::{shown_item, ShownEntry, ShownItem};
use super::{entry_marks, MainShell};
use crate::app::FileBrowser;
use crate::model::{BrowserPaneId, ListColumnKind, Message};
use crate::transfer_placeholder_view::ListRowLayout;

/// 平铺一格里字至少多宽；图标上下、内容里图标上下一共空多少（逻辑像素）。
const TILE_TEXT_WIDTH: f32 = 172.0;
const TILE_ROOM: f32 = 20.0;
const CONTENT_ROOM: f32 = 20.0;
const PADDING: f32 = 10.0;
const ICON_GAP: f32 = 12.0;
/// 名字、下面那行小字多高，中间隔多少：格子再小也放得下。
const NAME_LINE: f32 = 19.0;
const FACTS_LINE: f32 = 16.0;
const LINE_GAP: f32 = 2.0;
/// 文件夹的画占图标中间的六分之五：展开的箭头叠在画的右下角上，不是图标的。
const FOLDER_CORNER: f32 = 5.0 / 6.0;

/// 一项长什么样。
#[derive(Clone, Copy, PartialEq)]
struct Look {
    icon_side: f32,
    thumbnail_edge: u32,
    name_lines: NonZeroUsize,
    /// 和名字同一行、靠右另写的。
    aside: Option<ListColumnKind>,
}

pub(super) fn tile_grid(browser: &FileBrowser, pane: BrowserPaneId) -> List<MainShell> {
    let (icon_side, thumbnail_edge) = browser.user_config().tile_icon();
    let text_height = NAME_LINE + LINE_GAP + FACTS_LINE;
    let height = icon_side.max(text_height) + TILE_ROOM;
    // 放得下就让长名字折成两行。
    let spare = ((height - PADDING - text_height) / NAME_LINE) as usize;
    let look = Look {
        icon_side,
        thumbnail_edge,
        name_lines: NonZeroUsize::MIN.saturating_add(spare.min(1)),
        aside: None,
    };
    let items = browser.list_items(pane);
    let width = icon_side + ICON_GAP + TILE_TEXT_WIDTH + 2.0 * PADDING;
    let grid = tiles(
        items.item_count(),
        (width, height),
        captioned_item(pane, Rc::clone(&items), look),
    )
    .look("平铺")
    .unfolded(items.unfolded())
    .unfold_corner(
        Align::Start,
        PADDING + icon_side * (1.0 + FOLDER_CORNER) / 2.0,
        height / 2.0 + icon_side * FOLDER_CORNER / 3.0,
    );
    finished(grid, browser, pane, &items)
}

pub(super) fn content_rows(browser: &FileBrowser, pane: BrowserPaneId) -> List<MainShell> {
    let (icon_side, thumbnail_edge) = browser.user_config().content_icon();
    let text_height = NAME_LINE + LINE_GAP + FACTS_LINE;
    let look = Look {
        icon_side,
        thumbnail_edge,
        name_lines: NonZeroUsize::MIN,
        aside: Some(ListColumnKind::Modified),
    };
    let items = browser.list_items(pane);
    let rows = list(
        items.item_count(),
        icon_side.max(text_height) + CONTENT_ROOM,
        captioned_item(pane, Rc::clone(&items), look),
    )
    .look("内容");
    finished(rows, browser, pane, &items)
}

fn finished(
    list: List<MainShell>,
    browser: &FileBrowser,
    pane: BrowserPaneId,
    items: &Rc<ListRowLayout>,
) -> List<MainShell> {
    let list = list.on_shown_runs(
        move |shell: &mut MainShell, shown: &[Range<usize>], motion| {
            shell.dispatch(Message::GridShown(pane, shown.to_vec(), motion));
        },
    );
    let list = of_entries(list, browser, pane, items);
    grouped_with_rail(unfolding(list, browser, pane, items), items)
}

/// 第几项长什么样。
fn captioned_item(
    pane: BrowserPaneId,
    items: Rc<ListRowLayout>,
    look: Look,
) -> impl Fn(&MainShell, usize) -> Element<MainShell> {
    move |shell: &MainShell, item| {
        let row = items.row(pane_shown(shell, pane), items.item_row(item));
        let row = row.expect("项都在行流里");
        let words = row.entry().map(|entry| Words::of(shell, entry, look));
        let shown = ShownItem::of_row(shell, pane, &row, (look.icon_side, look.thumbnail_edge));
        shown_item(pane, shown, (look, words), captioned_line)
    }
}

/// 名字以外写的字。
#[derive(PartialEq)]
struct Words {
    /// 名字下面那行，是不是写全了。
    facts: (String, bool),
    aside: Option<ColumnWords>,
}

impl Words {
    fn of(shell: &MainShell, entry: &DirectoryEntry, look: Look) -> Self {
        let what = Some(entry_kind_label(entry));
        Self {
            facts: facts(&shell.browser, entry, what, &[ListColumnKind::Size]),
            aside: (look.aside).map(|kind| ColumnWords::of(&shell.browser, entry, kind)),
        }
    }
}

fn captioned_line(
    shell: &MainShell,
    pane: BrowserPaneId,
    item: &ShownItem,
    (look, words): &(Look, Option<Words>),
) -> Element<MainShell> {
    let line = match item {
        ShownItem::Entry(shown) => {
            let words = words.as_ref().expect("条目都有字");
            captioned(shell, pane, shown, *look, words)
        }
        ShownItem::Incoming { member, .. } => placeholder_line(shell, pane, member, look.icon_side),
        ShownItem::Status(status, _) => status_line(*status),
    };
    container(line)
        .padding(Edges::symmetric(0.0, PADDING))
        .align_y(Align::Center)
        .width(fill())
        .height(fill())
        .into()
}

fn captioned(
    shell: &MainShell,
    pane: BrowserPaneId,
    shown: &ShownEntry,
    look: Look,
    words: &Words,
) -> Element<MainShell> {
    let entry = shown.entry();
    let (tone, faint) = match shown.selected {
        true => (Tone::OnAccentSoft, Tone::OnAccentSoft),
        false => (Tone::Text, Tone::Muted),
    };
    let icon = peeking_icon(shell, entry, shown.thumbnail.clone(), look.icon_side);
    let icon = with_marks(shell, pane, entry, icon, look.icon_side);
    let name = paragraph(entry.name().to_string_lossy())
        .max_lines(look.name_lines)
        .whole_when_cut()
        .width(Length::Hug)
        .tone(tone);
    let name = renamable(shell, entry, Align::Start, name);
    let name = name_with_marks(shell, pane, entry, name);
    let name = match &words.aside {
        Some(aside) => {
            let aside = column_value(pane, entry, aside, faint);
            let name = container(name).width(fill());
            row![name, aside].gap(ICON_GAP).align(Align::Center).into()
        }
        None => name,
    };
    let (facts, whole) = &words.facts;
    let caption = awaited(facts.as_str(), *whole)
        .size(TextSize::Caption)
        .tone(faint)
        .whole_when_cut();
    let caption = entry_part(pane, entry.path(), EntryPart::Facts, caption);
    let lines = column![name, caption].gap(LINE_GAP).width(fill());
    let line = row![icon, lines].gap(ICON_GAP).align(Align::Center);
    entry_marks::faded_entry(shell, entry, line.into())
}

#[cfg(test)]
#[path = "captioned_tests.rs"]
mod tests;
