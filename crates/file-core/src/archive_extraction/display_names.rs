//! 解压工具把包里存的名字原样写到磁盘上：不是 UTF-8 的（中文 Windows 打的 zip 多是 GBK）是乱码，拿 `\` 当
//! 分隔的（老的 Windows 程序打的 zip）整条路径成了一个文件名。解完按列目录时认出的改过来，和预览、包内浏览
//! 看到的一致。

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::Metadata;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

use filetime::FileTime;

use crate::archive_listing::ArchiveListingEntry;
use crate::archive_vfs::normalized_member_segments;
use crate::entry_naming::{shortened_entry_name, EntryNameKind};
use crate::ops::move_to_available_name;
use crate::{FileError, FileKind};

/// 包是别人给的，里面可以有指向外面的链接：每一步都只在 `destination` 里真正的文件夹里做，不经过链接。
pub(crate) fn rename_to_display_names(
    destination: &Path,
    members: &[ArchiveListingEntry],
) -> Result<(), FileError> {
    let (split, renamed): (Vec<_>, Vec<_>) = members
        .iter()
        .filter(|member| member.path.as_bytes() != member.stored_path)
        .partition(|member| member.splits_at_backslashes());
    for (stored_prefix, display_name) in renamed_components(&renamed) {
        let stored = Path::new(OsStr::from_bytes(&stored_prefix));
        if let Some((written, metadata)) = extracted_entry(destination, stored)? {
            let folder = written.parent().expect("解出来的都在 destination 里");
            let kind = EntryNameKind::of_metadata(&metadata);
            keeping_time_of(folder, || {
                give_name(&written, folder, OsStr::new(&display_name), kind)
            })?;
        }
    }
    let (folders, files): (Vec<_>, Vec<_>) = split
        .into_iter()
        .partition(|member| member.kind == FileKind::Directory);
    for member in files.into_iter().chain(folders) {
        // 带 `..` 的不动：放过去就出了目标文件夹。
        let Some(mut segments) = normalized_member_segments(&member.path) else {
            continue;
        };
        let Some((written, _)) = extracted_entry(destination, member.stored())? else {
            continue;
        };
        let is_folder = member.kind == FileKind::Directory;
        let name = segments.pop().expect("成员路径至少有一段");
        let folder = segments
            .into_iter()
            .chain(is_folder.then(|| name.clone()))
            .collect::<PathBuf>();
        let Some(folder) = real_folder(destination, &folder)? else {
            continue;
        };
        if is_folder {
            // 里面的都挪走了，这个空壳不要；还有东西就删不掉，留着。
            let _ = std::fs::remove_dir(&written);
        } else {
            give_name(&written, &folder, &name, EntryNameKind::File)?;
        }
    }
    Ok(())
}

/// GBK 一个字两个字节，转成 UTF-8 是三个：Windows 上放得下的名字，这里放不下时剪短。
fn give_name(
    written: &Path,
    folder: &Path,
    name: &OsStr,
    kind: EntryNameKind,
) -> Result<(), FileError> {
    match move_to_available_name(written, folder, name) {
        Err(FileError::Rename { source, .. })
            if source.kind() == std::io::ErrorKind::InvalidFilename =>
        {
            move_to_available_name(written, folder, &shortened_entry_name(name, kind)).map(drop)
        }
        named => named.map(drop),
    }
}

/// 在解出来的文件夹里动东西，它自己的时间还是包里存的那个。
pub(super) fn keeping_time_of<T>(
    folder: &Path,
    change: impl FnOnce() -> Result<T, FileError>,
) -> Result<T, FileError> {
    let before = folder.metadata().map_err(|source| FileError::Metadata {
        path: folder.to_path_buf(),
        source,
    })?;
    let changed = change()?;
    // 有的网络位置不让设时间。东西都对，7z 自己设不上时也不算失败。
    let _ = filetime::set_file_mtime(folder, FileTime::from_last_modification_time(&before));
    Ok(changed)
}

/// 解出来的一项。没有的不用管：工具当成不安全路径跳过了，或者这次没选它。
pub(super) fn extracted_entry(
    destination: &Path,
    stored: &Path,
) -> Result<Option<(PathBuf, Metadata)>, FileError> {
    let (Some(folder), Some(name)) = (stored.parent(), stored.file_name()) else {
        return Ok(None);
    };
    let Some(folder) = extracted_folder(destination, folder)? else {
        return Ok(None);
    };
    let entry = folder.join(name);
    Ok(entry_metadata(&entry)?.map(|metadata| (entry, metadata)))
}

