//! 列压缩包目录：zip、7z、rar 交给系统 7z，tar 一类交给系统 tar。两边都给出包里原样存的
//! 名字字节，再统一转成显示用的名字（见 `member_names`）。

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use tokio_util::sync::CancellationToken;

use crate::{archive_extraction_format_for_path, ArchiveExtractionFormat, FileError, FileKind};

mod member_names;
mod seven_zip;
mod tar;

pub(crate) use member_names::decode_member_names;
pub(crate) use seven_zip::{list_seven_zip_entries, SevenZipListedEntry};
pub(crate) use tar::list_tar_members;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveListingEntry {
    /// 显示用路径：包里存的不是 UTF-8 时已按识别出的编码转好，分隔都是 `/`。
    pub path: String,
    /// 包里原样存的路径字节（列目录工具打印的样子），解出单个成员时按它找。
    pub(crate) stored_path: Vec<u8>,
    pub kind: FileKind,
    /// 未压缩大小；目录为 0。虚拟目录的 Size 排序与属性面板消费。
    pub len: u64,
    pub modified: Option<SystemTime>,
}

impl ArchiveListingEntry {
    pub(crate) fn stored(&self) -> &Path {
        Path::new(OsStr::from_bytes(&self.stored_path))
    }

    /// 包里拿 `\` 分的层：解压工具不认，写出来整条路径是一个文件名。
    pub(crate) fn splits_at_backslashes(&self) -> bool {
        let levels = |path: &[u8]| path.iter().filter(|byte| **byte == b'/').count();
        levels(self.path.as_bytes()) > levels(&self.stored_path)
    }
}

/// 列目录工具给出的一条，名字还没转成显示用的。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StoredMember {
    pub(crate) stored_path: Vec<u8>,
    pub(crate) kind: FileKind,
    pub(crate) len: u64,
    pub(crate) modified: Option<SystemTime>,
    /// DOS、Windows 上打的 zip：名字里的 `\` 也是分隔。别处打的，`\` 就是名字里的一个字。
    pub(crate) backslash_separates: bool,
}

/// 这些成员解开一共多大。大小是包里写的，不能信：加不下就当最大。
pub(crate) fn unpacked_bytes<'a>(members: impl IntoIterator<Item = &'a StoredMember>) -> u64 {
    members
        .into_iter()
        .filter(|member| member.kind != FileKind::Directory)
        .fold(0, |total, member| total.saturating_add(member.len))
}

pub async fn list_archive_members(
    archive: impl Into<PathBuf>,
) -> Result<Vec<ArchiveListingEntry>, FileError> {
    let archive = archive.into();
    let format = archive_extraction_format_for_path(&archive).ok_or(FileError::Unsupported(
        "archive format is not supported for listing",
    ))?;
    list_archive_members_with_format(archive, format).await
}

/// 供预览管道在嗅探文件头后显式指定格式：自定义归档后缀无法从
/// 扩展名推断解压后端，必须由内容嗅探结果决定。
pub async fn list_archive_members_with_format(
    archive: impl Into<PathBuf>,
    format: ArchiveExtractionFormat,
) -> Result<Vec<ArchiveListingEntry>, FileError> {
    let archive = archive.into();
    let members = match format {
        ArchiveExtractionFormat::Tar => tar::list_tar_members(&archive).await?,
        ArchiveExtractionFormat::Zip
        | ArchiveExtractionFormat::SevenZip
        | ArchiveExtractionFormat::Rar => {
            list_seven_zip_entries(&archive, None, &CancellationToken::new())
                .await?
                .into_iter()
                .map(|entry| entry.member)
                .collect()
        }
    };
    Ok(listing_entries(members))
}

/// 包里存的成员 → 显示用的条目：不是 UTF-8 的名字按识别出的编码转好。
pub(crate) fn listing_entries(members: Vec<StoredMember>) -> Vec<ArchiveListingEntry> {
    let display_paths = decode_member_names(members.iter().map(|member| &member.stored_path[..]));
    members
        .into_iter()
        .zip(display_paths)
        .map(|(member, mut path)| {
            let mut kind = member.kind;
            // 转好编码才能换：GBK 里有的字第二个字节就是 `\`。
            if member.backslash_separates {
                path = path.replace('\\', "/");
                if path.ends_with('/') {
                    kind = FileKind::Directory;
                }
            }
            ArchiveListingEntry {
                path,
                stored_path: member.stored_path,
                kind,
                len: member.len,
                modified: member.modified,
            }
        })
        .collect()
}

