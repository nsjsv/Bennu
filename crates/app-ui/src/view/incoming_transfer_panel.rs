//! 接收确认 Modal：不是收藏的设备发来文件时弹出（主窗口同层）。

use std::ffi::OsStr;


use bennu_preview::entry_icons::{named_entry_icon, EntryIcon};
use bennu_theme::file_icons::FileIconStyle;
use bennu_theme::icons::IconSymbol;
use file_core::FileKind;


/// 彩色图标按名字挑；单色时和原来一样，只分文件夹和文件。
pub(crate) fn incoming_entry_icon(icons: FileIconStyle, kind: FileKind, name: &str) -> EntryIcon {
    match icons {
        FileIconStyle::Colored => named_entry_icon(icons, kind, OsStr::new(name)),
        FileIconStyle::Monochrome => EntryIcon::Monochrome(match kind {
            FileKind::Directory => IconSymbol::Folder,
            _ => IconSymbol::File,
        }),
    }
}
