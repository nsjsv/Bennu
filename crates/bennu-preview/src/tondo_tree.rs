//! Tondo 画的压缩包树：和 iced 版（`preview_tree_panel`）看的是同一份条目（[`PreviewTreeEntry`]）。几万条也只生成
//! 看得见的那几行（[`list`] 自己管）；文件夹前面的小箭头、← → 展开收起；名字放不下时省略中间，扩展名看得到；
//! 底下一行总计，列表滚到哪都在原处。

use std::ffi::OsStr;
use std::rc::Rc;

use bennu_localization::tr;
use file_core::FileKind;
use tondo_ui::{
    column, container, fill, list, row, space, text, Align, Branch, Edges, Element, Fold, TextSize,
    Tone,
};

use crate::entry_icons::named_entry_icon;
use crate::formatting::format_file_size;
use crate::preview::{ArchiveSummary, PreviewTreeEntry};
use crate::preview_message::PreviewMessage;
use crate::tondo_panel::PreviewHost;

/// 每行一样高：和 iced 版一样。
const ROW_HEIGHT: f32 = 28.0;
const ICON: f32 = 16.0;
const GAP: f32 = 6.0;
const SIZE_WIDTH: f32 = 72.0;
const INSET: f32 = 6.0;

/// 树里一行，画这一回时从条目抄下来：列表按行号来要，一回里不变。
struct Line {
    id: usize,
    name: String,
    kind: FileKind,
    branch: Branch,
    size: String,
}

/// 压缩包：一棵能展开的树，底下一行总计。
pub(crate) fn archive_tree<H: PreviewHost>(
    entries: &[PreviewTreeEntry],
    summary: &ArchiveSummary,
) -> Element<H> {
    if entries.is_empty() {
        return container(text(tr!("Empty archive")).tone(Tone::Muted))
            .center()
            .width(fill())
            .height(fill())
            .into();
    }
    let lines: Rc<[Line]> = shown(entries)
        .map(|entry| Line {
            id: entry.id,
            name: entry.name.clone(),
            kind: entry.kind,
            branch: Branch {
                depth: entry.depth,
                fold: match (entry.is_directory(), entry.is_expanded) {
                    (false, _) => Fold::Leaf,
                    (true, false) => Fold::Closed,
                    (true, true) => Fold::Open,
                },
            },
            size: entry.len.map(format_file_size).unwrap_or_default(),
        })
        .collect();
    let (drawn, shapes, toggled) = (Rc::clone(&lines), Rc::clone(&lines), lines);
    let tree = list(drawn.len(), ROW_HEIGHT, move |host: &H, index| {
        line_row(host, &drawn[index])
    })
    .outline(
        move |_: &H, index| shapes[index].branch,
        move |host: &mut H, index| {
            host.dispatch_preview(PreviewMessage::PreviewTreeDirectoryToggled(
                toggled[index].id,
            ))
        },
    );
    column![
        container(tree)
            .padding(Edges::symmetric(0.0, INSET))
            .width(fill())
            .height(fill()),
        container(
            text(summary_line(summary))
                .size(TextSize::Caption)
                .tone(Tone::Muted)
        )
        .padding(Edges::symmetric(2.0, INSET)),
    ]
    .gap(GAP)
    .into()
}

/// 父文件夹都展开着的条目：压平的树里父项总在子项前面，一遍走完。
fn shown(entries: &[PreviewTreeEntry]) -> impl Iterator<Item = &PreviewTreeEntry> {
    let mut open = vec![false; entries.len()];
    entries.iter().filter(move |entry| {
        let visible = entry
            .parent
            .is_none_or(|parent| open.get(parent) == Some(&true));
        if let Some(slot) = open.get_mut(entry.id) {
            *slot = visible && entry.is_expanded;
        }
        visible
    })
}

/// 一行：类型图标（展开着的文件夹是打开的样子）、名字、大小。
fn line_row<H: PreviewHost>(host: &H, line: &Line) -> Element<H> {
    let icon = named_entry_icon(host.file_icon_style(), line.kind, OsStr::new(&line.name));
    let icon = match line.branch.fold {
        Fold::Open => icon.opened(),
        Fold::Closed | Fold::Leaf => icon,
    };
    row![
        host.entry_icon(icon, ICON),
        space(GAP, 0.0),
        container(text(line.name.clone()).elide_middle()).width(fill()),
        text(line.size.clone())
            .size(TextSize::Caption)
            .tone(Tone::Muted)
            .align(Align::End)
            .width(SIZE_WIDTH),
    ]
    .align(Align::Center)
    .width(fill())
    .into()
}

/// 「1234 个文件 · 56 个文件夹 · 解压后 2.3 GiB · 压缩到 31%」：和 iced 版一样。
fn summary_line(summary: &ArchiveSummary) -> String {
    let mut parts = vec![tr!("%1 files", summary.files)];
    if summary.folders > 0 {
        parts.push(tr!("%1 folders", summary.folders));
    }
    parts.push(tr!("%1 unpacked", format_file_size(summary.unpacked_bytes)));
    if summary.unpacked_bytes > 0 && summary.archive_bytes > 0 {
        let percent =
            (summary.archive_bytes as f64 / summary.unpacked_bytes as f64 * 100.0).round();
        parts.push(tr!("packed to %1%", percent));
    }
    parts.join(" · ")
}