/// 读取文件头识别归档格式。调用方已确认该路径属于归档类型，
/// 无法识别魔数时按 tar 兜底——识别错误由列成员环节报错。
pub async fn sniff_archive_extraction_format(
    archive: impl Into<PathBuf>,
) -> ArchiveExtractionFormat {
    let archive = archive.into();
    let Some(header) = read_archive_header(&archive).await else {
        return ArchiveExtractionFormat::Tar;
    };
    if header.starts_with(b"PK\x03\x04") || header.starts_with(b"PK\x05\x06") {
        return ArchiveExtractionFormat::Zip;
    }
    if header.starts_with(&[0x37, 0x7a, 0xbc, 0xaf, 0x27, 0x1c]) {
        return ArchiveExtractionFormat::SevenZip;
    }
    if header.starts_with(b"Rar!\x1a\x07") {
        return ArchiveExtractionFormat::Rar;
    }
    // 压缩过的 tar（gzip/xz/zstd/bzip2）和旧式无魔数的 tar 都交给 tar 自己认。
    ArchiveExtractionFormat::Tar
}

async fn read_archive_header(path: &Path) -> Option<Vec<u8>> {
    use tokio::io::AsyncReadExt;

    let mut file = tokio::fs::File::open(path).await.ok()?;
    let mut header = [0u8; 8];
    let read = file.read(&mut header).await.ok()?;
    Some(header[..read].to_vec())
}

/// 预览时 7z、tar 能读什么：这个包，分卷的话连同目录里它的其它卷（受限的工具只读得到交给它的文件）。
pub(crate) fn preview_tool_access(archive: &Path) -> tool_confinement::ToolAccess {
    let access = sibling_volumes(archive)
        .into_iter()
        .fold(tool_confinement::ToolAccess::reading(archive), |access, volume| {
            access.and_reading(volume)
        });
    let (Some(folder), Some(name)) = (archive.parent(), archive.file_name()) else {
        return access;
    };
    // 7z 见到包名里有 `*`、`?`，说了按字面用也要先列一遍文件夹才去开它。
    if name.as_bytes().iter().any(|byte| b"*?".contains(byte)) {
        access.and_listing(folder)
    } else {
        access
    }
}

/// 同一套分卷的其它卷：`x.partN.rar`；老式 `x.rar` + `x.r00`…`x.v99`；`x.zip` + `x.z01`…；`x.7z.001` 这类
/// 三位数编号。不是分卷的名字不列目录。
fn sibling_volumes(archive: &Path) -> Vec<PathBuf> {
    let (Some(directory), Some(name)) = (archive.parent(), archive.file_name()) else {
        return Vec::new();
    };
    let name = name.to_string_lossy().to_ascii_lowercase();
    let Some(family) = VolumeFamily::of(&name) else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| {
            let candidate = entry.file_name().to_string_lossy().to_ascii_lowercase();
            candidate != name && family.contains(&candidate)
        })
        .map(|entry| entry.path())
        .collect()
}

/// 一套分卷：共同的前缀和编号的写法（名字都按小写比）。
struct VolumeFamily {
    prefix: String,
    numbering: VolumeNumbering,
}

enum VolumeNumbering {
    /// `前缀.part数字.rar`
    RarParts,
    /// `前缀.rar` 的后续卷 `前缀.r00` 起，`r`→`v` 加两位数字。
    OldRar,
    /// `前缀.zip` 的前面几卷 `前缀.z01`……
    ZipSplit,
    /// `前缀.001`……（`x.7z.001` 的前缀是 `x.7z`）
    ThreeDigits,
}

