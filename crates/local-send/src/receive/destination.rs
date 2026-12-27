//! 收到的文件落到哪：fileName 可以带相对路径（官方发文件夹时是 `照片/2024/a.jpg`）。
//!
//! 这是信任边界：fileName 来自任意同网设备，直接拼接会写出接收目录之外。

use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use file_core::{entry_name_with_suffix, EntryNameKind};

/// 拆成路径段：`\` 当 `/`，去掉空段与 `.`；有 `..` 就整个拒收（合法的文件名里不会有）。
pub(super) fn file_name_segments(raw: &str) -> Option<Vec<String>> {
    let mut segments = Vec::new();
    for segment in raw.split(['/', '\\']) {
        let segment = segment.trim();
        match segment {
            "" | "." => continue,
            ".." => return None,
            segment if segment.contains('\0') => return None,
            segment => segments.push(segment.to_owned()),
        }
    }
    (!segments.is_empty()).then_some(segments)
}

/// 放进哪个文件夹（没有就建）：单个文件直接放接收目录；带文件夹的放进这次会话给顶层文件夹定下
/// 的目录：接收目录里已有同名的就整个改名"照片 (1)"，不合并；同一次发送只定一次，
/// 所以 `folders` 归会话所有，调用方在会话锁内调用。
pub(super) async fn resolve_directory(
    download_dir: &Path,
    folders: &mut HashMap<String, PathBuf>,
    directories: &[String],
) -> std::io::Result<PathBuf> {
    let directory = match directories.split_first() {
        None => download_dir.to_path_buf(),
        Some((top, middle)) => {
            let top_directory = match folders.get(top) {
                Some(directory) => directory.clone(),
                None => {
                    let directory = unique_directory(download_dir, top).await?;
                    folders.insert(top.clone(), directory.clone());
                    directory
                }
            };
            middle
                .iter()
                .fold(top_directory, |directory, segment| directory.join(segment))
        }
    };
    tokio::fs::create_dir_all(&directory).await?;
    Ok(directory)
}

/// 重名规则：`name.ext` 已存在则 `name (1).ext`、`name (2).ext` 依次试（R8）；文件夹编在整个名字后面。
pub(crate) fn numbered_names(name: &str, kind: EntryNameKind) -> impl Iterator<Item = String> + '_ {
    std::iter::once(name.to_owned()).chain((1..10_000u32).map(move |number| {
        entry_name_with_suffix(OsStr::new(name), kind, &format!(" ({number})"))
            .into_string()
            .expect("拼起来的都是文字")
    }))
}

/// 顶层文件夹占名：`create_dir` 原子，两次发送同名文件夹不会写进同一个目录。
async fn unique_directory(dir: &Path, name: &str) -> std::io::Result<PathBuf> {
    tokio::fs::create_dir_all(dir).await?;
    for candidate in numbered_names(name, EntryNameKind::Directory) {
        let candidate = dir.join(candidate);
        match tokio::fs::create_dir(&candidate).await {
            Ok(()) => return Ok(candidate),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(too_many_collisions())
}

pub(super) fn too_many_collisions() -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "too many name collisions",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segments(raw: &str) -> Option<Vec<String>> {
        file_name_segments(raw)
    }

    #[test]
    fn names_keep_their_folders_but_never_leave_the_receive_directory() {
        assert_eq!(segments("a.txt"), Some(vec!["a.txt".to_owned()]));
        assert_eq!(
            segments("照片\\2024/./a.jpg"),
            Some(vec!["照片".into(), "2024".into(), "a.jpg".into()])
        );
        // 绝对路径的前导 `/` 只是空段：仍落在接收目录里。
        assert_eq!(
            segments("/etc/passwd"),
            Some(vec!["etc".into(), "passwd".into()])
        );
        assert_eq!(segments("../evil.txt"), None);
        assert_eq!(segments("a/../../evil.txt"), None);
        assert_eq!(segments(" / . /"), None);
    }

    #[tokio::test]
    async fn a_folder_that_already_exists_is_renamed_once_per_session() {
        let download = tempfile::tempdir().unwrap();
        std::fs::create_dir(download.path().join("照片")).unwrap();
        let mut folders = HashMap::new();
        let path = |raw: &str| file_name_segments(raw).unwrap();

        let first = resolve_directory(download.path(), &mut folders, &path("照片"))
            .await
            .unwrap();
        let second = resolve_directory(download.path(), &mut folders, &path("照片/2024"))
            .await
            .unwrap();
        // 另一次发送的同名文件夹：再改一次名，不和上一次合并。
        let other = resolve_directory(download.path(), &mut HashMap::new(), &path("照片"))
            .await
            .unwrap();

        let renamed = download.path().join("照片 (1)");
        assert_eq!(first, renamed);
        assert_eq!(second, renamed.join("2024"));
        assert!(second.is_dir());
        assert_eq!(other, download.path().join("照片 (2)"));
    }

    /// 名字本身放得下，重名编了号也要放得下。
    #[tokio::test]
    async fn the_longest_names_can_still_be_numbered() {
        let download = tempfile::tempdir().unwrap();
        let longest = "字".repeat(85);
        for _ in 0..3 {
            unique_directory(download.path(), &longest).await.unwrap();
        }
        assert_eq!(std::fs::read_dir(download.path()).unwrap().count(), 3);

        let sentence = format!("1.{}", "字".repeat(84));
        for name in numbered_names(&sentence, EntryNameKind::File).take(3) {
            std::fs::File::create_new(download.path().join(name)).unwrap();
        }
    }
}
