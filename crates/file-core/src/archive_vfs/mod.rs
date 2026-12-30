//! 归档虚拟路径解析：把「归档文件 + 包内路径」编码为普通 `PathBuf`
//! （如 `/home/u/docs.zip/photos/1.png`）的唯一权威解析层。
//!
//! 无歧义依据：真实文件系统中归档文件是文件而非目录，其子路径不可能
//! 真实存在，因此包含归档段的路径必然是虚拟浏览路径。所有需要区分
//! 「真实路径 / 归档浏览路径」的边界（目录发现、元数据、监听、打开、
//! 门控）都必须经由本模块的判定函数，禁止在调用方自行切路径。

use std::path::{Path, PathBuf};

use crate::archive_extraction::archive_extraction_format_for_path;

pub(crate) mod discovery;
pub(crate) mod extract;
pub(crate) mod temp_store;
mod tree;

pub(crate) use discovery::discover_archive_directory;
pub use extract::{
    extract_archive_members_with_controls_and_progress, ArchiveMemberExtractionRequest,
};
pub(crate) use tree::normalized_member_segments;

/// 智能解压判定：包里只有一个顶层项（一个文件夹装着全部，或者就一个文件）时返回它的
/// 显示名；多个顶层条目、空包返回 `None`。只有一个文件时也直接放，和常见的解压工具一样：
/// 单个文件压成的 `log.gz` 解出来就该是 `log`，不该是 `log/log`。
///
/// 直接解在压缩包旁边，解压工具写出的每样东西都得落在这个顶层下面。两种成员做不到，有就返回
/// `None`、解进新文件夹：绝对路径、带 `..` 的（工具去掉前缀写进压缩包所在的文件夹，树里却看不到）；
/// 符号链接（可以指向压缩包旁边别的文件夹，解压工具认为没出界，会顺着它把后面的成员写进去）。
/// 同一个文件存了不止一份的也不行：在用户的文件夹里解时不许盖已有的，后来的那一份就盖不掉先解出来的。
pub(crate) fn single_root_entry(
    members: &[crate::archive_listing::StoredMember],
) -> Option<std::ffi::OsString> {
    if members
        .iter()
        .any(|member| member.kind == crate::FileKind::Symlink)
    {
        return None;
    }
    let entries = crate::archive_listing::listing_entries(members.to_vec());
    if entries
        .iter()
        .any(|entry| tree::member_path_escapes(&entry.path))
    {
        return None;
    }
    let tree = tree::ArchiveMemberTree::build(entries);
    if tree.replaces_own_files {
        return None;
    }
    tree.single_root_name().cloned()
}

/// 把包内成员（或文件夹子树）物化为可直接打开/预览的临时文件，
/// 返回真实文件路径。加密 zip 未提供密码时返回 `ArchivePasswordRequired`。
pub async fn materialize_archive_member_for_open(
    path: &Path,
    password: Option<crate::ArchivePassword>,
    cancellation: tokio_util::sync::CancellationToken,
) -> Result<PathBuf, crate::FileError> {
    let resolved = resolve_archive_virtual_path(path).ok_or(crate::FileError::InvalidInput {
        path: path.to_path_buf(),
        message: "path is not inside an archive".to_owned(),
    })?;
    temp_store::materialize_member_for_open(&resolved, password.as_ref(), cancellation).await
}

/// 路径的归档身份。全系统的门控与分流都消费这一个枚举，
/// 避免各入口对同一路径重复解释。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchivePathIdentity {
    /// 与归档无关的真实路径。
    RealFile,
    /// 路径恰是归档文件本身，作为包根目录打开的浏览入口。
    /// 该路径同时仍是真实文件；写操作由真实文件系统自然拒绝。
    BrowsingRoot,
    /// 路径位于归档内部（含嵌套归档内部），只读浏览语义。
    InsideArchive,
}

/// 解析成功的虚拟路径：归档边界链 + 最内层归档内的成员相对路径。
///
/// `boundaries` 首段必须是真实存在的归档文件；后续段是包内嵌套归档
/// 成员（仅按扩展名切分，存在性由目录发现阶段的成员树查证）。
/// `inner` 为空表示包根本身。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedArchivePath {
    pub(crate) boundaries: Vec<PathBuf>,
    pub(crate) inner: PathBuf,
}