impl VolumeFamily {
    fn of(name: &str) -> Option<Self> {
        let family = |prefix: &str, numbering| {
            Some(Self {
                prefix: prefix.to_owned(),
                numbering,
            })
        };
        if let Some(stem) = name.strip_suffix(".rar") {
            return match stem.rsplit_once(".part") {
                Some((prefix, digits)) if is_digits(digits, 1..=4) => {
                    family(prefix, VolumeNumbering::RarParts)
                }
                _ => family(stem, VolumeNumbering::OldRar),
            };
        }
        if let Some(prefix) = name.strip_suffix(".zip") {
            return family(prefix, VolumeNumbering::ZipSplit);
        }
        let (prefix, extension) = name.rsplit_once('.')?;
        if is_digits(extension, 3..=3) {
            return family(prefix, VolumeNumbering::ThreeDigits);
        }
        let mut letters = extension.chars();
        match (letters.next(), &extension[1.min(extension.len())..]) {
            (Some('r'..='v'), digits) if is_digits(digits, 2..=2) => {
                family(prefix, VolumeNumbering::OldRar)
            }
            (Some('z'), digits) if is_digits(digits, 2..=2) => {
                family(prefix, VolumeNumbering::ZipSplit)
            }
            _ => None,
        }
    }

    fn contains(&self, candidate: &str) -> bool {
        let Some(rest) = candidate
            .strip_prefix(self.prefix.as_str())
            .and_then(|rest| rest.strip_prefix('.'))
        else {
            return false;
        };
        match self.numbering {
            VolumeNumbering::RarParts => rest
                .strip_prefix("part")
                .and_then(|rest| rest.strip_suffix(".rar"))
                .is_some_and(|digits| is_digits(digits, 1..=4)),
            VolumeNumbering::OldRar => {
                rest == "rar"
                    || matches!(rest.chars().next(), Some('r'..='v'))
                        && is_digits(&rest[1.min(rest.len())..], 2..=2)
            }
            VolumeNumbering::ZipSplit => {
                rest == "zip" || rest.starts_with('z') && is_digits(&rest[1..], 2..=2)
            }
            VolumeNumbering::ThreeDigits => is_digits(rest, 3..=3),
        }
    }
}