/// 解出来的文件夹。成员的路径是别人写的：带 `..` 的、中间有一层是链接的都当没有，不然就走到外面去了。
pub(super) fn extracted_folder(
    destination: &Path,
    stored: &Path,
) -> Result<Option<PathBuf>, FileError> {
    let mut folder = destination.to_path_buf();
    for level in stored.components() {
        match level {
            Component::Normal(name) => folder.push(name),
            // 解压工具去掉了开头的 `/`、`./`。
            Component::RootDir | Component::CurDir | Component::Prefix(_) => continue,
            Component::ParentDir => return Ok(None),
        }
        if !entry_metadata(&folder)?.is_some_and(|metadata| metadata.is_dir()) {
            return Ok(None);
        }
    }
    Ok(Some(folder))
}

/// `destination` 里的文件夹 `relative`，没有的一层层建好。中间有一层是别的东西（链接也算）时没有。
fn real_folder(destination: &Path, relative: &Path) -> Result<Option<PathBuf>, FileError> {
    let mut directory = destination.to_path_buf();
    for folder in relative {
        directory.push(folder);
        match std::fs::create_dir(&directory) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                if !entry_metadata(&directory)?.is_some_and(|metadata| metadata.is_dir()) {
                    return Ok(None);
                }
            }
            Err(source) => {
                return Err(FileError::CreateDirectory {
                    path: directory,
                    source,
                })
            }
        }
    }
    Ok(Some(directory))
}

/// 这一项本身（不跟随链接）；没有时是 `None`。
pub(super) fn entry_metadata(path: &Path) -> Result<Option<Metadata>, FileError> {
    match path.symlink_metadata() {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(FileError::Metadata {
            path: path.to_path_buf(),
            source,
        }),
    }
}

