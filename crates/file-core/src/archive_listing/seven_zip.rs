//! `7z l -slt` 列 zip / 7z / rar。浏览只用路径、类型、大小、修改时间；整包解压的密码检查还要
//! `Encrypted` 和 `Block`（同一 solid block 里的文件要按顺序解）。

use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::Stdio;
use std::time::SystemTime;

use tokio_util::sync::CancellationToken;

use super::StoredMember;
use crate::seven_zip_job::{locate_seven_zip, seven_zip_failure};
use crate::{ArchivePassword, FileError, FileKind};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SevenZipListedEntry {
    pub(crate) member: StoredMember,
    pub(crate) encrypted: bool,
    /// 7z 格式才有；rar 等没有时为 None，按各文件独立解码对待。
    pub(crate) block: Option<u64>,
}

impl SevenZipListedEntry {
    pub(crate) fn is_directory(&self) -> bool {
        self.member.kind == FileKind::Directory
    }
}

/// 头部加密的包没给密码（或给错）时这里就失败，按密码错误分类。
pub(crate) async fn list_seven_zip_entries(
    archive: &Path,
    password: Option<&ArchivePassword>,
    cancel: &CancellationToken,
) -> Result<Vec<SevenZipListedEntry>, FileError> {
    let mut command =
        tool_confinement::command(locate_seven_zip()?, &super::preview_tool_access(archive));
    // -spd：包的路径里有 `*` 也按字面用，不去找别的包。
    command.args(["l", "-slt", "-bd", "-bsp0", "-spd"]);
    if let Some(password) = password {
        command.arg(format!("-p{}", password.as_str()));
    }
    command
        .arg("--")
        .arg(archive)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    let output = tokio::select! {
        output = command.output() => output.map_err(|source| FileError::Archive {
            path: archive.to_path_buf(),
            message: format!("could not run 7z: {source}"),
        })?,
        _ = cancel.cancelled() => return Err(FileError::Cancelled),
    };
    if !output.status.success() {
        return Err(seven_zip_failure(
            archive,
            password.is_some(),
            output.status,
            &output.stdout,
            &output.stderr,
        ));
    }
    let mut entries = parse_seven_zip_entries(&output.stdout);
    name_the_unnamed_member(&mut entries, archive);
    Ok(entries)
}

/// 单个文件压成的包（xz、bzip2、zstd、lzma）不记文件名，7z 解出来按包名去掉最后一个后缀
/// 命名（`a.txt.xz` → `a.txt`），列表跟它一致。
fn name_the_unnamed_member(entries: &mut [SevenZipListedEntry], archive: &Path) {
    let Some(stem) = archive.file_stem() else {
        return;
    };
    for entry in entries
        .iter_mut()
        .filter(|entry| entry.member.stored_path.is_empty())
    {
        entry.member.stored_path = stem.as_bytes().to_vec();
    }
}

/// 按字节解析：包里存的名字不一定是 UTF-8（见 `member_names`），路径要原样留下。
pub(crate) fn parse_seven_zip_entries(technical_listing: &[u8]) -> Vec<SevenZipListedEntry> {
    let mut entries = Vec::new();
    let mut in_archive_entries = false;
    let mut current: Option<SevenZipListedEntry> = None;

    for line in technical_listing.split(|byte| *byte == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line == b"----------" {
            in_archive_entries = true;
            continue;
        }
        if !in_archive_entries {
            continue;
        }
        if line.is_empty() {
            entries.extend(current.take());
            continue;
        }
        if let Some(path) = line.strip_prefix(b"Path = ") {
            entries.extend(current.take());
            current = Some(listed_entry(path));
            continue;
        }
        let Some((key, value)) = String::from_utf8_lossy(line)
            .split_once(" = ")
            .map(|(key, value)| (key.to_owned(), value.trim().to_owned()))
        else {
            continue;
        };
        // 没有 `Path` 的一项（单个文件压成的包不记名字）：名字留空，由调用方按包名补上。
        let entry = current.get_or_insert_with(|| listed_entry(b""));
        match key.as_str() {
            "Folder" if value == "+" || value.eq_ignore_ascii_case("true") => {
                entry.member.kind = FileKind::Directory;
            }
            // cpio、光盘镜像叫 `Mode`。
            "Attributes" | "Mode" => apply_attributes(&mut entry.member, &value),
            "Size" => entry.member.len = value.parse().unwrap_or(0),
            "Modified" => entry.member.modified = parse_modified(&value),
            "Encrypted" => entry.encrypted = value == "+",
            "Host OS" => {
                entry.member.backslash_separates =
                    matches!(value.as_str(), "FAT" | "NTFS" | "VFAT" | "HPFS");
            }
            "Block" => entry.block = value.parse().ok(),
            _ => {}
        }
    }

    entries.extend(current);
    entries
}

