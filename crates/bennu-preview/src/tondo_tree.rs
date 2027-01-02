//! 压缩包和文件夹的树。几万条也只生成看得见的那几行（[`list`] 自己管）；文件夹前面的小箭头、← → 展开收起；
//! 名字放不下时省略中间，扩展名看得到；每行带大小，够宽再带修改时间；底下一行总计，列表滚到哪都在原处。

use std::ffi::OsStr;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::SystemTime;

use bennu_localization::tr;
use file_core::FileKind;
use tondo_ui::{
    column, container, fill, list, row, space, text, Align, Branch, Edges, Element, Fold, List,
    Selection, TextSize, Tone,
};

use crate::engine::PreviewLoadSurface;
use crate::entry_icons::named_entry_icon;
use crate::folder_preview::{
    FolderListing, FolderNode, FolderPreview, FolderPreviewMessage, FolderUsage,
};
use crate::formatting::{format_file_size, format_system_time, short_time};
use crate::preview::{ArchiveSummary, PreviewSize, PreviewTreeEntry};
use crate::preview_message::PreviewMessage;
use crate::tondo_panel::PreviewHost;

const ROW_HEIGHT: f32 = 28.0;
const ICON: f32 = 16.0;
const GAP: f32 = 6.0;
const SIZE_WIDTH: f32 = 72.0;
const DATE_WIDTH: f32 = 112.0;
/// 预览窗口比这窄不显示修改时间，留给名字；停靠栏那一格一律不显示。
const DATE_MIN_PANEL_WIDTH: f32 = 520.0;
const INSET: f32 = 6.0;

/// 树里一个条目那一行，画这一回时从状态抄下来：列表按行号来要，一回里不变。
struct Line {
    name: String,
    kind: FileKind,
    branch: Branch,
    size: String,
    /// 面板不够宽时没有这一列；里面空着的是不知道什么时候改的。
    modified: Option<Option<SystemTime>>,
}

/// `window` 是预览窗口内容的大小。
fn dates_fit(surface: PreviewLoadSurface, window: PreviewSize) -> bool {
    surface == PreviewLoadSurface::StandaloneWindow && window.width >= DATE_MIN_PANEL_WIDTH
}

fn fold_of(kind: FileKind, expanded: bool) -> Fold {
    match (kind == FileKind::Directory, expanded) {
        (false, _) => Fold::Leaf,
        (true, false) => Fold::Closed,
        (true, true) => Fold::Open,
    }
}

/// 压缩包。
pub(crate) fn archive_tree<H: PreviewHost>(
    entries: &[PreviewTreeEntry],
    summary: &ArchiveSummary,
    surface: PreviewLoadSurface,
    window_size: PreviewSize,
) -> Element<H> {
    if entries.is_empty() {
        return nothing_inside(tr!("Empty archive"));
    }
    let dates = dates_fit(surface, window_size);
    let (lines, ids): (Vec<Line>, Vec<usize>) = shown(entries)
        .map(|entry| {
            let line = Line {
                name: entry.name.clone(),
                kind: entry.kind,
                branch: Branch {
                    depth: entry.depth,
                    fold: fold_of(entry.kind, entry.is_expanded),
                },
                size: entry.len.map(format_file_size).unwrap_or_default(),
                modified: dates.then_some(entry.modified),
            };
            (line, entry.id)
        })
        .unzip();
    let lines: Rc<[Line]> = lines.into();
    let (drawn, shapes) = (Rc::clone(&lines), lines);
    let tree = list(drawn.len(), ROW_HEIGHT, move |host: &H, index| {
        line_row(host, &drawn[index])
    })
    .outline(
        move |_: &H, index| shapes[index].branch,
        move |host: &mut H, index| {
            host.dispatch_preview(PreviewMessage::PreviewTreeDirectoryToggled(ids[index]))
        },
    );
    with_total(tree, archive_total(summary))
}

/// 文件夹里的一行：条目，或展开的文件夹下面的一句状态（在读、读不了）。
enum FolderLine {
    Entry(Line, PathBuf),
    Note(usize, String),
}

impl FolderLine {
    fn branch(&self) -> Branch {
        match self {
            Self::Entry(line, _) => line.branch,
            Self::Note(depth, _) => Branch {
                depth: *depth,
                fold: Fold::Leaf,
            },
        }
    }
}

fn folder_lines(nodes: &[FolderNode], depth: usize, dates: bool, lines: &mut Vec<FolderLine>) {
    for node in nodes {
        let state = node.folder.as_deref();
        let expanded = state.is_some_and(|state| state.expanded);
        // 文件夹显示里面总大小，算完前空着。
        let size = match state {
            None => format_file_size(node.len),
            Some(state) if state.usage.settled => folder_size(state.usage),
            Some(_) => String::new(),
        };
        let line = Line {
            name: node.name.clone(),
            kind: node.kind,
            branch: Branch {
                depth,
                fold: fold_of(node.kind, expanded),
            },
            size,
            modified: dates.then_some(node.modified),
        };
        lines.push(FolderLine::Entry(line, node.path.clone()));
        let Some(state) = state.filter(|state| state.expanded) else {
            continue;
        };
        match &state.listing {
            FolderListing::Loaded(children) => folder_lines(children, depth + 1, dates, lines),
            FolderListing::NotLoaded | FolderListing::Waiting => {
                lines.push(FolderLine::Note(depth + 1, tr!("Reading…")));
            }
            FolderListing::Failed(error) => {
                lines.push(FolderLine::Note(
                    depth + 1,
                    tr!("Could not load: %1", error),
                ));
            }
        }
    }
}

