//! 文件的类别（文档、代码、表格……），给图标用：只看名字查类型库，不读文件。先认类型库里声明的通用图标名，没声明的看大类（text/、
//! image/……）；类型库没写的源代码、磁盘映像、数据库由下面三张表补上。

use std::path::Path;

use crate::archive_extraction::{archive_kind_for_path, ArchiveKind};
use crate::media::{media_of_name, MediaByName};
use crate::mime::{MimeDatabase, NameType, TypeName};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeFamily {
    /// 纯文本、配置、日志，以及 PDF、Word、Markdown 这类文档。
    Document,
    Code,
    Spreadsheet,
    Presentation,
    Image,
    Video,
    Audio,
    /// 压缩包和软件包。
    Archive,
    Font,
    Executable,
    DiskImage,
    Database,
    Other,
}

/// 类型库没给通用图标（或给的是文本）的源代码。
const SOURCE_CODE_TYPES: [&str; 45] = [
    "text/rust",
    "text/x-csrc",
    "text/x-chdr",
    "text/x-c++src",
    "text/x-c++hdr",
    "text/x-objcsrc",
    "text/x-python",
    "text/x-python3",
    "text/x-go",
    "text/x-java",
    "text/x-kotlin",
    "text/x-scala",
    "text/css",
    "text/x-scss",
    "text/x-sass",
    "text/x-lua",
    "text/x-csharp",
    "text/x-haskell",
    "text/x-ocaml",
    "application/vnd.dart",
    "text/x-vala",
    "text/x-pascal",
    "text/x-fortran",
    "text/x-elixir",
    "text/x-erlang",
    "text/x-nim",
    "text/x-dsrc",
    "text/x-crystal",
    "text/julia",
    "text/x-common-lisp",
    "text/x-scheme",
    "text/x-emacs-lisp",
    "application/sql",
    "text/x-nix",
    "text/x-verilog",
    "text/x-vhdl",
    "text/x-asm",
    "text/x-adasrc",
    "application/x-gdscript",
    "text/x-qml",
    "text/x-blueprint",
    "text/x-meson",
    "text/x-cmake",
    "text/x-makefile",
    "text/x-dockerfile",
];
/// 光盘、软盘映像类型库自己标了（media-optical、media-floppy）；硬盘和虚拟机磁盘没标。
const DISK_IMAGE_TYPES: [&str; 8] = [
    "application/vnd.efi.img",
    "application/x-qemu-disk",
    "application/x-qed-disk",
    "application/x-vmdk-disk",
    "application/x-vdi-disk",
    "application/x-vhd-disk",
    "application/x-vhdx-disk",
    "application/x-apple-diskimage",
];
/// 类型库没标，或标成了办公文档（Access、dBASE）。
const DATABASE_TYPES: [&str; 4] = [
    "application/vnd.sqlite3",
    "application/x-sqlite2",
    "application/vnd.ms-access",
    "application/vnd.dbf",
];

/// 只看名字得出的结论；列表里的条目把它记在共享记录里，每个条目只查一次。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NameTypes {
    pub(crate) name: TypeName,
    pub(crate) media: MediaByName,
    pub(crate) family: TypeFamily,
    pub(crate) archive: Option<ArchiveKind>,
}

/// 由类型定的那几样结论：一个文件夹里几万个名字也就几种类型，库里按类型记着（[`MimeDatabase::verdict`]）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct TypeVerdict {
    name: TypeName,
    media: MediaByName,
    family: TypeFamily,
}

impl TypeVerdict {
    pub(crate) fn of(types: &MimeDatabase, name: &NameType) -> Self {
        let media = media_of_name(types, name);
        let mime = name.clone().without_content();
        Self {
            name: mime.map_or(TypeName::UNKNOWN, |mime| {
                TypeName::of(&types.canonical(&mime))
            }),
            media,
            family: family_of_name(types, name, media),
        }
    }
}

pub(crate) fn name_types(path: &Path) -> NameTypes {
    let Some(file_name) = path.file_name() else {
        return NameTypes {
            name: TypeName::UNKNOWN,
            media: MediaByName::Other,
            family: TypeFamily::Other,
            archive: None,
        };
    };
    let types = MimeDatabase::system();
    let TypeVerdict {
        name,
        media,
        family,
    } = types.verdict(types.type_from_name(file_name));
    NameTypes {
        name,
        media,
        family,
        archive: archive_kind_for_path(path),
    }
}

/// 没有条目记录时（压缩包里的成员、对话框里的一个名字）按名字现查。
pub fn type_family_by_name(path: impl AsRef<Path>) -> TypeFamily {
    name_types(path.as_ref()).family
}

/// 没有条目记录时按名字现查类型。
pub fn type_by_name(path: impl AsRef<Path>) -> TypeName {
    name_types(path.as_ref()).name
}

/// 图片、视频、音频跟预览和缩略图的判断走（`MediaByName`），图标和能不能播放说的是同一件事。
/// 其余的名字对应几种类型时，几种类型的类别一致才算，不一致（`.ts`：视频 / Qt 翻译）不猜。
fn family_of_name(types: &MimeDatabase, name: &NameType, media: MediaByName) -> TypeFamily {
    match media {
        MediaByName::Image(_) => return TypeFamily::Image,
        MediaByName::Video => return TypeFamily::Video,
        MediaByName::Audio => return TypeFamily::Audio,
        MediaByName::MaybeVideo | MediaByName::Other => {}
    }
    let mut families = name
        .candidates()
        .iter()
        .map(|mime| family_of_type(types, mime));
    let Some(first) = families.next() else {
        return TypeFamily::Other;
    };
    if families.all(|family| family == first) {
        first
    } else {
        TypeFamily::Other
    }
}

