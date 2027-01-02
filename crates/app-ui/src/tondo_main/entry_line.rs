//! 一个条目画成一行时的几块，几种看法都从这里拿：带角标的图标、名字和它后面的标记、写成一行的文件信息。

use bennu_tondo::entry_looks::MARK_GAP;
use bennu_tondo::entry_parts::{entry_part, EntryPart};
use file_core::{DirectoryEntry, FileKind};
use tondo::Image;
use tondo_ui::{awaited, row, space, text, Align, Element, TextSize, Tone};

use super::files::{entry_icon, placeholder_icon, tag_dots, with_transfer};
use super::{entry_marks, MainShell};
use crate::app::FileBrowser;
use crate::list_cell_text::{column_text, whole_time};
use crate::model::{BrowserPaneId, ListColumnKind};
use file_operations::IncomingMember;

/// 图标和名字隔多远。
pub(super) const NAME_GAP: f32 = 10.0;

/// 条目的图标，叠着剪切、复制的角标和传输进度。
pub(super) fn marked_icon(
    shell: &MainShell,
    pane: BrowserPaneId,
    entry: &DirectoryEntry,
    thumbnail: Option<Image>,
    side: f32,
) -> Element<MainShell> {
    let icon = entry_icon(shell, entry, thumbnail, side);
    with_marks(shell, pane, entry, icon, side)
}

/// 条目画好了的图标 `icon` 叠上角标、传输进度。
pub(super) fn with_marks(
    shell: &MainShell,
    pane: BrowserPaneId,
    entry: &DirectoryEntry,
    icon: Element<MainShell>,
    side: f32,
) -> Element<MainShell> {
    let icon = entry_marks::with_pending_badge(shell, icon, entry, side);
    let transfer = shell.browser.transfer_ring(entry.path());
    let icon = with_transfer(icon, transfer, side);
    entry_part(pane, entry.path(), EntryPart::Icon, icon)
}

/// 画好了的 `name` 和它后面的标记：git 标记、标签圆点。
pub(super) fn name_with_marks(
    shell: &MainShell,
    pane: BrowserPaneId,
    entry: &DirectoryEntry,
    name: Element<MainShell>,
) -> Element<MainShell> {
    let part = |part, content| entry_part(pane, entry.path(), part, content);
    let name = part(EntryPart::Name, name);
    let mark = entry_marks::git_mark(shell, entry, TextSize::Body);
    let dots = tag_dots(shell, entry);
    if mark.is_none() && dots.is_none() {
        return name;
    }
    let mut line = vec![name];
    if let Some(mark) = mark {
        line.extend([space(MARK_GAP, 0).into(), part(EntryPart::GitMark, mark)]);
    }
    if let Some(dots) = dots {
        line.extend([space(NAME_GAP, 0).into(), part(EntryPart::TagDots, dots)]);
    }
    row(line).align(Align::Center).into()
}

/// 正在传进来、还没落地的那一项：图标上一圈进度，名字是灰的。分块和落地以后一样，落地后接着是同一个图标、同一圈进度。
pub(super) fn placeholder_line(
    shell: &MainShell,
    pane: BrowserPaneId,
    placeholder: &IncomingMember,
    side: f32,
) -> Element<MainShell> {
    let name = text(placeholder.name().to_string_lossy()).tone(Tone::Muted);
    let part = |part, content| entry_part(pane, &placeholder.target, part, content);
    row(vec![
        part(EntryPart::Icon, placeholder_icon(shell, placeholder, side)),
        space(NAME_GAP, 0).into(),
        part(EntryPart::Name, name.into()),
    ])
    .align(Align::Center)
    .into()
}

/// 名称以外的一种列写的字（大小、时间、类型）。
#[derive(PartialEq)]
pub(super) struct ColumnWords {
    kind: ListColumnKind,
    /// 还没读到的没有。
    text: Option<String>,
}

impl ColumnWords {
    pub(super) fn of(browser: &FileBrowser, entry: &DirectoryEntry, kind: ListColumnKind) -> Self {
        let text = column_text(browser, entry, &entry.metadata(), kind);
        Self { kind, text }
    }
}

/// 写着 `words` 的那一格，小一号。时间写的是短的，停一会儿看到全的；别的放不下才说全文。
pub(super) fn column_value(
    pane: BrowserPaneId,
    entry: &DirectoryEntry,
    words: &ColumnWords,
    tone: Tone,
) -> Element<MainShell> {
    let kind = words.kind;
    // 文件夹有几项不是哪儿都数：没数的写一横。
    let meanwhile = match kind == ListColumnKind::Size && entry.kind() == FileKind::Directory {
        true => "-",
        false => "",
    };
    let value = match &words.text {
        Some(text) => awaited(text.as_str(), true),
        None => awaited(meanwhile, false),
    };
    let value = value.size(TextSize::Caption).tone(tone);
    let value = match whole_time(&entry.metadata(), kind) {
        Some(whole) => value.whole(whole),
        None => value.whole_when_cut(),
    };
    entry_part(pane, entry.path(), EntryPart::Column(kind as usize), value)
}

/// `first` 后面写上文件多大、什么时候改的（`columns`），中间隔个点；文件夹写有几项。没读到的、还没数出来的先不写，另说
/// 是不是写全了。
pub(super) fn facts(
    browser: &FileBrowser,
    entry: &DirectoryEntry,
    first: Option<String>,
    columns: &[ListColumnKind],
) -> (String, bool) {
    let metadata = entry.metadata();
    let is_folder = entry.followed_kind() == FileKind::Directory;
    let columns = columns.iter().map(|kind| match kind {
        ListColumnKind::Size if is_folder => browser.folder_size_text(entry.path()),
        kind => column_text(browser, entry, &metadata, *kind),
    });
    let facts: Vec<Option<String>> = first.map(Some).into_iter().chain(columns).collect();
    let whole = facts.iter().all(Option::is_some);
    let written: Vec<String> = facts.into_iter().flatten().collect();
    (written.join(" · "), whole)
}
