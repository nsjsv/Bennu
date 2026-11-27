//! 目录条目按种类、文件按类别（`file_core::TypeFamily`）选图标：主程序列表/多栏/大图、portal
//! 选择窗、预览树和预览卡片共用。放在这里是因为它同时需要 file-core 的类别与 bennu-theme 的
//! 图标词汇，而 bennu-theme 不依赖 file-core（与 `formatting::file_kind_label` 同理）。

use std::ffi::OsStr;

use bennu_theme::icons::IconSymbol;
use file_core::{type_family_by_name, DirectoryEntry, FileKind, TypeFamily};

/// 列表里的条目：类别第一次问起时算好记在条目里，滚动时不再查类型库。
pub fn file_entry_icon_symbol(entry: &DirectoryEntry) -> IconSymbol {
    kind_icon_symbol(entry.kind(), || entry.type_family())
}

/// 只有名字时（压缩包成员、对话框里的一个文件）按名字现查。
pub fn named_entry_icon_symbol(kind: FileKind, name: &OsStr) -> IconSymbol {
    kind_icon_symbol(kind, || type_family_by_name(name))
}

/// 拖拽堆叠用实心图标:中空线条图标叠放会互相穿透,实心形状靠
/// 遮挡产生层次。
pub fn file_kind_solid_symbol(kind: FileKind) -> IconSymbol {
    match kind {
        FileKind::Directory => IconSymbol::FolderSolid,
        FileKind::Symlink | FileKind::Other | FileKind::File => IconSymbol::FileSolid,
    }
}

fn kind_icon_symbol(kind: FileKind, family: impl FnOnce() -> TypeFamily) -> IconSymbol {
    match kind {
        FileKind::Directory => IconSymbol::Folder,
        FileKind::Symlink => IconSymbol::Link,
        FileKind::Other => IconSymbol::File,
        FileKind::File => family_icon_symbol(family()),
    }
}

/// 单色小图标里纯文本和文档本来就像，共用 file-text。
fn family_icon_symbol(family: TypeFamily) -> IconSymbol {
    match family {
        TypeFamily::Document => IconSymbol::FileText,
        TypeFamily::Code => IconSymbol::FileCode,
        TypeFamily::Spreadsheet => IconSymbol::FileSpreadsheet,
        TypeFamily::Presentation => IconSymbol::FilePresentation,
        TypeFamily::Image => IconSymbol::FileImage,
        TypeFamily::Video => IconSymbol::FileVideo,
        TypeFamily::Audio => IconSymbol::FileAudio,
        TypeFamily::Archive => IconSymbol::FileArchive,
        TypeFamily::Font => IconSymbol::FileFont,
        TypeFamily::Executable => IconSymbol::FileExecutable,
        TypeFamily::DiskImage => IconSymbol::DiskImage,
        TypeFamily::Database => IconSymbol::FileDatabase,
        TypeFamily::Other => IconSymbol::File,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_follows_kind_first_then_type_family() {
        assert_eq!(
            named_entry_icon_symbol(FileKind::Directory, OsStr::new("photos.png")),
            IconSymbol::Folder
        );
        assert_eq!(
            named_entry_icon_symbol(FileKind::File, OsStr::new("photo.PNG")),
            IconSymbol::FileImage
        );
        assert_eq!(
            named_entry_icon_symbol(FileKind::File, OsStr::new("luks-test.img")),
            IconSymbol::DiskImage
        );
        assert_eq!(
            named_entry_icon_symbol(FileKind::Symlink, OsStr::new("main.rs")),
            IconSymbol::Link
        );
        assert_eq!(
            file_kind_solid_symbol(FileKind::Other),
            IconSymbol::FileSolid
        );
    }
}