/// 解析虚拟归档路径；非虚拟路径返回 `None`。
///
/// 首个「真实存在且为文件、扩展名命中受支持归档」的前缀即归档边界；
/// 其后的段按扩展名继续切出嵌套边界，剩余段为最内层成员路径。
/// 本函数只看名字像归档的前缀在不在、再切分字符串，不做包内成员查证。
pub(crate) fn resolve_archive_virtual_path(path: &Path) -> Option<ResolvedArchivePath> {
    let boundary = outermost_archive(path, |prefix| {
        std::fs::symlink_metadata(prefix).is_ok_and(|metadata| !metadata.is_dir())
    })?;
    let remainder = path
        .strip_prefix(&boundary)
        .expect("boundary is a prefix of the given path");

    let mut boundaries = vec![boundary.clone()];
    let mut nested_virtual = PathBuf::new();
    let mut inner = PathBuf::new();
    for segment in remainder.iter() {
        nested_virtual.push(segment);
        if segment_is_archive_boundary(segment) {
            // 嵌套边界记录为「最外层归档 + 包内成员路径」的虚拟路径，
            // 提取流程按此从外层包内定位内层归档成员。
            boundaries.push(boundary.join(&nested_virtual));
            nested_virtual.clear();
            inner.clear();
        } else {
            inner.push(segment);
        }
    }

    Some(ResolvedArchivePath { boundaries, inner })
}

/// 路径的归档身份判定。详见 [`ArchivePathIdentity`]。
pub fn archive_path_identity(path: &Path) -> ArchivePathIdentity {
    match resolve_archive_virtual_path(path) {
        None => ArchivePathIdentity::RealFile,
        Some(resolved) => {
            if resolved.inner.as_os_str().is_empty()
                && resolved.boundaries.len() == 1
                && resolved.boundaries[0] == path
            {
                ArchivePathIdentity::BrowsingRoot
            } else {
                ArchivePathIdentity::InsideArchive
            }
        }
    }
}

/// 判断一批路径在不在压缩包里（`ArchivePathIdentity::InsideArchive`），同一个上级目录只判断一次。
/// 在不在只看上级：上级在包里、或上级就是包本身，它就在包里。按上级记住：包里的一万个一起拖动时，包在不在只看一次盘。
#[derive(Debug, Default)]
pub struct ArchiveMembership {
    parents: std::collections::HashMap<PathBuf, bool>,
}

impl ArchiveMembership {
    pub fn is_inside(&mut self, path: &Path) -> bool {
        let Some(parent) = path.parent() else {
            return false;
        };
        if let Some(&inside) = self.parents.get(parent) {
            return inside;
        }
        let inside = resolve_archive_virtual_path(parent).is_some();
        self.parents.insert(parent.to_path_buf(), inside);
        inside
    }
}

/// 会话恢复用：把包内/包根路径归一到最外层归档所在的真实目录。
/// 非虚拟路径返回 `None`（无需归一）。
pub fn real_directory_outside_archive(path: &Path) -> Option<PathBuf> {
    let resolved = resolve_archive_virtual_path(path)?;
    resolved.boundaries.first()?.parent().map(Path::to_path_buf)
}

/// 路径最靠外的那个归档。先看名字：界面每走一步都问，绝大多数路径里没有一段叫归档的名字，不用碰盘。原来逐级 stat，
/// 断着的网络盘不答，窗口就定住了（2026-12-30）。
fn outermost_archive(path: &Path, is_file: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    path.ancestors()
        .filter(|prefix| archive_extraction_format_for_path(prefix).is_some() && is_file(prefix))
        .last()
        .map(Path::to_path_buf)
}

