//! 目录条目选图标，按设置（`FileIconStyle`）二选一：彩色的 Material Icon Theme 图标
//! （`bennu_theme::file_icons`，文件夹按位置和名字、文件按名字，名字认不出的文件按类别），
//! 或者原来跟文字同色的 lucide 线条图标（按种类、按类别 `file_core::TypeFamily`）。主程序
//! 列表/多栏/大图、portal 选择窗、预览树和预览卡片共用。放在这里是因为它同时需要 file-core
//! 的类别与 bennu-theme 的图标，而 bennu-theme 不依赖 file-core（与
//! `formatting::file_kind_label` 同理）。

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use bennu_theme::entry_badges::EntryBadge;
use bennu_theme::file_icons::{FileIcon, FileIconStyle};
use bennu_theme::icons::IconSymbol;
use file_core::{type_family_by_name, DirectoryEntry, FileKind, TypeFamily};
use iced::Element;

use crate::folder_looks::IconToneStyle;

/// 一个条目的图标：彩色图标自带颜色；单色图标跟着文字色、选中色染色。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryIcon {
    Colored(FileIcon),
    Monochrome(IconSymbol),
}

impl EntryIcon {
    /// 文件夹画成打开的样子（三栏里展开着的、树里展开着的）；单色图标没有打开版，原样返回。
    pub fn opened(self) -> Self {
        match self {
            Self::Colored(icon) => Self::Colored(icon.opened()),
            Self::Monochrome(_) => self,
        }
    }

    /// `tone` 只给单色图标染色：彩色图标选中时也不变色（选中的底色是强调色调淡的，看得清）。
    pub fn view<Message: 'static>(
        self,
        size: f32,
        tone: IconToneStyle,
        opacity: f32,
    ) -> Element<'static, Message> {
        match self {
            Self::Colored(icon) => icon.view(size).opacity(opacity).into(),
            Self::Monochrome(symbol) => symbol.view(size).style(tone).opacity(opacity).into(),
        }
    }
}

/// 列表里的条目：类别第一次问起时算好记在条目里，滚动时不再查类型库。链接画它指向的东西（按链接的
/// 名字认类型、认特殊文件夹），还不知道指向什么的画链条。
pub fn file_entry_icon(style: FileIconStyle, entry: &DirectoryEntry) -> EntryIcon {
    let kind = entry.followed_kind();
    match style {
        FileIconStyle::Colored => EntryIcon::Colored(match kind {
            FileKind::Directory => folder_icon(Some(entry.path()), entry.name()),
            kind => kind_icon(kind, entry.name(), || entry.type_family()),
        }),
        FileIconStyle::Monochrome => {
            EntryIcon::Monochrome(kind_icon_symbol(kind, || entry.type_family()))
        }
    }
}

/// 只有名字时（压缩包成员、对话框里的一个文件）按名字现查。
pub fn named_entry_icon(style: FileIconStyle, kind: FileKind, name: &OsStr) -> EntryIcon {
    match style {
        FileIconStyle::Colored => EntryIcon::Colored(match kind {
            FileKind::Directory => folder_icon(None, name),
            kind => kind_icon(kind, name, || type_family_by_name(name)),
        }),
        FileIconStyle::Monochrome => {
            EntryIcon::Monochrome(kind_icon_symbol(kind, || type_family_by_name(name)))
        }
    }
}

/// 知道完整路径时（搜索结果、属性窗口）：彩色图标里主目录、桌面、下载这些文件夹也认得出。
pub fn path_entry_icon(style: FileIconStyle, kind: FileKind, path: &Path) -> EntryIcon {
    let name = path.file_name().unwrap_or(path.as_os_str());
    match style {
        FileIconStyle::Colored => EntryIcon::Colored(match kind {
            FileKind::Directory => folder_icon(Some(path), name),
            kind => kind_icon(kind, name, || type_family_by_name(name)),
        }),
        FileIconStyle::Monochrome => named_entry_icon(style, kind, name),
    }
}

/// 侧栏收藏夹里的文件夹：整组都是文件夹，彩色时和列表里这个文件夹同一个图标；单色时用侧栏给这个
/// 位置的线条图标 `symbol`（下载是箭头、收藏的是书签）。
pub fn favorite_icon(style: FileIconStyle, path: &Path, symbol: IconSymbol) -> EntryIcon {
    match style {
        FileIconStyle::Colored => path_entry_icon(style, FileKind::Directory, path),
        FileIconStyle::Monochrome => EntryIcon::Monochrome(symbol),
    }
}

/// 图标、缩略图画的是链接指向的东西时，右下角加链接角标；坏链接、还不知道指向什么的链接画的是警告、
/// 链条，本身就说明是链接，不加。
pub fn link_badge(entry: &DirectoryEntry) -> Option<EntryBadge> {
    (entry.followed_kind() != entry.kind()).then_some(EntryBadge::Link)
}

/// 拖拽堆叠用的单色实心图标:中空线条图标叠放会互相穿透,实心形状靠遮挡产生层次。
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

