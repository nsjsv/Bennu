//! 整包解压：zip、7z、rar 交给系统 7z，tar 一类交给系统 tar。

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};

use tokio_util::sync::CancellationToken;

use crate::archive_listing::{unpacked_bytes, StoredMember};
use crate::ops::refuse_without_space;

use self::seven_zip::{extract_archive_with_seven_zip, inspect_archive_with_seven_zip};
use self::tar::extract_tar_archive;
use crate::{ArchivePassword, ArchiveProgress, FileError, FileOperationControls};

pub(crate) mod display_names;
pub(crate) mod links;
pub(crate) mod seven_zip;
pub(crate) mod tar;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveExtractionFormat {
    Zip,
    SevenZip,
    Rar,
    /// 不压缩或 gzip / xz / zstd / bzip2 压缩的 tar：tar 读文件时自己认压缩方式。
    Tar,
}

/// 这个文件本身是不是给人当文件夹用的。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveKind {
    /// 就是用来装文件的：双击、多栏里点开当文件夹进去。
    Archive,
    /// 别的东西的外壳（安装包、电子书、光盘镜像……）：能进去看、能解压，双击交给默认程序。
    Container,
}

/// 后缀 → 格式和种类。多段后缀写在前面（`.tar.gz` 先于 `.gz`，`.7z.001` 是分卷的第一卷）。
/// 单个文件压成的 `.gz .xz .bz2 .zst .lzma` 交给 7z：包里就那一个文件，`.tar.lzma` 这类
/// 组合进去后是一个 `.tar`，按包中包再进。
const ARCHIVE_SUFFIXES: &[(&str, ArchiveExtractionFormat, ArchiveKind)] = &[
    (
        ".tar.gz",
        ArchiveExtractionFormat::Tar,
        ArchiveKind::Archive,
    ),
    (
        ".tar.xz",
        ArchiveExtractionFormat::Tar,
        ArchiveKind::Archive,
    ),
    (
        ".tar.zst",
        ArchiveExtractionFormat::Tar,
        ArchiveKind::Archive,
    ),
    (
        ".tar.bz2",
        ArchiveExtractionFormat::Tar,
        ArchiveKind::Archive,
    ),
    (".tgz", ArchiveExtractionFormat::Tar, ArchiveKind::Archive),
    (".txz", ArchiveExtractionFormat::Tar, ArchiveKind::Archive),
    (".tzst", ArchiveExtractionFormat::Tar, ArchiveKind::Archive),
    (".tbz2", ArchiveExtractionFormat::Tar, ArchiveKind::Archive),
    (".tbz", ArchiveExtractionFormat::Tar, ArchiveKind::Archive),
    (".tar", ArchiveExtractionFormat::Tar, ArchiveKind::Archive),
    (
        ".zip.001",
        ArchiveExtractionFormat::Zip,
        ArchiveKind::Archive,
    ),
    (
        ".7z.001",
        ArchiveExtractionFormat::SevenZip,
        ArchiveKind::Archive,
    ),
    (".zip", ArchiveExtractionFormat::Zip, ArchiveKind::Archive),
    (
        ".7z",
        ArchiveExtractionFormat::SevenZip,
        ArchiveKind::Archive,
    ),
    (".rar", ArchiveExtractionFormat::Rar, ArchiveKind::Archive),
    (
        ".gz",
        ArchiveExtractionFormat::SevenZip,
        ArchiveKind::Archive,
    ),
    (
        ".xz",
        ArchiveExtractionFormat::SevenZip,
        ArchiveKind::Archive,
    ),
    (
        ".bz2",
        ArchiveExtractionFormat::SevenZip,
        ArchiveKind::Archive,
    ),
    (
        ".zst",
        ArchiveExtractionFormat::SevenZip,
        ArchiveKind::Archive,
    ),
    (
        ".lzma",
        ArchiveExtractionFormat::SevenZip,
        ArchiveKind::Archive,
    ),
    (
        ".cab",
        ArchiveExtractionFormat::SevenZip,
        ArchiveKind::Archive,
    ),
    (
        ".cpio",
        ArchiveExtractionFormat::SevenZip,
        ArchiveKind::Archive,
    ),
    (
        ".iso",
        ArchiveExtractionFormat::SevenZip,
        ArchiveKind::Container,
    ),
    (
        ".deb",
        ArchiveExtractionFormat::SevenZip,
        ArchiveKind::Container,
    ),
    (
        ".rpm",
        ArchiveExtractionFormat::SevenZip,
        ArchiveKind::Container,
    ),
    (".apk", ArchiveExtractionFormat::Zip, ArchiveKind::Container),
    (".jar", ArchiveExtractionFormat::Zip, ArchiveKind::Container),
    (
        ".epub",
        ArchiveExtractionFormat::Zip,
        ArchiveKind::Container,
    ),
    (".cbz", ArchiveExtractionFormat::Zip, ArchiveKind::Container),
    (".whl", ArchiveExtractionFormat::Zip, ArchiveKind::Container),
    (".cbr", ArchiveExtractionFormat::Rar, ArchiveKind::Container),
];