fn is_digits(text: &str, length: std::ops::RangeInclusive<usize>) -> bool {
    length.contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// 分卷后续卷在 7z 眼里是残缺包,只报 Headers Error,报错信息对用户
/// 没有指向性。列表与提取两处错误包装共用这个提示文案,拼接为
/// "...; this is a continuation volume ..."。文案与 FileError 其余消息
/// 同为英文。
const SPLIT_VOLUME_CONTINUATION_HINT: &str =
    "this is a continuation volume of a split archive, open the first volume (e.g. part1) instead";

// ponytail: 文件名启发式,不解析 7z 报错语义——7z 对后续卷只给裸的
// Headers Error,没有可判别的结构化输出,文件名形态是唯一可用信号。
/// 新式分卷 `xxx.partN.rar`:N≥2 是后续卷,part1 与普通 `xxx.rar` 是
/// 首卷/单卷。老式分卷首卷是 `.rar`,后续从 `.r00` 起按
/// `.rNN/.sNN/.tNN/.uNN/.vNN` 两位数字递进,命中即后续卷。
pub(crate) fn split_volume_hint(path: &Path) -> Option<&'static str> {
    let file_name = path.file_name()?.to_string_lossy();
    let lower = file_name.to_ascii_lowercase();

    if let Some(stem) = lower.strip_suffix(".rar") {
        let is_continuation = stem
            .rsplit_once(".part")
            .and_then(|(_, digits)| digits.parse::<u32>().ok())
            .is_some_and(|number| number >= 2);
        return is_continuation.then_some(SPLIT_VOLUME_CONTINUATION_HINT);
    }

    // 老式后缀恰为三段:单字母 r→v 加两位数字;其余(.zip/.txt/.r000)
    // 都不是后续卷。
    let (_, extension) = lower.rsplit_once('.')?;
    let mut bytes = extension.bytes();
    match (bytes.next(), bytes.next(), bytes.next(), bytes.next()) {
        (Some(kind), Some(tens), Some(ones), None)
            if matches!(kind, b'r' | b's' | b't' | b'u' | b'v')
                && tens.is_ascii_digit()
                && ones.is_ascii_digit() =>
        {
            Some(SPLIT_VOLUME_CONTINUATION_HINT)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 受限的 7z 只读得到交给它的文件：分卷要连同一套的其它卷一起给，别的文件不给。
    #[test]
    fn split_archives_bring_their_other_volumes_and_nothing_else() {
        let directory = tempfile::tempdir().unwrap();
        for name in [
            "movie.part1.rar",
            "movie.part2.rar",
            "Movie.PART3.RAR",
            "movie.rar.txt",
            "old.rar",
            "old.r00",
            "old.s01",
            "photos.zip",
            "photos.z01",
            "photos.zip.bak",
            "backup.7z.001",
            "backup.7z.002",
            "backup.7z",
            "single.7z",
            "notes.txt",
        ] {
            std::fs::write(directory.path().join(name), b"").unwrap();
        }
        let volumes = |name: &str| {
            let mut names: Vec<String> = sibling_volumes(&directory.path().join(name))
                .into_iter()
                .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        };

        assert_eq!(volumes("movie.part1.rar"), ["Movie.PART3.RAR", "movie.part2.rar"]);
        assert_eq!(volumes("old.rar"), ["old.r00", "old.s01"]);
        assert_eq!(volumes("photos.zip"), ["photos.z01"]);
        assert_eq!(volumes("backup.7z.001"), ["backup.7z.002"]);
        assert!(volumes("single.7z").is_empty());
        assert!(volumes("notes.txt").is_empty());
    }

    #[test]
    fn split_volume_hint_flags_continuation_volumes_only() {
        let hint = |name: &str| split_volume_hint(Path::new(name));

        // 新式:part2 起是后续卷;part1 与普通 rar 不是。
        assert_eq!(
            hint("/tmp/movie.part2.rar"),
            Some(SPLIT_VOLUME_CONTINUATION_HINT)
        );
        assert_eq!(
            hint("/tmp/movie.part10.rar"),
            Some(SPLIT_VOLUME_CONTINUATION_HINT)
        );
        assert_eq!(
            hint("/tmp/MOVIE.PART3.RAR"),
            Some(SPLIT_VOLUME_CONTINUATION_HINT)
        );
        assert_eq!(hint("/tmp/movie.part1.rar"), None);
        assert_eq!(hint("/tmp/movie.rar"), None);

        // 老式:首卷是 .rar,后续从 .r00 起按 r→v 五组两位数字递进。
        assert_eq!(hint("/tmp/movie.r00"), Some(SPLIT_VOLUME_CONTINUATION_HINT));
        assert_eq!(hint("/tmp/movie.s17"), Some(SPLIT_VOLUME_CONTINUATION_HINT));
        assert_eq!(hint("/tmp/movie.v99"), Some(SPLIT_VOLUME_CONTINUATION_HINT));

        // 非分卷文件名不提示。
        assert_eq!(hint("/tmp/movie.zip"), None);
        assert_eq!(hint("/tmp/movie.txt"), None);
        assert_eq!(hint("/tmp/movie.r000"), None);
        assert_eq!(hint("/tmp/movie.part2x.rar"), None);

        // 无扩展名:早退返回 None,不 panic。
        assert_eq!(hint("/tmp/noext"), None);
    }

    #[tokio::test]
    async fn sniffs_archive_formats_from_file_headers() {
        let directory = tempfile::tempdir().expect("temp dir");
        let cases: [(&str, &[u8], ArchiveExtractionFormat); 6] = [
            ("a.zip", b"PK\x03\x04rest", ArchiveExtractionFormat::Zip),
            ("empty.zip", b"PK\x05\x06rest", ArchiveExtractionFormat::Zip),
            (
                "a.7z",
                b"7z\xbc\xaf\x27\x1crest",
                ArchiveExtractionFormat::SevenZip,
            ),
            (
                "a.rar",
                b"Rar!\x1a\x07\x00rest",
                ArchiveExtractionFormat::Rar,
            ),
            ("a.tgz", b"\x1f\x8brest", ArchiveExtractionFormat::Tar),
            (
                "a.datpack",
                b"not a known archive",
                ArchiveExtractionFormat::Tar,
            ),
        ];
        for (name, bytes, expected) in cases {
            let path = directory.path().join(name);
            std::fs::write(&path, bytes).expect("write fixture");
            assert_eq!(
                sniff_archive_extraction_format(&path).await,
                expected,
                "sniffing {name}"
            );
        }
    }
}
