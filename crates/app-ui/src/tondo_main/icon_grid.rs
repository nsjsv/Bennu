//! 大图：图标网格，一格一个条目，就地展开的文件夹里的排在它那一行下面，分组时各组前面网格自己画组名。

use std::ffi::OsStr;
use std::num::NonZeroUsize;
use std::ops::Range;
use std::rc::Rc;

use bennu_tondo::entry_looks::on_upper_corner;
use bennu_tondo::entry_parts::{entry_part, EntryPart};
use file_core::{DirectoryEntry, FileKind};
use tondo_ui::{
    column, container, fill, grid, paragraph, Align, Element, Length, List, TextBlock, TextSize,
    Tone,
};

use super::entry_items::{grouped_with_rail, of_entries, pane_shown, unfolding};
use super::entry_line::with_marks;
use super::files::{entry_icon, placeholder_icon, renamable, status_line, tag_dots};
use super::{entry_marks, MainShell};
use crate::app::folder_photos::folder_photo_edge;
use crate::app::FileBrowser;
use crate::model::{BrowserPaneId, Message};
use crate::transfer_placeholder_view::ListTransferRow;

const PADDING: f32 = 10.0;
/// 图标和名字隔多远，名字那几行一共多高（逻辑像素，正文字号的行高 19）：每格一样高，短名字下面空着。
const NAME_GAP: f32 = 8.0;
const NAME_LINES: NonZeroUsize = NonZeroUsize::new(3).expect("不是零");
const NAME_HEIGHT: f32 = 19.0 * NAME_LINES.get() as f32;
/// 文件夹的画占图标中间的六分之五：展开的箭头叠在画的右下角上，不是图标的。
const FOLDER_CORNER: f32 = 5.0 / 6.0;

pub(super) fn icon_grid(browser: &FileBrowser, pane: BrowserPaneId) -> List<MainShell> {
    let icon_edge = browser.user_config().icons_icon_edge();
    let thumbnail_edge = bennu_theme::icon_grid_geometry::thumbnail_edge(icon_edge);
    let edge = icon_edge as f32;
    let icon_side = (edge * 0.6).round();
    let items = browser.list_items(pane);
    let built = Rc::clone(&items);
    let grid = grid(
        items.item_count(),
        (
            edge + 28.0,
            icon_side + NAME_GAP + NAME_HEIGHT + 2.0 * PADDING,
        ),
        move |shell: &MainShell, item| {
            let row = built.row(pane_shown(shell, pane), built.item_row(item));
            match row.expect("项都在行流里") {
                ListTransferRow::Entry { visible } => {
                    let sides = (edge, icon_side);
                    grid_cell(shell, pane, visible.entry, sides, thumbnail_edge)
                }
                ListTransferRow::Placeholder { placeholder, .. } => {
                    let part = |part, content| entry_part(pane, &placeholder.target, part, content);
                    let icon = placeholder_icon(shell, placeholder, icon_side);
                    let name = label(placeholder.name(), Tone::Muted);
                    let name = part(EntryPart::Name, name.into());
                    cell(part(EntryPart::Icon, icon), name, edge)
                }
                ListTransferRow::DirectoryStatusRow { status, .. } => {
                    container(status_line(status))
                        .center()
                        .width(edge + 16.0)
                        .height(icon_side + PADDING * 2.0)
                        .into()
                }
                ListTransferRow::GroupHeader { .. } => unreachable!("组头不是项"),
            }
        },
    )
    .unfolded(items.unfolded())
    .look("大图")
    .unfold_corner(
        Align::Center,
        icon_side * FOLDER_CORNER / 2.0,
        PADDING + icon_side * FOLDER_CORNER,
    )
    .on_shown_runs(
        move |shell: &mut MainShell, shown: &[Range<usize>], motion| {
            shell.dispatch(Message::GridShown(pane, shown.to_vec(), motion));
        },
    );
    let grid = of_entries(grid, browser, pane, &items);
    grouped_with_rail(unfolding(grid, browser, pane, &items), &items)
}

/// 网格里一个条目：图标在上，名字在下。
fn grid_cell(
    shell: &MainShell,
    pane: BrowserPaneId,
    entry: &DirectoryEntry,
    (edge, icon_side): (f32, f32),
    thumbnail_edge: u32,
) -> Element<MainShell> {
    let tab = shell.browser.pane_tab(pane);
    let tone = match tab.selected_paths.contains(entry.path()) {
        true => Tone::OnAccentSoft,
        false => Tone::Text,
    };
    let part = |part, content| entry_part(pane, entry.path(), part, content);
    let name = renamable(shell, entry, Align::Center, label(entry.name(), tone));
    let name = part(EntryPart::Name, name);
    let thumbnail = shell.entry_thumbnail(entry, thumbnail_edge);
    let icon = entry_icon(shell, entry, thumbnail.clone(), icon_side);
    let icon = match entry.followed_kind() {
        FileKind::Directory => {
            let photos = match &thumbnail {
                Some(_) => Vec::new(),
                None => shell.folder_photos(entry.path(), folder_photo_edge(edge as u32)),
            };
            let (icons, dark) = (
                shell.browser.user_config().file_icon_style,
                shell.browser.is_dark(),
            );
            (shell.pictures).folder_with_photos(entry, icon, photos, icons, dark, icon_side)
        }
        _ => icon,
    };
    let icon = with_marks(shell, pane, entry, icon, icon_side);
    // 名字居中、折好几行，旁边没地方放标记：都叠在图标的角上，标签圆点右上，git 字母左上（左下是剪切、复制的角标）。
    let corner = |across, mark| on_upper_corner(mark, across, thumbnail.as_ref(), icon_side);
    let dots =
        tag_dots(shell, entry).map(|dots| corner(Align::End, part(EntryPart::TagDots, dots)));
    let mark = entry_marks::git_mark(shell, entry, TextSize::Body)
        .map(|mark| corner(Align::Start, part(EntryPart::GitMark, mark)));
    let icon = match (dots, mark) {
        (None, None) => icon,
        (dots, mark) => {
            tondo_ui::layers(std::iter::once(icon).chain(dots).chain(mark).collect()).into()
        }
    };
    entry_marks::faded_entry(shell, entry, cell(icon, name, edge))
}

/// 图标下面的名字：居中，排不下时最后一行省略中间，扩展名看得到。
fn label(name: &OsStr, tone: Tone) -> TextBlock {
    paragraph(name.to_string_lossy())
        .max_lines(NAME_LINES)
        .whole_when_cut()
        .align(Align::Center)
        .width(Length::Hug)
        .tone(tone)
}

fn cell(icon: Element<MainShell>, name: Element<MainShell>, edge: f32) -> Element<MainShell> {
    column![icon, name]
        .gap(NAME_GAP)
        .padding(PADDING)
        .align(Align::Center)
        .width(edge + 16.0)
        // 占满这一格：几行的名字挨在一起时，图标照样在一条线上。
        .height(fill())
        .into()
}

#[cfg(test)]
#[path = "icon_grid_tests.rs"]
mod tests;