fn kind_icon(kind: FileKind, name: &OsStr, family: impl FnOnce() -> TypeFamily) -> FileIcon {
    match kind {
        FileKind::Directory => folder_icon(None, name),
        // 还不知道指向什么的链接：主题里的链条图标；坏掉的由调用方换成警告图标。
        FileKind::Symlink => FileIcon::URL,
        FileKind::Other => FileIcon::FILE,
        FileKind::File => file_icon(name, family),
    }
}

/// 名字认得出的用主题的专门图标；主题只给了「图片」「视频」这类通用图标、而类型库说是另一种
/// 媒体时听类型库的：`.img` 主题当图片（多半是磁盘映像），`.ogg` 主题当视频（多半是音乐）。
fn file_icon(name: &OsStr, family: impl FnOnce() -> TypeFamily) -> FileIcon {
    match FileIcon::for_file_name(name) {
        Some(icon) if is_generic_media(icon) => {
            let by_family = family_icon(family());
            if is_generic_media(by_family) {
                by_family
            } else {
                icon
            }
        }
        Some(icon) => icon,
        None => family_icon(family()),
    }
}

fn is_generic_media(icon: FileIcon) -> bool {
    [
        FileIcon::IMAGE,
        FileIcon::VIDEO,
        FileIcon::AUDIO,
        FileIcon::DISC,
    ]
    .contains(&icon)
}

/// 主题没有专门图标的文件按类别：代码和文本都用「文档」，主题本来就这么用。
fn family_icon(family: TypeFamily) -> FileIcon {
    match family {
        TypeFamily::Document | TypeFamily::Code => FileIcon::DOCUMENT,
        TypeFamily::Spreadsheet => FileIcon::TABLE,
        TypeFamily::Presentation => FileIcon::POWERPOINT,
        TypeFamily::Image => FileIcon::IMAGE,
        TypeFamily::Video => FileIcon::VIDEO,
        TypeFamily::Audio => FileIcon::AUDIO,
        TypeFamily::Archive => FileIcon::ZIP,
        TypeFamily::Font => FileIcon::FONT,
        TypeFamily::Executable => FileIcon::EXE,
        TypeFamily::DiskImage => FileIcon::DISC,
        TypeFamily::Database => FileIcon::DATABASE,
        TypeFamily::Other => FileIcon::FILE,
    }
}

fn folder_icon(path: Option<&Path>, name: &OsStr) -> FileIcon {
    path.and_then(user_folder_icon)
        .or_else(|| FileIcon::for_folder_name(name))
        .unwrap_or(FileIcon::FOLDER)
}

/// 主目录和 XDG 用户目录（`~/.config/user-dirs.dirs`）：中文系统上「下载」「图片」不叫
/// Downloads、Pictures，按名字认不出来，按路径认。启动时读一次。
static USER_FOLDERS: LazyLock<Vec<(PathBuf, FileIcon)>> = LazyLock::new(|| {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    let mut folders = vec![(home.clone(), FileIcon::FOLDER_HOME)];
    for (dir, icon) in [
        (dirs::desktop_dir(), FileIcon::FOLDER_DESKTOP),
        (dirs::document_dir(), FileIcon::FOLDER_DOCS),
        (dirs::download_dir(), FileIcon::FOLDER_DOWNLOAD),
        (dirs::audio_dir(), FileIcon::FOLDER_AUDIO),
        (dirs::picture_dir(), FileIcon::FOLDER_IMAGES),
        (dirs::video_dir(), FileIcon::FOLDER_VIDEO),
        (dirs::template_dir(), FileIcon::FOLDER_TEMPLATE),
        (dirs::public_dir(), FileIcon::FOLDER_PUBLIC),
    ] {
        // 关掉的用户目录在 user-dirs.dirs 里写成主目录本身，不能让主目录换图标。
        if let Some(dir) = dir.filter(|dir| *dir != home) {
            folders.push((dir, icon));
        }
    }
    folders
});

fn user_folder_icon(path: &Path) -> Option<FileIcon> {
    let path = path.as_os_str().as_encoded_bytes();
    USER_FOLDERS
        .iter()
        .find(|(folder, _)| folder.as_os_str().as_encoded_bytes() == path)
        .map(|(_, icon)| *icon)
}

#[cfg(test)]
mod tests {
    use file_core::LinkTarget;

    use super::*;