/// 文件夹：点行选中，双击、回车打开。
pub(crate) fn folder_tree<H: PreviewHost>(
    folder: &FolderPreview,
    surface: PreviewLoadSurface,
    window_size: PreviewSize,
) -> Element<H> {
    let total = folder_total(folder.summary());
    if folder.entries().is_empty() {
        return column![nothing_inside(tr!("Empty directory")), total_line(total)].into();
    }
    let mut lines = Vec::new();
    folder_lines(
        folder.entries(),
        0,
        dates_fit(surface, window_size),
        &mut lines,
    );
    let notes: Vec<Range<usize>> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| matches!(line, FolderLine::Note(..)))
        .map(|(index, _)| index..index + 1)
        .collect();
    let selected = lines.iter().position(
        |line| matches!(line, FolderLine::Entry(_, path) if Some(path.as_path()) == folder.selected()),
    );
    let lines: Rc<[FolderLine]> = lines.into();
    let (drawn, shapes) = (Rc::clone(&lines), Rc::clone(&lines));
    let (toggled, chosen, opened) = (Rc::clone(&lines), Rc::clone(&lines), lines);
    let tree = list(
        drawn.len(),
        ROW_HEIGHT,
        move |host: &H, index| match &drawn[index] {
            FolderLine::Entry(line, _) => line_row(host, line),
            FolderLine::Note(_, message) => container(
                text(message.clone())
                    .size(TextSize::Caption)
                    .tone(Tone::Muted),
            )
            .width(fill())
            .into(),
        },
    )
    .outline(
        move |_: &H, index| shapes[index].branch(),
        move |host: &mut H, index| {
            if let FolderLine::Entry(_, path) = &toggled[index] {
                send_folder(host, FolderPreviewMessage::Toggled(path.clone()));
            }
        },
    )
    .inert(notes)
    .selection(selected.map(Selection::only).unwrap_or_default())
    .on_select(move |host: &mut H, selection: Selection| {
        if let Some(FolderLine::Entry(_, path)) = selection.cursor().map(|index| &chosen[index]) {
            send_folder(host, FolderPreviewMessage::Selected(path.clone()));
        }
    })
    .on_activate(move |host: &mut H, index| {
        if let FolderLine::Entry(line, path) = &opened[index] {
            host.dispatch_preview(PreviewMessage::FolderEntryOpened {
                path: path.clone(),
                kind: line.kind,
            });
        }
    });
    with_total(tree, total)
}

fn send_folder<H: PreviewHost>(host: &mut H, message: FolderPreviewMessage) {
    host.dispatch_preview(PreviewMessage::FolderPreview(message));
}

fn nothing_inside<H: PreviewHost>(words: String) -> Element<H> {
    container(text(words).tone(Tone::Muted))
        .center()
        .width(fill())
        .height(fill())
        .into()
}

fn total_line<H: PreviewHost>(line: String) -> Element<H> {
    container(text(line).size(TextSize::Caption).tone(Tone::Muted))
        .padding(Edges::symmetric(2.0, INSET))
        .into()
}

/// 树占满，底下一行总计。
fn with_total<H: PreviewHost>(tree: List<H>, total: String) -> Element<H> {
    column![
        container(Element::from(tree).keyboard_target())
            .padding(Edges::symmetric(0.0, INSET))
            .width(fill())
            .height(fill()),
        total_line(total),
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

/// 一行：类型图标（展开着的文件夹是打开的样子）、名字、大小、修改时间。
fn line_row<H: PreviewHost>(host: &H, line: &Line) -> Element<H> {
    let icon = named_entry_icon(host.file_icon_style(), line.kind, OsStr::new(&line.name));
    let icon = match line.branch.fold {
        Fold::Open => icon.opened(),
        Fold::Closed | Fold::Leaf => icon,
    };
    let detail = |words: String, width: f32| {
        text(words)
            .size(TextSize::Caption)
            .tone(Tone::Muted)
            .align(Align::End)
            .width(width)
    };
    let mut cells: Vec<Element<H>> = vec![
        host.entry_icon(icon, ICON),
        space(GAP, 0.0).into(),
        container(text(line.name.clone()).elide_middle().whole_when_cut())
            .width(fill())
            .into(),
        detail(line.size.clone(), SIZE_WIDTH).into(),
    ];
    if let Some(modified) = line.modified {
        let date = match modified {
            Some(time) => detail(short_time(time), DATE_WIDTH).whole(format_system_time(time)),
            None => detail(String::new(), DATE_WIDTH),
        };
        cells.push(date.into());
    }
    row(cells).align(Align::Center).width(fill()).into()
}

/// 「1234 个文件 · 56 个文件夹 · 解压后 2.3 GiB · 压缩到 31%」。
fn archive_total(summary: &ArchiveSummary) -> String {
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

/// 「120 个文件 · 8 个文件夹 · 共 2.3 GiB」；还在算时前面写「正在计算」。
fn folder_total(summary: FolderUsage) -> String {
    let mut parts = vec![tr!("%1 files", summary.usage.files)];
    if summary.usage.folders > 0 {
        parts.push(tr!("%1 folders", summary.usage.folders));
    }
    parts.push(tr!("%1 in total", folder_size(summary)));
    let line = parts.join(" · ");
    if summary.settled {
        line
    } else {
        tr!("Calculating… %1", line)
    }
}

/// 文件夹的大小：读不了的部分没算进来时写「≥」。
fn folder_size(usage: FolderUsage) -> String {
    let size = format_file_size(usage.usage.bytes);
    if usage.usage.unreadable > 0 {
        format!("≥ {size}")
    } else {
        size
    }
}