/// 单个路径段是否按嵌套归档边界切分。只看扩展名；该段是否真为
/// 包内归档文件由成员树在目录发现阶段查证。
fn segment_is_archive_boundary(segment: &std::ffi::OsStr) -> bool {
    archive_extraction_format_for_path(Path::new(segment)).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive_test_fixtures::write_tar;
    use crate::{FileError, FileKind};

    fn write_sample_archive(path: &Path) {
        write_tar(path, &[("photos/", b""), ("photos/1.txt", b"hello")]);
    }

    #[test]
    fn real_directory_and_missing_paths_are_not_virtual() {
        let workspace = tempfile::tempdir().unwrap();
        let plain = workspace.path().join("plain");
        std::fs::create_dir(&plain).unwrap();

        assert_eq!(archive_path_identity(&plain), ArchivePathIdentity::RealFile);
        assert_eq!(
            archive_path_identity(&workspace.path().join("missing.zip/inner")),
            ArchivePathIdentity::RealFile
        );
    }

    #[test]
    fn directory_named_like_archive_stays_real() {
        // 归档边界必须是真实文件：恰好叫 x.zip 的目录仍是真实路径。
        let workspace = tempfile::tempdir().unwrap();
        let fake_archive = workspace.path().join("fake.zip");
        std::fs::create_dir(&fake_archive).unwrap();

        assert_eq!(
            archive_path_identity(&fake_archive),
            ArchivePathIdentity::RealFile
        );
        assert_eq!(
            archive_path_identity(&fake_archive.join("inner")),
            ArchivePathIdentity::RealFile
        );
    }

    #[test]
    fn a_path_without_an_archive_name_is_told_apart_without_the_disk() {
        let asked = std::cell::RefCell::new(Vec::new());
        let ask = |path: &str| {
            outermost_archive(Path::new(path), |prefix| {
                asked.borrow_mut().push(prefix.to_path_buf());
                true
            })
        };
        assert_eq!(ask("/mnt/nas/photos/2026/a.jpg"), None);
        assert!(asked.borrow().is_empty());

        assert_eq!(ask("/mnt/nas/a.zip/b/c.txt"), Some("/mnt/nas/a.zip".into()));
        assert_eq!(*asked.borrow(), [Path::new("/mnt/nas/a.zip")]);
    }

    #[test]
    fn archive_file_is_browsing_root() {
        let workspace = tempfile::tempdir().unwrap();
        let archive = workspace.path().join("docs.tar");
        write_sample_archive(&archive);

        assert_eq!(
            archive_path_identity(&archive),
            ArchivePathIdentity::BrowsingRoot
        );
    }

    /// 按上级记住的结论和逐个判断的一样：包本身、包里的、包里嵌套包里的、包旁边的、不存在的。
    #[test]
    fn membership_by_parent_agrees_with_the_identity_of_each_path() {
        let workspace = tempfile::tempdir().unwrap();
        let archive = workspace.path().join("docs.tar");
        write_sample_archive(&archive);
        std::fs::write(workspace.path().join("plain.txt"), b"x").unwrap();
        let paths = [
            workspace.path().to_path_buf(),
            workspace.path().join("plain.txt"),
            archive.clone(),
            archive.join("photos"),
            archive.join("photos/1.txt"),
            archive.join("photos/inner.zip"),
            archive.join("photos/inner.zip/a.txt"),
            workspace.path().join("missing/deeper.txt"),
            PathBuf::from("/"),
        ];
        let mut membership = ArchiveMembership::default();
        for path in paths.iter().chain(&paths) {
            assert_eq!(
                membership.is_inside(path),
                archive_path_identity(path) == ArchivePathIdentity::InsideArchive,
                "{}",
                path.display()
            );
        }
    }

    #[test]
    fn paths_below_archive_are_inside_archive() {
        let workspace = tempfile::tempdir().unwrap();
        let archive = workspace.path().join("docs.tar");
        write_sample_archive(&archive);

        assert_eq!(
            archive_path_identity(&archive.join("photos")),
            ArchivePathIdentity::InsideArchive
        );
        assert_eq!(
            archive_path_identity(&archive.join("photos/1.txt")),
            ArchivePathIdentity::InsideArchive
        );
    }

    #[test]
    fn nested_archive_segments_split_boundaries() {
        let workspace = tempfile::tempdir().unwrap();
        let outer = workspace.path().join("a.zip");
        std::fs::write(&outer, b"payload").unwrap();

        let resolved = resolve_archive_virtual_path(&outer.join("inner/b.tar.xz/x/c.txt"))
            .expect("nested archive path must resolve");
        assert_eq!(
            resolved.boundaries,
            vec![outer.clone(), outer.join("inner/b.tar.xz")]
        );
        assert_eq!(resolved.inner, PathBuf::from("x/c.txt"));
        assert_eq!(
            archive_path_identity(&outer.join("inner/b.tar.xz/x/c.txt")),
            ArchivePathIdentity::InsideArchive
        );
    }

    #[test]
    fn tgz_and_tar_gz_suffixes_are_boundaries() {
        let workspace = tempfile::tempdir().unwrap();
        for name in [
            "bundle.tar.gz",
            "bundle.tgz",
            "bundle.tar.zst",
            "bundle.txz",
            "bundle.7z",
            "bundle.rar",
        ] {
            let archive = workspace.path().join(name);
            std::fs::write(&archive, b"payload").unwrap();
            assert_eq!(
                archive_path_identity(&archive),
                ArchivePathIdentity::BrowsingRoot,
                "{name} must be a browsing root"
            );
            assert_eq!(
                archive_path_identity(&archive.join("inner")),
                ArchivePathIdentity::InsideArchive,
                "{name}/inner must be inside archive"
            );
        }
    }

    #[tokio::test]
    async fn scan_directory_lists_archive_root_and_inner_directory() {
        let workspace = tempfile::tempdir().unwrap();
        let archive = workspace.path().join("docs.tar");
        write_sample_archive(&archive);

        let root_scan = crate::scan_directory(&archive, Default::default())
            .await
            .expect("archive root must scan as a directory");
        let root_names: Vec<&str> = root_scan
            .entries
            .iter()
            .map(|entry| entry.name().to_str().unwrap())
            .collect();
        assert_eq!(root_names, vec!["photos"]);
        assert_eq!(root_scan.entries[0].kind(), FileKind::Directory);
        assert!(
            root_scan.entries[0].metadata().filesystem_availability
                == crate::DirectoryMetadataAvailability::Complete,
            "virtual entries must ship complete metadata without fs demand"
        );

        let inner_scan = crate::scan_directory(&archive.join("photos"), Default::default())
            .await
            .expect("archive inner directory must scan");
        let inner_names: Vec<&str> = inner_scan
            .entries
            .iter()
            .map(|entry| entry.name().to_str().unwrap())
            .collect();
        assert_eq!(inner_names, vec!["1.txt"]);
        assert_eq!(inner_scan.entries[0].kind(), FileKind::File);
        assert_eq!(inner_scan.entries[0].metadata().len, 5);
    }

    #[tokio::test]
    async fn scan_directory_reports_missing_inner_directory_as_unavailable() {
        let workspace = tempfile::tempdir().unwrap();
        let archive = workspace.path().join("docs.tar");
        write_sample_archive(&archive);

        let outcome = crate::scan_directory(&archive.join("missing"), Default::default()).await;
        assert!(matches!(
            outcome,
            Err(FileError::ReadDirectory { source, .. })
                if source.kind() == std::io::ErrorKind::NotFound
        ));
    }

    #[tokio::test]
    async fn nested_archive_member_materializes_and_browses() {
        let workspace = tempfile::tempdir().unwrap();
        let inner_path = workspace.path().join("inner.tar");
        write_sample_archive(&inner_path);

        let outer_path = workspace.path().join("outer.tar");
        write_tar(
            &outer_path,
            &[("inner.tar", &std::fs::read(&inner_path).unwrap())],
        );

        let nested_root = outer_path.join("inner.tar");
        let scan = crate::scan_directory(&nested_root, Default::default())
            .await
            .expect("nested zip must materialize and scan");
        let names: Vec<&str> = scan
            .entries
            .iter()
            .map(|entry| entry.name().to_str().unwrap())
            .collect();
        assert_eq!(names, vec!["photos"]);
    }

    /// 物化出来的嵌套包要留整段后缀（`.tar.gz`），只留 `.gz` 就认不出格式、进不去。
    #[tokio::test]
    async fn nested_compressed_tar_member_browses() {
        let workspace = tempfile::tempdir().unwrap();
        let inner_tar = workspace.path().join("inner.tar");
        write_sample_archive(&inner_tar);
        let status = std::process::Command::new("gzip")
            .arg(&inner_tar)
            .status()
            .unwrap();
        assert!(status.success());
        let inner_path = workspace.path().join("inner.tar.gz");
        let outer_path = workspace.path().join("outer.tar");
        write_tar(
            &outer_path,
            &[("inner.tar.gz", &std::fs::read(&inner_path).unwrap())],
        );

        let scan =
            crate::scan_directory(outer_path.join("inner.tar.gz/photos"), Default::default())
                .await
                .expect("nested tar.gz must materialize and scan");
        let names: Vec<&str> = scan
            .entries
            .iter()
            .map(|entry| entry.name().to_str().unwrap())
            .collect();
        assert_eq!(names, vec!["1.txt"]);
    }

    /// 直接解在压缩包旁边时，解压工具写出的东西都得在唯一顶层下面：越界路径、符号链接成员一出现就不算。
    #[test]
    fn members_that_could_land_outside_the_root_rule_out_a_single_root() {
        let member = |path: &str, kind: FileKind| crate::archive_listing::StoredMember {
            stored_path: path.as_bytes().to_vec(),
            kind,
            len: 0,
            modified: None,
            backslash_separates: false,
        };
        let root = || {
            vec![
                member("./", FileKind::Directory),
                member("./photos/", FileKind::Directory),
                member("./photos/a.jpg", FileKind::File),
            ]
        };
        assert_eq!(
            single_root_entry(&root()),
            Some(std::ffi::OsString::from("photos"))
        );
        for intruder in [
            member("/.git/hooks/post-checkout", FileKind::File),
            member("../.git/hooks/post-checkout", FileKind::File),
            member("photos/../../escape", FileKind::File),
            crate::archive_listing::StoredMember {
                backslash_separates: true,
                ..member("photos\\..\\..\\escape", FileKind::File)
            },
            member("photos/k", FileKind::Symlink),
        ] {
            let stored = String::from_utf8_lossy(&intruder.stored_path).into_owned();
            let mut members = root();
            members.push(intruder);
            assert_eq!(single_root_entry(&members), None, "{stored}");
        }
    }

    #[tokio::test]
    async fn single_root_entry_reports_root_lone_file_and_scatter() {
        let workspace = tempfile::tempdir().unwrap();
        let members = crate::archive_listing::list_tar_members;

        let single_path = workspace.path().join("single.tar");
        write_tar(&single_path, &[("root/", b""), ("root/a.txt", b"1")]);
        assert_eq!(
            single_root_entry(&members(&single_path).await.unwrap()),
            Some(std::ffi::OsString::from("root"))
        );

        let scattered_path = workspace.path().join("scattered.tar");
        write_tar(&scattered_path, &[("a.txt", b"1"), ("dir/", b"")]);
        assert_eq!(
            single_root_entry(&members(&scattered_path).await.unwrap()),
            None
        );

        let lone_file_path = workspace.path().join("lone.tar");
        write_tar(&lone_file_path, &[("only.txt", b"1")]);
        assert_eq!(
            single_root_entry(&members(&lone_file_path).await.unwrap()),
            Some(std::ffi::OsString::from("only.txt"))
        );
    }

    #[tokio::test]
    async fn member_extraction_lands_files_and_numbers_duplicates() {
        let workspace = tempfile::tempdir().unwrap();
        let archive = workspace.path().join("docs.tar");
        write_sample_archive(&archive);

        let destination = workspace.path().join("out");
        let request =
            ArchiveMemberExtractionRequest::new(vec![archive.clone()], destination.clone());
        crate::extract_archive_members_with_controls_and_progress(
            request,
            crate::FileOperationControls::running(tokio_util::sync::CancellationToken::new()),
            |_| {},
        )
        .await
        .expect("member extraction must succeed");

        let extracted = destination.join("photos/1.txt");
        assert_eq!(std::fs::read(&extracted).unwrap(), b"hello");

        // 二次提取同一文件夹成员：绝不覆盖，自动编号。
        let request =
            ArchiveMemberExtractionRequest::new(vec![archive.clone()], destination.clone());
        crate::extract_archive_members_with_controls_and_progress(
            request,
            crate::FileOperationControls::running(tokio_util::sync::CancellationToken::new()),
            |_| {},
        )
        .await
        .expect("duplicate extraction must succeed");
        let numbered = destination.join("photos 2/1.txt");
        assert_eq!(std::fs::read(&numbered).unwrap(), b"hello");
        assert_eq!(std::fs::read(&extracted).unwrap(), b"hello");
    }

    #[tokio::test]
    async fn materialize_member_for_open_extracts_to_temp() {
        let workspace = tempfile::tempdir().unwrap();
        let archive = workspace.path().join("docs.tar");
        write_sample_archive(&archive);

        let member = archive.join("photos/1.txt");
        let temp_file = materialize_archive_member_for_open(
            &member,
            None,
            tokio_util::sync::CancellationToken::new(),
        )
        .await
        .expect("member materialization must succeed");
        assert_eq!(std::fs::read(&temp_file).unwrap(), b"hello");

        // 真实目录中不存在该路径：确认这是虚拟成员的临时物化。
        assert!(!member.exists());
    }
}