/// 整包解压怎么放进落点（默认是压缩包所在的文件夹，「解压到…」时是选的文件夹）。两种都只在
/// 落点里放一个原来没有的东西，从不解进已经存在的文件夹：解进去的话，包里的同名文件会盖掉
/// 用户原有的文件。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveExtractionPlacement {
    /// 包里只有一个顶层项（文件夹或文件）、而且这个名字在落点还空着，就直接放进落点；
    /// 否则同 [`Self::ArchiveFolder`]。
    Smart,
    /// 在落点新建一个以包名命名的文件夹解进去，名字被占用时按"名字 2"续编号。
    ArchiveFolder,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveExtractionRequest {
    pub archive: PathBuf,
    /// 落点：解出来的东西放在这里面。
    pub landing_directory: PathBuf,
    pub placement: ArchiveExtractionPlacement,
    pub password: Option<ArchivePassword>,
}

/// 解压放出来的那一项：直接放进落点的顶层项，或者新建的包名文件夹。
/// 撤销解压就是把它移到回收站。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedArchive {
    pub placed: PathBuf,
}

impl ArchiveExtractionRequest {
    /// 解在压缩包旁边。压缩包要有上级目录、名字能当文件夹名，在这里查一次。
    pub fn new(
        archive: impl Into<PathBuf>,
        placement: ArchiveExtractionPlacement,
    ) -> Result<Self, FileError> {
        let archive = archive.into();
        let landing_directory = archive
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .ok_or_else(|| FileError::InvalidInput {
                path: archive.clone(),
                message: "archive path has no parent directory".to_owned(),
            })?;
        Self::into_directory(archive, landing_directory, placement)
    }

    /// 解进 `landing_directory`（「解压到…」选的文件夹）。
    pub fn into_directory(
        archive: impl Into<PathBuf>,
        landing_directory: impl Into<PathBuf>,
        placement: ArchiveExtractionPlacement,
    ) -> Result<Self, FileError> {
        let archive = archive.into();
        let landing_directory = landing_directory.into();
        if archive_folder_name(&archive).is_none() {
            return Err(FileError::InvalidInput {
                path: archive,
                message: "archive name is not usable as a directory name".to_owned(),
            });
        }
        Ok(Self {
            archive,
            landing_directory,
            placement,
            password: None,
        })
    }

    pub fn with_password(&self, password: Option<ArchivePassword>) -> Self {
        Self {
            password,
            ..self.clone()
        }
    }

    pub fn without_password(&self) -> Self {
        self.with_password(None)
    }
}

/// 这一次解进哪里，在解压真正开始时才定：排队期间同一个包可能已经被解过一次，
/// 入队时看到的空位到这时不一定还空着。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ExtractionTarget {
    /// 直接解进落点文件夹：包里唯一的顶层项 `root` 在那里还不存在。解压命令
    /// 要用不覆盖的写法，万一这期间别处建了同名的东西，也不会被盖掉。
    BesideArchive { landing: PathBuf, root: OsString },
    /// 解进刚新建的空文件夹。
    NewFolder(PathBuf),
}

impl ExtractionTarget {
    pub(crate) fn directory(&self) -> &Path {
        match self {
            Self::BesideArchive { landing, .. } => landing,
            Self::NewFolder(folder) => folder,
        }
    }

    fn placed(self) -> PathBuf {
        match self {
            Self::BesideArchive { landing, root } => landing.join(root),
            Self::NewFolder(folder) => folder,
        }
    }
}

/// `members` 是这个包列出的成员，没列过、列不出来时为 `None`。放不下就在这里停下，什么都还没建。
pub(crate) async fn extraction_target(
    request: &ArchiveExtractionRequest,
    members: Option<&[StoredMember]>,
) -> Result<ExtractionTarget, FileError> {
    if let Some(members) = members {
        refuse_without_space(&request.landing_directory, unpacked_bytes(members))?;
    }
    if request.placement == ArchiveExtractionPlacement::Smart {
        if let Some(root) = free_single_root(request, members) {
            return Ok(ExtractionTarget::BesideArchive {
                landing: request.landing_directory.clone(),
                root,
            });
        }
    }
    let name = archive_folder_name(&request.archive).ok_or_else(|| FileError::InvalidInput {
        path: request.archive.clone(),
        message: "archive name is not usable as a directory name".to_owned(),
    })?;
    let folder =
        crate::create_directory_at_available_name(request.landing_directory.join(name)).await?;
    Ok(ExtractionTarget::NewFolder(folder))
}

