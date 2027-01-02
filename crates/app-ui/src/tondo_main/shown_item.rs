//! 列表里的一项画出来要看的全部（[`lazy`] 的依赖）：几样都和上次一样的连描述都不重新生成，滚过一列、往下走一项只花变了的那
//! 几项的时间，不跟着一屏有多少项涨。

use std::ops::Range;

use bennu_localization::UiLanguage;
use bennu_theme::file_icons::FileIconStyle;
use file_core::{DirectoryEntry, EntrySighting, FileKind};
use file_operations::{IncomingMember, RenameRejection};
use tondo::Image;
use tondo_ui::{lazy, Element, Photo};

use super::MainShell;
use crate::app::folder_photos::folder_photo_edge;
use crate::app::git_status::GitMark;
use crate::app::placed_items::TransferRing;
use crate::model::{BrowserPaneId, FileEntryContentModifier};
use crate::transfer_placeholder_view::ListTransferRow;
use crate::visible_entries::VisibleEntryStatusRow;

#[derive(PartialEq)]
pub(super) enum ShownItem {
    Entry(ShownEntry),
    /// 正在传进来、还没落地的。
    Incoming {
        member: IncomingMember,
        fraction: f32,
        icons: Icons,
    },
    /// 展开的文件夹是空的、读不了时，它下面那一句。
    Status(VisibleEntryStatusRow, UiLanguage),
}

#[derive(PartialEq)]
pub(super) struct ShownEntry {
    entry: EntrySighting,
    pub(super) selected: bool,
    pub(super) thumbnail: Option<Image>,
    /// 文件夹里露出来的照片。
    photos: Vec<Photo>,
    content: FileEntryContentModifier,
    transfer: TransferRing,
    git: Option<GitMark>,
    renaming: Option<Renaming>,
    icons: Icons,
    language: UiLanguage,
}

/// 正在改名的那一项：框里写着什么，焦点进去选中哪一段，名字哪里不行。
#[derive(PartialEq)]
struct Renaming {
    input: String,
    focus: Option<Range<usize>>,
    problem: Option<RenameRejection>,
}

/// 同一种条目的图标画成什么样。
#[derive(PartialEq)]
pub(super) struct Icons {
    style: FileIconStyle,
    dark: bool,
    system: u64,
}

impl Icons {
    fn now(shell: &MainShell) -> Self {
        Self {
            style: shell.browser.user_config().file_icon_style,
            dark: shell.browser.is_dark(),
            system: shell.pictures.system_icons.revision(),
        }
    }
}

impl Renaming {
    fn of(shell: &MainShell, entry: &DirectoryEntry) -> Option<Self> {
        let browser = &shell.browser;
        (browser.renaming.as_deref() == Some(entry.path())).then(|| Self {
            input: browser.rename_input.clone(),
            focus: (shell.rename_focus.as_ref())
                .filter(|(path, _)| path == entry.path())
                .map(|(_, range)| range.clone()),
            problem: browser.rename_hint(),
        })
    }
}

impl ShownEntry {
    pub(super) fn entry(&self) -> &DirectoryEntry {
        self.entry.entry()
    }
}

impl ShownItem {
    /// 行流里的一行。图标 `icon_side` 大，缩略图要 `thumbnail_edge` 那一档的。
    pub(super) fn of_row(
        shell: &MainShell,
        pane: BrowserPaneId,
        row: &ListTransferRow<'_>,
        (icon_side, thumbnail_edge): (f32, u32),
    ) -> Self {
        match row {
            ListTransferRow::Entry { visible } => {
                let chosen = shell.browser.shown_selected_paths(pane);
                let selected = chosen.contains(visible.entry.path());
                let sides = (icon_side, thumbnail_edge);
                Self::entry(shell, visible.entry, selected, sides)
            }
            ListTransferRow::Placeholder { placeholder, .. } => Self::incoming(shell, placeholder),
            ListTransferRow::DirectoryStatusRow { status, .. } => {
                Self::Status(*status, shell.browser.active_language())
            }
            ListTransferRow::GroupHeader { .. } => unreachable!("组头不是项"),
        }
    }

    pub(super) fn entry(
        shell: &MainShell,
        entry: &DirectoryEntry,
        selected: bool,
        (icon_side, thumbnail_edge): (f32, u32),
    ) -> Self {
        let browser = &shell.browser;
        let path = entry.path();
        let folder = entry.followed_kind() == FileKind::Directory;
        let photo_edge = folder_photo_edge(icon_side).filter(|_| folder);
        Self::Entry(ShownEntry {
            entry: entry.sighting(),
            selected,
            thumbnail: shell.entry_thumbnail(entry, thumbnail_edge),
            photos: photo_edge.map_or_else(Vec::new, |edge| shell.folder_photos(path, edge)),
            content: browser.file_entry_content_modifier(path),
            transfer: browser.transfer_ring(path),
            git: browser.git_mark(entry),
            renaming: Renaming::of(shell, entry),
            icons: Icons::now(shell),
            language: browser.active_language(),
        })
    }

    pub(super) fn incoming(shell: &MainShell, member: &IncomingMember) -> Self {
        Self::Incoming {
            member: member.clone(),
            fraction: shell.browser.placeholder_fraction(member),
            icons: Icons::now(shell),
        }
    }
}

/// 把 `item` 画成这种看法的样子。`look` 是这种看法自己给的（图标多大、另写什么字），`draw` 拿不到别的：哪一样变了都看得出来。
pub(super) fn shown_item<L: PartialEq + 'static>(
    pane: BrowserPaneId,
    item: ShownItem,
    look: L,
    draw: fn(&MainShell, BrowserPaneId, &ShownItem, &L) -> Element<MainShell>,
) -> Element<MainShell> {
    lazy((pane, item, look), move |shell, (pane, item, look)| {
        draw(shell, *pane, item, look)
    })
    .into()
}