fn listed_entry(path: &[u8]) -> SevenZipListedEntry {
    SevenZipListedEntry {
        member: StoredMember {
            stored_path: path.to_vec(),
            kind: if path.ends_with(b"/") {
                FileKind::Directory
            } else {
                FileKind::File
            },
            len: 0,
            modified: None,
            backslash_separates: false,
        },
        encrypted: false,
        block: None,
    }
}

/// `D drwxr-xr-x`、`A -rw-r--r--`、` lrwxrwxrwx`：开头是 Windows 属性字母，后面是 Unix 权限串。
fn apply_attributes(member: &mut StoredMember, attributes: &str) {
    if attributes.starts_with('D') {
        member.kind = FileKind::Directory;
    } else if member.kind == FileKind::File
        && attributes
            .split_whitespace()
            .any(|token| token.len() == 10 && token.starts_with('l'))
    {
        member.kind = FileKind::Symlink;
    }
}

/// `2026-11-14 09:06:26.7436731` 或不带小数，是本地时间。不让 7z 按 UTC 打印：Windows 自带的压缩存的就是
/// 不带时区的本地时间，7z 原样打出来，当成 UTC 就差了几个小时。
fn parse_modified(value: &str) -> Option<SystemTime> {
    chrono::NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H:%M:%S%.f")
        .ok()?
        .and_local_timezone(chrono::Local)
        .earliest()
        .map(SystemTime::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use std::time::Duration;

    /// xz、bzip2、zstd 只压一个文件、不记名字：那一项没有 `Path`，照样列出来（名字由调用方补）。
    #[test]
    fn a_single_unnamed_stream_is_listed() {
        let listing = b"Path = a.txt.xz\nType = xz\n\n----------\nSize = 6\nPacked Size = 72\nMethod = LZMA2:23 CRC64\n\n";

        let mut entries = parse_seven_zip_entries(listing);
        name_the_unnamed_member(&mut entries, Path::new("/tmp/a.txt.xz"));

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].member.stored_path, b"a.txt");
        assert_eq!(entries[0].member.kind, FileKind::File);
        assert_eq!(entries[0].member.len, 6);
    }

    #[test]
    fn listing_keeps_raw_names_and_reads_kinds_sizes_and_times() {
        let mut listing = b"Path = archive.zip\nType = zip\n\n----------\n".to_vec();
        listing.extend_from_slice(b"Path = src\nFolder = +\nAttributes = D drwxr-xr-x\n\n");
        listing.extend_from_slice(
            b"Path = src/main.rs\nSize = 12\nModified = 2026-11-14 09:06:26.5\nAttributes = A -rw-r--r--\nEncrypted = +\nBlock = 3\n\n",
        );
        listing
            .extend_from_slice(b"Path = \xce\xc4\xb5\xb5.txt\r\nSize = 5\r\nModified = \r\n\r\n");
        listing.extend_from_slice(b"Path = link\nAttributes =  lrwxrwxrwx\n");

        let entries = parse_seven_zip_entries(&listing);

        assert_eq!(entries.len(), 4);
        assert_eq!(entries[0].member.stored_path, b"src");
        assert_eq!(entries[0].member.kind, FileKind::Directory);
        assert_eq!(entries[1].member.kind, FileKind::File);
        assert_eq!(entries[1].member.len, 12);
        assert_eq!(
            entries[1].member.modified,
            Some(
                SystemTime::from(
                    chrono::Local
                        .with_ymd_and_hms(2026, 11, 14, 9, 6, 26)
                        .unwrap()
                ) + Duration::from_millis(500)
            )
        );
        assert!(entries[1].encrypted);
        assert_eq!(entries[1].block, Some(3));
        assert_eq!(entries[2].member.stored_path, b"\xce\xc4\xb5\xb5.txt");
        assert_eq!(entries[2].member.modified, None);
        assert!(!entries[2].encrypted);
        assert_eq!(entries[3].member.kind, FileKind::Symlink);
    }
}