/// 包里唯一的顶层项（显示名，和包内浏览看到的一样），并且这个名字在落点还空着。
/// 列不出成员（坏包、头部加密又没给密码）时按多根处理，让解压本身报出具体错误。
fn free_single_root(
    request: &ArchiveExtractionRequest,
    members: Option<&[StoredMember]>,
) -> Option<OsString> {
    let root = crate::archive_vfs::single_root_entry(members?)?;
    let free = matches!(
        fs::symlink_metadata(request.landing_directory.join(&root)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound
    );
    free.then_some(root)
}

/// 名字里的压缩包后缀（含点，保留原来的大小写）和格式，按 [`ARCHIVE_SUFFIXES`] 认。
pub(crate) fn archive_suffix(file_name: &str) -> Option<(&str, ArchiveExtractionFormat)> {
    archive_suffix_entry(file_name)
        .map(|(suffix, format, _)| (&file_name[file_name.len() - suffix.len()..], format))
}

fn archive_suffix_entry(
    file_name: &str,
) -> Option<(&'static str, ArchiveExtractionFormat, ArchiveKind)> {
    let name = file_name.as_bytes();
    ARCHIVE_SUFFIXES
        .iter()
        .find(|(suffix, _, _)| {
            name.len() >= suffix.len()
                && name[name.len() - suffix.len()..].eq_ignore_ascii_case(suffix.as_bytes())
        })
        .copied()
}

fn archive_suffix_entry_for_path(
    path: &Path,
) -> Option<(&'static str, ArchiveExtractionFormat, ArchiveKind)> {
    archive_suffix_entry(&path.file_name()?.to_string_lossy())
}

pub fn archive_extraction_format_for_path(
    path: impl AsRef<Path>,
) -> Option<ArchiveExtractionFormat> {
    archive_suffix_entry_for_path(path.as_ref()).map(|(_, format, _)| format)
}

pub fn archive_kind_for_path(path: impl AsRef<Path>) -> Option<ArchiveKind> {
    archive_suffix_entry_for_path(path.as_ref()).map(|(_, _, kind)| kind)
}

/// 双击、多栏里点开、列表展开时当文件夹进去：只有真正的压缩包，外壳不算。
pub fn archive_opens_as_folder(path: impl AsRef<Path>) -> bool {
    archive_kind_for_path(path) == Some(ArchiveKind::Archive)
}

/// 能进去看、能解压（外壳也算）。
pub fn is_supported_archive_path(path: impl AsRef<Path>) -> bool {
    archive_extraction_format_for_path(path).is_some()
}

/// 解压、检查之前看打不打得开：要密码时没给（或给错）在这里就失败，按密码问题分类。
pub async fn inspect_archive(
    archive: &Path,
    password: Option<&ArchivePassword>,
    cancel: CancellationToken,
) -> Result<(), FileError> {
    let format = archive_extraction_format_for_path(archive).ok_or(FileError::Unsupported(
        "archive format is not supported for extraction",
    ))?;
    match format {
        ArchiveExtractionFormat::Tar => reject_tar_password(archive, password),
        ArchiveExtractionFormat::Zip
        | ArchiveExtractionFormat::SevenZip
        | ArchiveExtractionFormat::Rar => {
            inspect_archive_with_seven_zip(archive, password, cancel).await
        }
    }
}

pub async fn extract_archive(
    request: ArchiveExtractionRequest,
    cancel: CancellationToken,
) -> Result<ExtractedArchive, FileError> {
    extract_archive_with_progress(request, cancel, |_| {}).await
}

pub async fn extract_archive_with_progress(
    request: ArchiveExtractionRequest,
    cancel: CancellationToken,
    progress: impl FnMut(ArchiveProgress) + Send + 'static,
) -> Result<ExtractedArchive, FileError> {
    extract_archive_with_controls_and_progress(
        request,
        FileOperationControls::running(cancel),
        progress,
    )
    .await
}

pub async fn extract_archive_with_controls_and_progress(
    request: ArchiveExtractionRequest,
    mut controls: FileOperationControls,
    progress: impl FnMut(ArchiveProgress) + Send + 'static,
) -> Result<ExtractedArchive, FileError> {
    let format = extraction_format(&request)?;
    controls.wait_until_running().await?;
    // 出错或取消时不删已经解出来的东西，也不删新建的文件夹：清理一旦有 bug 会多删用户文件。
    let target = match format {
        ArchiveExtractionFormat::Tar => extract_tar_archive(&request, controls, progress).await?,
        ArchiveExtractionFormat::Zip
        | ArchiveExtractionFormat::SevenZip
        | ArchiveExtractionFormat::Rar => {
            extract_archive_with_seven_zip(&request, controls, progress).await?
        }
    };
    Ok(ExtractedArchive {
        placed: target.placed(),
    })
}

fn extraction_format(
    request: &ArchiveExtractionRequest,
) -> Result<ArchiveExtractionFormat, FileError> {
    archive_extraction_format_for_path(&request.archive).ok_or(FileError::Unsupported(
        "archive format is not supported for extraction",
    ))
}

/// 去掉压缩包后缀作为解压出来的文件夹名：`a.tar.gz` → `a`。
pub fn archive_folder_name(archive: &Path) -> Option<OsString> {
    let file_name = archive.file_name()?;
    if let Some(text) = file_name.to_str() {
        if let Some((suffix, _)) = archive_suffix(text) {
            let stem = &text[..text.len() - suffix.len()];
            if !stem.is_empty() {
                return Some(OsString::from(stem));
            }
        }
    }
    archive.file_stem().map(OsStr::to_os_string)
}

pub(crate) fn reject_tar_password(
    archive: &Path,
    password: Option<&ArchivePassword>,
) -> Result<(), FileError> {
    if password.is_some() {
        return Err(FileError::InvalidInput {
            path: archive.to_path_buf(),
            message: "tar archives do not support passwords".to_owned(),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suffixes_pick_the_format_and_the_folder_name() {
        for (name, format, folder) in [
            ("a.zip", ArchiveExtractionFormat::Zip, "a"),
            ("a.7z", ArchiveExtractionFormat::SevenZip, "a"),
            ("a.part1.rar", ArchiveExtractionFormat::Rar, "a.part1"),
            ("a.tar", ArchiveExtractionFormat::Tar, "a"),
            ("A.TAR.GZ", ArchiveExtractionFormat::Tar, "A"),
            ("a.tgz", ArchiveExtractionFormat::Tar, "a"),
            ("a.tar.xz", ArchiveExtractionFormat::Tar, "a"),
            ("a.txz", ArchiveExtractionFormat::Tar, "a"),
            ("a.tar.zst", ArchiveExtractionFormat::Tar, "a"),
            ("a.tzst", ArchiveExtractionFormat::Tar, "a"),
            ("a.tar.bz2", ArchiveExtractionFormat::Tar, "a"),
            ("a.tbz2", ArchiveExtractionFormat::Tar, "a"),
            ("a.tbz", ArchiveExtractionFormat::Tar, "a"),
            ("a.7z.001", ArchiveExtractionFormat::SevenZip, "a"),
            ("a.zip.001", ArchiveExtractionFormat::Zip, "a"),
            ("log.txt.gz", ArchiveExtractionFormat::SevenZip, "log.txt"),
            ("a.txt.xz", ArchiveExtractionFormat::SevenZip, "a.txt"),
            ("a.txt.zst", ArchiveExtractionFormat::SevenZip, "a.txt"),
            ("a.txt.bz2", ArchiveExtractionFormat::SevenZip, "a.txt"),
            ("a.cab", ArchiveExtractionFormat::SevenZip, "a"),
            ("disc.iso", ArchiveExtractionFormat::SevenZip, "disc"),
            ("tool.deb", ArchiveExtractionFormat::SevenZip, "tool"),
            ("app.apk", ArchiveExtractionFormat::Zip, "app"),
            ("book.epub", ArchiveExtractionFormat::Zip, "book"),
            ("comic.cbr", ArchiveExtractionFormat::Rar, "comic"),
        ] {
            let path = Path::new("/tmp").join(name);
            assert_eq!(
                archive_extraction_format_for_path(&path),
                Some(format),
                "{name}"
            );
            assert_eq!(
                archive_folder_name(&path).unwrap(),
                OsStr::new(folder),
                "{name}"
            );
        }
        assert_eq!(archive_extraction_format_for_path("/tmp/a.txt"), None);
        assert_eq!(archive_extraction_format_for_path("/tmp/a.002"), None);
    }

    /// 外壳（安装包、电子书、光盘镜像……）能进去看、能解压，但双击不当文件夹进去。
    #[test]
    fn containers_are_archives_that_do_not_open_as_folders() {
        for archive in [
            "/tmp/a.zip",
            "/tmp/a.tar.zst",
            "/tmp/log.gz",
            "/tmp/a.7z.001",
        ] {
            assert!(is_supported_archive_path(archive), "{archive}");
            assert!(archive_opens_as_folder(archive), "{archive}");
        }
        for container in [
            "/tmp/a.iso",
            "/tmp/a.deb",
            "/tmp/a.rpm",
            "/tmp/a.apk",
            "/tmp/a.jar",
            "/tmp/a.EPUB",
            "/tmp/a.cbz",
            "/tmp/a.cbr",
            "/tmp/a.whl",
        ] {
            assert!(is_supported_archive_path(container), "{container}");
            assert!(!archive_opens_as_folder(container), "{container}");
            assert_eq!(
                archive_kind_for_path(container),
                Some(ArchiveKind::Container)
            );
        }
    }
}