/// 要改名的每一层：磁盘上写出的路径（包里存的前缀）→ 这一层的显示名。没有单独条目的
/// 中间目录也在里面。深的在前：先改上层目录，下层的路径就对不上了。
fn renamed_components(members: &[&ArchiveListingEntry]) -> Vec<(Vec<u8>, String)> {
    let mut renames = BTreeMap::new();
    for member in members {
        let stored_parts = member
            .stored_path
            .split(|byte| *byte == b'/')
            .filter(|part| !part.is_empty());
        let display_parts = member.path.split('/').filter(|part| !part.is_empty());
        let mut prefix = Vec::new();
        for (stored_part, display_part) in stored_parts.zip(display_parts) {
            if !prefix.is_empty() {
                prefix.push(b'/');
            }
            prefix.extend_from_slice(stored_part);
            if stored_part != display_part.as_bytes() {
                renames
                    .entry(prefix.clone())
                    .or_insert_with(|| display_part.to_owned());
            }
        }
    }
    let mut renames = renames.into_iter().collect::<Vec<_>>();
    renames.sort_by_key(|(prefix, _)| Reverse(prefix.iter().filter(|byte| **byte == b'/').count()));
    renames
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(stored: &[u8], display: &str) -> ArchiveListingEntry {
        ArchiveListingEntry {
            path: display.to_owned(),
            stored_path: stored.to_vec(),
            kind: if display.ends_with('/') {
                FileKind::Directory
            } else {
                FileKind::File
            },
            len: 0,
            modified: None,
        }
    }

    #[test]
    fn every_level_that_differs_is_renamed_deepest_first() {
        let renames = renamed_components(&[
            &member(b"\xce\xc4/", "文/"),
            &member(b"\xce\xc4/b\xb1.txt", "文/b报.txt"),
            &member(b"plain/\xb2/c.txt", "plain/档/c.txt"),
        ]);

        assert_eq!(
            renames,
            vec![
                (b"plain/\xb2".to_vec(), "档".to_owned()),
                (b"\xce\xc4/b\xb1.txt".to_vec(), "b报.txt".to_owned()),
                (b"\xce\xc4".to_vec(), "文".to_owned()),
            ]
        );
    }

    /// GBK 一个字两个字节，转成 UTF-8 是三个：Windows 上放得下的名字这里放不下。
    #[test]
    fn a_display_name_too_long_for_the_disk_is_cut_short() {
        let directory = tempfile::tempdir().expect("temp dir");
        let long = format!("{}.txt", "报".repeat(100));
        let stored = encoding_rs::GBK.encode(&long).0.into_owned();
        for raw in [&stored[..], b"\xb1\xa8.txt"] {
            std::fs::write(directory.path().join(OsStr::from_bytes(raw)), raw).unwrap();
        }

        rename_to_display_names(
            directory.path(),
            &[member(&stored, &long), member(b"\xb1\xa8.txt", "报.txt")],
        )
        .expect("rename");

        let shortened = format!("{}.txt", "报".repeat(83));
        assert_eq!(
            std::fs::read(directory.path().join(shortened)).unwrap(),
            stored
        );
        assert!(directory.path().join("报.txt").exists());
    }

    #[test]
    fn taken_display_names_get_numbered_instead_of_replaced() {
        let directory = tempfile::tempdir().expect("temp dir");
        let raw = directory.path().join(OsStr::from_bytes(b"\xb1\xa8.txt"));
        std::fs::write(&raw, b"new").expect("write raw");
        std::fs::write(directory.path().join("报.txt"), b"old").expect("write existing");
        let members = [
            member(b"\xb1\xa8.txt", "报.txt"),
            member(b"\xb1.txt", "没选.txt"),
        ];

        rename_to_display_names(directory.path(), &members).expect("rename");

        assert_eq!(
            std::fs::read(directory.path().join("报.txt")).unwrap(),
            b"old"
        );
        assert_eq!(
            std::fs::read(directory.path().join("报 2.txt")).unwrap(),
            b"new"
        );
        assert!(!raw.exists());
    }

    /// 包里的链接指向外面：经它改名、归位就动到外面的文件了。
    #[test]
    fn links_in_the_archive_do_not_lead_the_renaming_outside() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (destination, outside) = (dir.path().join("out"), dir.path().join("home"));
        std::fs::create_dir(&destination).unwrap();
        std::fs::create_dir(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, destination.join("link")).unwrap();
        std::fs::write(outside.join(OsStr::from_bytes(b"\xb1\xa8.txt")), b"mine").unwrap();
        std::fs::write(outside.join("a\\b.txt"), b"mine").unwrap();
        std::fs::write(destination.join("link\\planted.txt"), b"x").unwrap();

        rename_to_display_names(
            &destination,
            &[
                member(b"link/\xb1\xa8.txt", "link/报.txt"),
                member(b"link/a\\b.txt", "link/a/b.txt"),
                member(b"link\\planted.txt", "link/planted.txt"),
            ],
        )
        .expect("rename");

        let mut names = std::fs::read_dir(&outside)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect::<Vec<_>>();
        names.sort();
        assert_eq!(
            names,
            [OsStr::new("a\\b.txt"), OsStr::from_bytes(b"\xb1\xa8.txt")]
        );
        assert!(destination.join("link\\planted.txt").exists());
    }

    /// 成员的路径往上走：照着它找，改的就是旁边用户自己的文件。
    #[test]
    fn members_named_upwards_do_not_lead_the_renaming_outside() {
        let dir = tempfile::tempdir().expect("temp dir");
        let destination = dir.path().join("out");
        std::fs::create_dir(&destination).unwrap();
        let mine = dir.path().join(OsStr::from_bytes(b"\xb1\xa8.txt"));
        std::fs::write(&mine, b"mine").unwrap();

        rename_to_display_names(&destination, &[member(b"../\xb1\xa8.txt", "../报.txt")])
            .expect("rename");

        assert!(mine.exists());
    }

    #[test]
    fn names_with_backslashes_become_folders_inside_the_destination() {
        let outside = tempfile::tempdir().expect("temp dir");
        let destination = outside.path().join("out");
        std::fs::create_dir_all(destination.join("docs\\empty\\")).unwrap();
        std::fs::write(destination.join("docs\\a.txt"), b"a").unwrap();
        std::fs::write(destination.join("..\\escape.txt"), b"x").unwrap();

        rename_to_display_names(
            &destination,
            &[
                member(b"docs\\empty\\", "docs/empty/"),
                member(b"docs\\a.txt", "docs/a.txt"),
                member(b"..\\escape.txt", "../escape.txt"),
            ],
        )
        .expect("rename");

        assert_eq!(std::fs::read(destination.join("docs/a.txt")).unwrap(), b"a");
        assert!(destination.join("docs/empty").is_dir());
        assert!(!outside.path().join("escape.txt").exists());
    }
}
