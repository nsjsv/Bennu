//! 紧凑：小图标加名字，从上往下排满一列再换右边一列，整块横着滚。就地展开的文件夹里的接在它下面，往里缩一层。

use std::ops::Range;
use std::rc::Rc;

use tondo_ui::{
    columnar, container, fill, row, space, Align, Edges, Element, List, TextSize, Tone,
};

use super::entry_items::{grouped, of_entries, pane_shown, unfolding};
use super::entry_line::{marked_icon, name_with_marks, placeholder_line};
use super::files::{sized_name, status_line};
use super::{entry_marks, MainShell};
use crate::app::FileBrowser;
use crate::model::{BrowserPaneId, Message};
use crate::thumbnail_cache::LIST_THUMBNAIL_EDGE;
use crate::transfer_placeholder_view::ListTransferRow;

/// 图标以外给名字留多宽：字不跟着放大，这里也不变（逻辑像素）。
const NAME_ROOM: f32 = 222.0;
/// 一项多高、图标多大（默认大小）。
const ROW_HEIGHT: f32 = 28.0;
const ICON: f32 = 18.0;
/// 名字的字不跟着缩小：再小也留够一行字。
const MIN_ROW_HEIGHT: f32 = 22.0;
/// 图标和名字隔多远，比列表近：一项就这两样。
const NAME_GAP: f32 = 8.0;
const PADDING: f32 = 8.0;
/// 每深一层往里缩多少。
const INDENT: f32 = 16.0;
/// 展开的小圆钮离右边多远。
const TOGGLE_INSET: f32 = 15.0;

pub(super) fn compact_columns(browser: &FileBrowser, pane: BrowserPaneId) -> List<MainShell> {
    let scale = browser.user_config().compact_view_density.scale();
    let row_height = (ROW_HEIGHT * scale).round().max(MIN_ROW_HEIGHT);
    let icon_side = (ICON * scale).round();
    let items = browser.list_items(pane);
    let built = Rc::clone(&items);
    let list = columnar(
        items.item_count(),
        (icon_side + NAME_ROOM, row_height),
        move |shell: &MainShell, item| {
            let view = pane_shown(shell, pane);
            let depth = built.item_branch(view, item).depth;
            let row = built.row(pane_shown(shell, pane), built.item_row(item));
            let line = match row.expect("项都在行流里") {
                ListTransferRow::Entry { visible } => {
                    let entry = visible.entry;
                    let tab = shell.browser.pane_tab(pane);
                    let tone = match tab.selected_paths.contains(entry.path()) {
                        true => Tone::OnAccentSoft,
                        false => Tone::Text,
                    };
                    let thumbnail = shell.entry_thumbnail(entry, LIST_THUMBNAIL_EDGE);
                    let icon = marked_icon(shell, pane, entry, thumbnail, icon_side);
                    let name = sized_name(shell, entry, tone, TextSize::Body);
                    let name = name_with_marks(shell, pane, entry, name);
                    let line = row![icon, space(NAME_GAP, 0), name].align(Align::Center);
                    entry_marks::faded_entry(shell, entry, line.into())
                }
                ListTransferRow::Placeholder { placeholder, .. } => {
                    placeholder_line(shell, pane, placeholder, icon_side)
                }
                ListTransferRow::DirectoryStatusRow { status, .. } => status_line(status),
                ListTransferRow::GroupHeader { .. } => unreachable!("组头不是项"),
            };
            inset(line, depth)
        },
    )
    .unfold_corner(Align::End, -TOGGLE_INSET, row_height / 2.0)
    .on_shown_runs(
        move |shell: &mut MainShell, shown: &[Range<usize>], motion| {
            shell.dispatch(Message::GridShown(pane, shown.to_vec(), motion));
        },
    );
    let list = of_entries(list, browser, pane, &items);
    grouped(unfolding(list, browser, pane, &items), &items)
}

/// 占满一项，第 `depth` 层的往里缩。
fn inset(line: Element<MainShell>, depth: usize) -> Element<MainShell> {
    container(line)
        .padding(Edges {
            left: PADDING + INDENT * depth as f32,
            right: PADDING,
            ..Edges::ZERO
        })
        .align_y(Align::Center)
        .width(fill())
        .height(fill())
        .into()
}

#[cfg(test)]
#[path = "compact_tests.rs"]
mod tests;
