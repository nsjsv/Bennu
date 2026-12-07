//! 动作、收藏设备按钮换上的图标。只有这两种能换：它们没有自己的图标，内置命令的图标是配好的
//! （用户 2026-12-07 定）。

use std::path::{Path, PathBuf};

use bennu_theme::icons::IconSymbol;

use super::ToolbarItem;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ToolbarIcon {
    Symbol(IconSymbol),
    /// 用户选的图片。读不了（文件没了、坏了）时画默认图标，设置留着，文件回来又显示。
    Picture(PathBuf),
}

/// 更改图标页里能挑的内置图标和它们存下来的名字。名字存进了设置，定了就不改。
pub(crate) const PICKABLE_SYMBOLS: [(IconSymbol, &str); 50] = [
    (IconSymbol::Star, "star"),
    (IconSymbol::StarSolid, "star_solid"),
    (IconSymbol::Bookmark, "bookmark"),
    (IconSymbol::Tag, "tag"),
    (IconSymbol::Pin, "pin"),
    (IconSymbol::Zap, "zap"),
    (IconSymbol::Play, "play"),
    (IconSymbol::Send, "send"),
    (IconSymbol::Smartphone, "smartphone"),
    (IconSymbol::Monitor, "monitor"),
    (IconSymbol::HardDrive, "hard_drive"),
    (IconSymbol::Database, "database"),
    (IconSymbol::Network, "network"),
    (IconSymbol::House, "house"),
    (IconSymbol::Folder, "folder"),
    (IconSymbol::FolderOpen, "folder_open"),
    (IconSymbol::FolderTree, "folder_tree"),
    (IconSymbol::File, "file"),
    (IconSymbol::FileText, "file_text"),
    (IconSymbol::FileImage, "file_image"),
    (IconSymbol::FileVideo, "file_video"),
    (IconSymbol::FileAudio, "file_audio"),
    (IconSymbol::FileArchive, "file_archive"),
    (IconSymbol::FileCode, "file_code"),
    (IconSymbol::Music, "music"),
    (IconSymbol::Video, "video"),
    (IconSymbol::Terminal, "terminal"),
    (IconSymbol::SquareTerminal, "square_terminal"),
    (IconSymbol::Command, "command"),
    (IconSymbol::Settings, "settings"),
    (IconSymbol::Search, "search"),
    (IconSymbol::Copy, "copy"),
    (IconSymbol::Scissors, "scissors"),
    (IconSymbol::ClipboardPaste, "clipboard_paste"),
    (IconSymbol::Download, "download"),
    (IconSymbol::Link, "link"),
    (IconSymbol::Lock, "lock"),
    (IconSymbol::Eye, "eye"),
    (IconSymbol::Pencil, "pencil"),
    (IconSymbol::Palette, "palette"),
    (IconSymbol::Refresh, "refresh"),
    (IconSymbol::RotateCcw, "rotate_ccw"),
    (IconSymbol::History, "history"),
    (IconSymbol::Hash, "hash"),
    (IconSymbol::Keyboard, "keyboard"),
    (IconSymbol::QrCode, "qr_code"),
    (IconSymbol::Trash, "trash"),
    (IconSymbol::Info, "info"),
    (IconSymbol::CheckCheck, "check_check"),
    (IconSymbol::Grid, "grid"),
];

pub(crate) fn symbol_from_name(name: &str) -> Option<IconSymbol> {
    PICKABLE_SYMBOLS
        .iter()
        .find(|(_, symbol_name)| *symbol_name == name)
        .map(|(symbol, _)| *symbol)
}

/// 只给能挑的图标起了名字；别的图标进不了设置（只有更改图标页能换上图标）。
pub(crate) fn symbol_name(symbol: IconSymbol) -> Option<&'static str> {
    PICKABLE_SYMBOLS
        .iter()
        .find(|(pickable, _)| *pickable == symbol)
        .map(|(_, name)| *name)
}

impl ToolbarItem {
    pub(crate) fn takes_custom_icon(&self) -> bool {
        matches!(
            self,
            Self::Button(crate::shortcuts::ShortcutTarget::Action(_)) | Self::LocalSendDevice(_)
        )
    }
}

/// 项 → 换上的图标。项从栏里拿掉了图标也留着，放回来还是它。条目只有用户换过的那几个，
/// 按顺序存，存下来的设置不随哈希顺序变。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ToolbarIcons(Vec<(ToolbarItem, ToolbarIcon)>);

impl ToolbarIcons {
    pub(crate) fn get(&self, item: &ToolbarItem) -> Option<&ToolbarIcon> {
        self.0
            .iter()
            .find(|(placed, _)| placed == item)
            .map(|(_, icon)| icon)
    }

    /// 不能换图标的项不收（读设置时据此丢掉、报告）。
    pub(crate) fn set(&mut self, item: ToolbarItem, icon: ToolbarIcon) -> bool {
        if !item.takes_custom_icon() {
            return false;
        }
        match self.0.iter_mut().find(|(placed, _)| *placed == item) {
            Some((_, current)) => *current = icon,
            None => self.0.push((item, icon)),
        }
        true
    }

    pub(crate) fn reset(&mut self, item: &ToolbarItem) {
        self.0.retain(|(placed, _)| placed != item);
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn entries(&self) -> impl Iterator<Item = (&ToolbarItem, &ToolbarIcon)> {
        self.0.iter().map(|(item, icon)| (item, icon))
    }

    pub(crate) fn pictures(&self) -> impl Iterator<Item = &Path> {
        self.0.iter().filter_map(|(_, icon)| match icon {
            ToolbarIcon::Picture(path) => Some(path.as_path()),
            ToolbarIcon::Symbol(_) => None,
        })
    }
}

#[cfg(test)]
#[path = "icons_tests.rs"]
mod tests;
