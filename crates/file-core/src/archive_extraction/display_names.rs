//! 解压工具把包里存的名字原样写到磁盘上：不是 UTF-8 的（中文 Windows 打的 zip 多是 GBK）是乱码，拿 `\` 当
//! 分隔的（老的 Windows 程序打的 zip）整条路径成了一个文件名。解完按列目录时认出的改过来，和预览、包内浏览
//! 看到的一致。

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use crate::archive_listing::ArchiveListingEntry;
use crate::archive_vfs::normalized_member_segments;
use crate::ops::move_to_available_name;
use crate::{FileError, FileKind};

/// 包是别人给的，里面可以有指向外面的链接：每一步都只在 `destination` 里真正的文件夹里做，不经过链接。
pub(crate) fn rename_to_display_names(
    destination: &Path,
    members: &[ArchiveListingEntry],
) -> Result<(), FileError> {
    for (stored_prefix, display_name) in renamed_components(members) {
        let stored = Path::new(OsStr::from_bytes(&stored_prefix));
        if let Some((directory, written)) = extracted_entry(destination, stored)? {
            move_to_available_name(&written, &directory, OsStr::new(&display_name))?;
        }
    }
    let (folders, files): (Vec<_>, Vec<_>) = members
        .iter()
        .filter(|member| member.path.contains('\\'))
        .partition(|member| member.kind == FileKind::Directory);
    for member in files.into_iter().chain(folders) {
        // 带 `..` 的不动：放过去就出了目标文件夹。
        let Some(mut segments) = normalized_member_segments(&member.path) else {
            continue;
        };
        let stored = Path::new(member.path.trim_matches('/'));
        let Some((_, written)) = extracted_entry(destination, stored)? else {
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
            move_to_available_name(&written, &folder, &name)?;
        }
    }
    Ok(())
}

/// 解出来的一项在哪个文件夹里、完整路径。没有的不用管：工具当成不安全路径跳过了，或者这次没选它。
fn extracted_entry(
    destination: &Path,
    relative: &Path,
) -> Result<Option<(PathBuf, PathBuf)>, FileError> {
    let mut directory = destination.to_path_buf();
    if let Some(folders) = relative.parent() {
        for folder in folders {
            directory.push(folder);
            if !entry_metadata(&directory)?.is_some_and(|metadata| metadata.is_dir()) {
                return Ok(None);
            }
        }
    }
    let Some(name) = relative.file_name() else {
        return Ok(None);
    };
    let entry = directory.join(name);
    Ok(entry_metadata(&entry)?.map(|_| (directory, entry)))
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
fn entry_metadata(path: &Path) -> Result<Option<std::fs::Metadata>, FileError> {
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
fn renamed_components(members: &[ArchiveListingEntry]) -> Vec<(Vec<u8>, String)> {
    let mut renames = BTreeMap::new();
    for member in members
        .iter()
        .filter(|member| member.path.as_bytes() != member.stored_path)
    {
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
            kind: if display.ends_with(['/', '\\']) {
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
            member(b"\xce\xc4/", "文/"),
            member(b"\xce\xc4/b\xb1.txt", "文/b报.txt"),
            member(b"plain/\xb2/c.txt", "plain/档/c.txt"),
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
                member(b"link/a\\b.txt", "link/a\\b.txt"),
                member(b"link\\planted.txt", "link\\planted.txt"),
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
                member(b"docs\\empty\\", "docs\\empty\\"),
                member(b"docs\\a.txt", "docs\\a.txt"),
                member(b"..\\escape.txt", "..\\escape.txt"),
            ],
        )
        .expect("rename");

        assert_eq!(std::fs::read(destination.join("docs/a.txt")).unwrap(), b"a");
        assert!(destination.join("docs/empty").is_dir());
        assert!(!outside.path().join("escape.txt").exists());
    }
}
