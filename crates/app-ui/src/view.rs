//! 画面要的字和图标里由状态推出来的部分。

mod info_panel_text;
pub(crate) mod property_text;
mod transfer_conflict;
pub(crate) mod transfer_task_row;

pub(crate) use info_panel_text::{info_panel_text, InfoPanelText, InfoValue};
pub(crate) use transfer_conflict::{
    conflict_modified_label, conflict_section_title, conflict_size_label, conflict_title,
    ConflictFileSectionKind,
};

use std::ffi::OsStr;
use std::path::Path;

use crate::app::FileBrowser;
use crate::model::{BrowserLocation, SidebarLocation};
use bennu_preview::entry_icons::{named_entry_icon, EntryIcon};
use bennu_sidebar::SidebarLocationKind;
use bennu_theme::file_icons::FileIconStyle;
use bennu_theme::icons::IconSymbol;
use file_core::FileKind;

/// 标签上的图标和名字：标签条、拖着的标签都用它。
pub(crate) fn tab_title(location: &BrowserLocation) -> (IconSymbol, String) {
    match location {
        BrowserLocation::Directory(directory) => (IconSymbol::Folder, tab_title_text(directory)),
        BrowserLocation::Trash => (IconSymbol::Trash, tr!("Trash")),
        BrowserLocation::Search(search) => search_tab_title(search),
        BrowserLocation::Network(place) => (
            IconSymbol::Network,
            crate::app::network_neighborhood::neighborhood_label(place),
        ),
        BrowserLocation::Administrator(directory) => (IconSymbol::Lock, tab_title_text(directory)),
    }
}

fn search_tab_title(search: &crate::model::SearchWorkspaceState) -> (IconSymbol, String) {
    let terms = search.input.trim();
    if !terms.is_empty() {
        return (IconSymbol::Search, tr!("Search “%1”", terms));
    }
    let tags = crate::search_filter_labels::tags_label(&search.filters.tags);
    match search.tags_view() {
        // 标签名就是这里的名字，像进了一个文件夹。
        Some(_) => (IconSymbol::Tag, tags.unwrap_or_else(|| tr!("All tags"))),
        None => (IconSymbol::Search, tags.unwrap_or_else(|| tr!("Search"))),
    }
}

fn tab_title_text(directory: &Path) -> String {
    directory
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| directory.to_string_lossy().into_owned())
}

/// 现在要说的键盘状态（打字跳转正在打的字、`/` 跳转、待定的第一个键、范围选择、按了不适用的
/// 动作快捷键时的说明）；没有要说的是 `None`。
pub(crate) fn keyboard_status(browser: &FileBrowser) -> Option<String> {
    let typed = browser.type_ahead.typed();
    let now = std::time::Instant::now();
    Some(if let Some(hint) = &browser.action_hint {
        hint.text.clone()
    } else if browser.vim.is_jumping(now) {
        format!("/{typed}")
    } else if let Some(first) = browser.vim.pending_key() {
        format!("{first}…")
    } else if !typed.is_empty() {
        tr!("Jump to: %1", typed)
    } else if browser.vim.is_visual() {
        tr!("-- Select --")
    } else {
        return None;
    })
}

/// 侧栏位置行的图标。
pub(crate) fn location_icon_symbol(location: &SidebarLocation) -> IconSymbol {
    match location.kind {
        SidebarLocationKind::Home => IconSymbol::House,
        SidebarLocationKind::Desktop => IconSymbol::Monitor,
        SidebarLocationKind::Documents => IconSymbol::FileText,
        SidebarLocationKind::Downloads => IconSymbol::Download,
        SidebarLocationKind::Pictures => IconSymbol::FileImage,
        SidebarLocationKind::Music => IconSymbol::Music,
        SidebarLocationKind::Videos => IconSymbol::Video,
        SidebarLocationKind::Bookmark => IconSymbol::Bookmark,
    }
}

/// 接收确认框里的图标：彩色的、系统的按名字挑；单色时只分文件夹和文件。
pub(crate) fn incoming_entry_icon(icons: FileIconStyle, kind: FileKind, name: &str) -> EntryIcon {
    match icons {
        FileIconStyle::Colored | FileIconStyle::System => {
            named_entry_icon(icons, kind, OsStr::new(name))
        }
        FileIconStyle::Monochrome => EntryIcon::Monochrome(match kind {
            FileKind::Directory => IconSymbol::Folder,
            _ => IconSymbol::File,
        }),
    }
}