fn family_of_type(types: &MimeDatabase, mime: &str) -> TypeFamily {
    let mime = types.canonical(mime);
    let mime = mime.as_str();
    if SOURCE_CODE_TYPES.contains(&mime) {
        return TypeFamily::Code;
    }
    if DISK_IMAGE_TYPES.contains(&mime) {
        return TypeFamily::DiskImage;
    }
    if DATABASE_TYPES.contains(&mime) {
        return TypeFamily::Database;
    }
    // 先试类型自己的图标名（text/html → text-html，它本身就是一个通用图标名），
    // 再试声明的通用图标名。
    family_of_generic_icon(&mime.replace('/', "-"))
        .or_else(|| types.generic_icon(mime).and_then(family_of_generic_icon))
        .unwrap_or_else(|| family_of_media_type(mime))
}

/// 通讯录、日历、邮件这些没有对应图标的通用图标名，按大类算。
fn family_of_generic_icon(icon: &str) -> Option<TypeFamily> {
    Some(match icon {
        "text-x-generic" | "text-x-generic-template" | "x-office-document" => TypeFamily::Document,
        "text-x-script" | "text-html" => TypeFamily::Code,
        "x-office-spreadsheet" => TypeFamily::Spreadsheet,
        "x-office-presentation" => TypeFamily::Presentation,
        "image-x-generic" => TypeFamily::Image,
        "video-x-generic" => TypeFamily::Video,
        "audio-x-generic" => TypeFamily::Audio,
        "package-x-generic" => TypeFamily::Archive,
        "font-x-generic" => TypeFamily::Font,
        "application-x-executable" => TypeFamily::Executable,
        "media-optical" | "media-floppy" => TypeFamily::DiskImage,
        _ => return None,
    })
}

fn family_of_media_type(mime: &str) -> TypeFamily {
    match mime.split_once('/').map(|(media, _)| media) {
        Some("text") => TypeFamily::Document,
        Some("image") => TypeFamily::Image,
        Some("audio") => TypeFamily::Audio,
        Some("video") => TypeFamily::Video,
        Some("font") => TypeFamily::Font,
        _ => TypeFamily::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        type_family_by_name, TypeFamily, DATABASE_TYPES, DISK_IMAGE_TYPES, SOURCE_CODE_TYPES,
    };
    use crate::mime::MimeDatabase;

    #[test]
    fn common_files_get_their_family_from_the_type_library() {
        for (name, family) in [
            ("notes.txt", TypeFamily::Document),
            ("report.pdf", TypeFamily::Document),
            ("letter.docx", TypeFamily::Document),
            ("README.md", TypeFamily::Document),
            ("config.toml", TypeFamily::Document),
            ("budget.xlsx", TypeFamily::Spreadsheet),
            ("table.ods", TypeFamily::Spreadsheet),
            ("slides.pptx", TypeFamily::Presentation),
            ("photo.JPG", TypeFamily::Image),
            ("drawing.xcf", TypeFamily::Image),
            ("clip.mp4", TypeFamily::Video),
            ("song.flac", TypeFamily::Audio),
            ("bundle.tar.gz", TypeFamily::Archive),
            ("app.deb", TypeFamily::Archive),
            ("font.ttf", TypeFamily::Font),
            ("setup.exe", TypeFamily::Executable),
            ("tool.AppImage", TypeFamily::Executable),
            ("install.iso", TypeFamily::DiskImage),
            ("luks-test.img", TypeFamily::DiskImage),
            ("vm.qcow2", TypeFamily::DiskImage),
            ("cache.sqlite3", TypeFamily::Database),
            ("main.rs", TypeFamily::Code),
            ("script.py", TypeFamily::Code),
            ("lib.c", TypeFamily::Code),
            ("app.js", TypeFamily::Code),
            ("run.sh", TypeFamily::Code),
            ("page.html", TypeFamily::Code),
            ("data.json", TypeFamily::Code),
            ("Makefile", TypeFamily::Code),
            ("unknown-blob", TypeFamily::Other),
        ] {
            assert_eq!(type_family_by_name(name), family, "{name}");
        }
    }

    /// `.ts` 在类型库里是视频或 Qt 翻译（TypeScript 权重更低），类别不一致就不猜。
    #[test]
    fn names_whose_candidates_disagree_get_no_family() {
        assert_eq!(type_family_by_name("index.ts"), TypeFamily::Other);
    }

    /// 自己补的三张表只写类型库里真有的规范类型名，写错了永远匹配不上。
    #[test]
    fn listed_types_are_canonical_types_of_the_installed_library() {
        let types = MimeDatabase::system();
        for mime in SOURCE_CODE_TYPES
            .iter()
            .chain(&DISK_IMAGE_TYPES)
            .chain(&DATABASE_TYPES)
        {
            assert!(types.description(mime, &[]).is_some(), "{mime}");
            assert_eq!(types.canonical(mime), *mime);
        }
    }
}