    fn named(kind: FileKind, name: &str) -> &'static str {
        colored(named_entry_icon(
            FileIconStyle::Colored,
            kind,
            OsStr::new(name),
        ))
    }

    fn colored(icon: EntryIcon) -> &'static str {
        match icon {
            EntryIcon::Colored(icon) => icon.name(),
            EntryIcon::Monochrome(symbol) => panic!("expected a colored icon, got {symbol:?}"),
        }
    }

    fn monochrome(kind: FileKind, name: &str) -> EntryIcon {
        named_entry_icon(FileIconStyle::Monochrome, kind, OsStr::new(name))
    }

    #[test]
    fn folders_by_name_files_by_name_then_family() {
        assert_eq!(named(FileKind::Directory, "photos.png"), "folder");
        assert_eq!(named(FileKind::Directory, "src"), "folder-src");
        assert_eq!(named(FileKind::File, "photo.PNG"), "image");
        assert_eq!(named(FileKind::File, "main.rs"), "rust");
        assert_eq!(named(FileKind::Symlink, "main.rs"), "url");
        assert_eq!(named(FileKind::Other, "fifo"), "file");
        assert_eq!(named(FileKind::File, "unknown-blob"), "file");
    }

    /// 链接画它指向的东西，按链接的名字认；还不知道指向什么的、坏的是链条（坏的由调用方换成警告）。
    #[test]
    fn links_are_drawn_as_what_they_point_to() {
        let link = |path: &str, link_target| {
            DirectoryEntry::new(
                PathBuf::from(path),
                FileKind::Symlink,
                file_core::EntryMetadata {
                    link_target,
                    ..file_core::EntryMetadata::default()
                },
                false,
            )
        };
        let both = |entry: DirectoryEntry| {
            (
                colored(file_entry_icon(FileIconStyle::Colored, &entry)),
                file_entry_icon(FileIconStyle::Monochrome, &entry),
            )
        };
        assert_eq!(
            both(link("/srv/src", Some(LinkTarget::Directory))),
            ("folder-src", EntryIcon::Monochrome(IconSymbol::Folder))
        );
        assert_eq!(
            both(link("/srv/main.rs", Some(LinkTarget::File))),
            ("rust", EntryIcon::Monochrome(IconSymbol::FileCode))
        );
        assert_eq!(
            both(link("/srv/fifo", Some(LinkTarget::Other))),
            ("file", EntryIcon::Monochrome(IconSymbol::File))
        );
        for unknown in [None, Some(LinkTarget::Missing)] {
            assert_eq!(
                both(link("/srv/main.rs", unknown)),
                ("url", EntryIcon::Monochrome(IconSymbol::Link))
            );
            assert_eq!(link_badge(&link("/srv/main.rs", unknown)), None);
        }
        for followed in [LinkTarget::Directory, LinkTarget::File, LinkTarget::Other] {
            assert_eq!(
                link_badge(&link("/srv/main.rs", Some(followed))),
                Some(EntryBadge::Link)
            );
        }
        let file = DirectoryEntry::new(
            PathBuf::from("/srv/main.rs"),
            FileKind::File,
            file_core::EntryMetadata::default(),
            false,
        );
        assert_eq!(link_badge(&file), None);
    }

    #[test]
    fn family_settles_generic_media_icons() {
        assert_eq!(named(FileKind::File, "luks-test.img"), "disc");
        assert_eq!(named(FileKind::File, "song.ogg"), "audio");
        assert_eq!(named(FileKind::File, "clip.ogv"), "video");
        assert_eq!(named(FileKind::File, "install.iso"), "disc");
    }

    #[test]
    fn unknown_names_use_family_icons() {
        assert_eq!(named(FileKind::File, "vm.qcow2"), "disc");
        assert_eq!(named(FileKind::File, "budget.ods"), "table");
    }

    #[test]
    fn home_folder_is_recognized_by_path() {
        let Some(home) = dirs::home_dir() else {
            return;
        };
        let path_icon =
            |kind, path: &Path| colored(path_entry_icon(FileIconStyle::Colored, kind, path));
        assert_eq!(path_icon(FileKind::Directory, &home), "folder-home");
        assert_eq!(
            path_icon(FileKind::Directory, &home.join("Projects 2026")),
            "folder"
        );
        assert_eq!(
            path_icon(FileKind::File, &home.join("notes.md")),
            "markdown"
        );
        assert_eq!(
            path_entry_icon(FileIconStyle::Monochrome, FileKind::Directory, &home),
            EntryIcon::Monochrome(IconSymbol::Folder)
        );
    }

    #[test]
    fn favorites_are_list_folders_or_their_own_line_icons() {
        let src = Path::new("/srv/project/src");
        assert_eq!(
            colored(favorite_icon(
                FileIconStyle::Colored,
                src,
                IconSymbol::Bookmark
            )),
            "folder-src"
        );
        assert_eq!(
            favorite_icon(FileIconStyle::Monochrome, src, IconSymbol::Bookmark),
            EntryIcon::Monochrome(IconSymbol::Bookmark)
        );
    }

    #[test]
    fn monochrome_icons_follow_kind_first_then_type_family() {
        assert_eq!(
            monochrome(FileKind::Directory, "photos.png"),
            EntryIcon::Monochrome(IconSymbol::Folder)
        );
        assert_eq!(
            monochrome(FileKind::File, "photo.PNG"),
            EntryIcon::Monochrome(IconSymbol::FileImage)
        );
        assert_eq!(
            monochrome(FileKind::File, "luks-test.img"),
            EntryIcon::Monochrome(IconSymbol::DiskImage)
        );
        assert_eq!(
            monochrome(FileKind::Symlink, "main.rs"),
            EntryIcon::Monochrome(IconSymbol::Link)
        );
        assert_eq!(
            file_kind_solid_symbol(FileKind::Other),
            IconSymbol::FileSolid
        );
        assert_eq!(
            monochrome(FileKind::Directory, "src").opened(),
            EntryIcon::Monochrome(IconSymbol::Folder)
        );
    }
}
