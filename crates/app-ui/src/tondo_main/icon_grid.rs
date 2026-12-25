//! 大图：图标网格，一格一个条目，就地展开的文件夹里的排在它那一行下面，分组时各组前面网格自己画组名。

use std::ops::Range;
use std::rc::Rc;

use bennu_tondo::entry_parts::{entry_part, EntryPart};
use file_core::DirectoryEntry;
use tondo_ui::{column, container, grid, row, text, Align, Element, List, TextSize, Tone};

use super::entry_items::{of_entries, pane_shown};
use super::files::{entry_icon, name, placeholder_icon, status_line, tag_dots, with_transfer};
use super::{entry_marks, MainShell};
use crate::app::FileBrowser;
use crate::model::{BrowserPaneId, Message};
use crate::transfer_placeholder_view::ListTransferRow;

const PADDING: f32 = 10.0;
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
        (edge + 28.0, icon_side + 64.0),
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
                    let name = text(placeholder.name().to_string_lossy()).tone(Tone::Muted);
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
    .unfold_corner(
        icon_side * FOLDER_CORNER / 2.0,
        PADDING + icon_side * FOLDER_CORNER,
    )
    .on_shown_runs(
        move |shell: &mut MainShell, shown: &[Range<usize>], motion| {
            shell.dispatch(Message::GridShown(pane, shown.to_vec(), motion));
        },
    );
    of_entries(grid, browser, pane, &items)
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
    let name = part(EntryPart::Name, name(shell, entry, tone));
    let label = match entry_marks::git_mark(shell, entry, TextSize::Body) {
        Some(mark) => row(vec![name, part(EntryPart::GitMark, mark)]).into(),
        None => name,
    };
    let icon = entry_icon(shell, entry, icon_side, thumbnail_edge);
    let icon = entry_marks::with_pending_badge(shell, icon, entry, icon_side);
    let transfer = shell.browser.transfer_ring(entry.path());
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
        .padding(PADDING)
        .align(Align::Center)
        .width(edge + 16.0)
        .into()
}
