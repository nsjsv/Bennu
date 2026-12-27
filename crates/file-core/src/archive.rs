//! 新建压缩包：zip、7z 交给系统 7z，tar.gz / tar.xz / tar.zst 交给系统 tar 加对应的压缩程序。

use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io;
use std::num::NonZeroU64;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use tokio_util::sync::CancellationToken;

use self::compressed_tar::write_compressed_tar_archive;
use self::seven_zip::write_archive_with_seven_zip;
use crate::{
    entry_name_candidates, rename_to_free_name, ArchiveProgress, EntryNameKind, FileError,
    FileKind, FileOperationControls,
};

mod compressed_tar;
mod seven_zip;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveFormat {
    Zip,
    SevenZip,
    TarGz,
    TarXz,
    TarZst,
}

impl ArchiveFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::SevenZip => "7z",
            Self::TarGz => "tar.gz",
            Self::TarXz => "tar.xz",
            Self::TarZst => "tar.zst",
        }
    }

    /// tar 没有加密：带密码只有 zip、7z。
    pub fn supports_password(self) -> bool {
        matches!(self, Self::Zip | Self::SevenZip)
    }

    /// 分卷只有 7z 写的 zip、7z 能做；tar 流要另外切，解压时也接不上。
    pub fn supports_volumes(self) -> bool {
        matches!(self, Self::Zip | Self::SevenZip)
    }

    /// 建这种包要的外部程序（gzip 各系统都有，不列）。
    pub fn required_tool(self) -> Option<crate::ExternalTool> {
        match self {
            Self::Zip | Self::SevenZip => Some(crate::ExternalTool::SevenZip),
            Self::TarGz => None,
            Self::TarXz => Some(crate::ExternalTool::Xz),
            Self::TarZst => Some(crate::ExternalTool::Zstd),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveCompressionLevel {
    Store,
    Fast,
    Balanced,
    Maximum,
}

impl ArchiveCompressionLevel {
    fn seven_zip_level(self) -> &'static str {
        match self {
            Self::Store => "-mx=0",
            Self::Fast => "-mx=1",
            Self::Balanced => "-mx=5",
            Self::Maximum => "-mx=9",
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ArchivePassword(String);

impl ArchivePassword {
    pub fn new(password: impl Into<String>) -> Option<Self> {
        let password = password.into();
        (!password.is_empty()).then_some(Self(password))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    /// 建 `format` 的包能不能用这个密码。zip 没说密码按什么编码，7z 建 zip 时只收英文键盘上打得出的，
    /// 最长 99 个。
    pub fn can_lock(&self, format: ArchiveFormat) -> bool {
        format != ArchiveFormat::Zip
            || self.0.len() <= 99
                && self
                    .0
                    .chars()
                    .all(|character| character == ' ' || character.is_ascii_graphic())
    }
}

impl fmt::Debug for ArchivePassword {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ArchivePassword(<redacted>)")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveCreationRequest {
    pub sources: Arc<[PathBuf]>,
    pub target: PathBuf,
    pub format: ArchiveFormat,
    pub compression_level: ArchiveCompressionLevel,
    pub password: Option<ArchivePassword>,
    /// 分卷：每卷最多这么多字节，写出 `target.001`、`target.002`……只有 zip、7z 能分
    /// （[`ArchiveFormat::supports_volumes`]）。
    pub volume_size: Option<NonZeroU64>,
}

impl ArchiveCreationRequest {
    /// 建好后用户看到的那个文件：不分卷是 `target`，分卷是第一卷 `target.001`（从它打开）。
    pub fn first_file(&self) -> PathBuf {
        match self.volume_size {
            Some(_) => volume_path(&self.target, 1),
            None => self.target.clone(),
        }
    }

    /// 这次会写出的、已经存在的文件：分卷时是名字形如 `target.NNN` 的全部文件。
    fn existing_outputs(&self) -> Vec<PathBuf> {
        let Some(_) = self.volume_size else {
            return self
                .target
                .exists()
                .then(|| self.target.clone())
                .into_iter()
                .collect();
        };
        let (Some(directory), Some(name)) = (self.target.parent(), self.target.file_name()) else {
            return Vec::new();
        };
        let Ok(entries) = fs::read_dir(directory) else {
            return Vec::new();
        };
        entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| is_volume_of(path, name))
            .collect()
    }

    /// 写好的包（分卷是全部各卷）从 `staging` 放到目标，返回用户看到的那个文件。压缩途中目标名被别的东西
    /// 占了就按「名字 2」顺延，那个不碰。
    fn publish(&self, staging: &Path) -> Result<PathBuf, FileError> {
        let name = self.target.file_name().expect("目标在入口处有名字");
        let written = fs::read_dir(staging)
            .and_then(|entries| {
                entries
                    .map(|entry| entry.map(|entry| entry.file_name()))
                    .collect::<io::Result<Vec<_>>>()
            })
            .map_err(|source| FileError::ReadDirectory {
                path: staging.to_path_buf(),
                source,
            })?;
        for target in self.numbered_targets() {
            // 每一卷都是「目标名 + 卷号」；不分卷时卷号是空的。
            let moves = written
                .iter()
                .map(|file| {
                    let volume = &file.as_bytes()[name.len()..];
                    let mut to = target.as_os_str().to_os_string();
                    to.push(OsStr::from_bytes(volume));
                    (staging.join(file), PathBuf::from(to))
                })
                .collect::<Vec<_>>();
            if move_all_to_free_names(&moves)? {
                return Ok(Self {
                    target,
                    ..self.clone()
                }
                .first_file());
            }
        }
        Err(FileError::EntryNameCandidatesExhausted {
            directory: self.target.parent().unwrap_or(Path::new("/")).to_path_buf(),
            base: name.to_os_string(),
        })
    }

    /// 目标，和编了号的目标。号加在整段后缀前面：`a 2.tar.gz`。
    fn numbered_targets(&self) -> impl Iterator<Item = PathBuf> + '_ {
        let name = self.target.file_name().expect("目标在入口处有名字");
        let suffix = format!(".{}", self.format.extension());
        let stem = name
            .as_bytes()
            .strip_suffix(suffix.as_bytes())
            .map(OsStr::from_bytes);
        entry_name_candidates(stem.unwrap_or(name), EntryNameKind::Directory).map(
            move |mut candidate| {
                if stem.is_some() {
                    candidate.push(&suffix);
                }
                self.target.with_file_name(candidate)
            },
        )
    }
}

/// 全部换到新名字；有一个名字被占了就全放回去、返回 `false`。
fn move_all_to_free_names(moves: &[(PathBuf, PathBuf)]) -> Result<bool, FileError> {
    let moved = |from: &Path, to: &Path| {
        rename_to_free_name(from, to).map_err(|source| FileError::Rename {
            from: from.to_path_buf(),
            to: to.to_path_buf(),
            source,
        })
    };
    for (index, (from, to)) in moves.iter().enumerate() {
        match rename_to_free_name(from, to) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                for (from, to) in &moves[..index] {
                    moved(to, from)?;
                }
                return Ok(false);
            }
            Err(source) => {
                return Err(FileError::Rename {
                    from: from.clone(),
                    to: to.clone(),
                    source,
                })
            }
        }
    }
    Ok(true)
}

/// 第 `number` 卷：`x.7z` → `x.7z.001`。
fn volume_path(target: &Path, number: u32) -> PathBuf {
    let mut name = target.as_os_str().to_os_string();
    name.push(format!(".{number:03}"));
    PathBuf::from(name)
}

fn is_volume_of(path: &Path, target_name: &std::ffi::OsStr) -> bool {
    let (Some(name), target) = (path.file_name(), target_name.as_bytes()) else {
        return false;
    };
    let name = name.as_bytes();
    name.len() == target.len() + 4
        && name.starts_with(target)
        && name[target.len()] == b'.'
        && name[target.len() + 1..].iter().all(u8::is_ascii_digit)
}

#[derive(Debug, Clone)]
struct ArchiveEntry {
    relative_path: PathBuf,
    kind: FileKind,
    source_bytes: u64,
}

/// 压缩前先把来源扫一遍：外部命令只报百分比或字节流，总字节和条目数要自己算才能写进文字。
struct ArchiveSources {
    base_directory: PathBuf,
    /// 相对 `base_directory`，按请求里的顺序，交给外部命令。
    relative_sources: Vec<PathBuf>,
    /// 来源和它们底下的全部条目，目录内按名字排序。
    entries: Vec<ArchiveEntry>,
    total_bytes: u64,
}

pub async fn create_archive_with_progress(
    request: ArchiveCreationRequest,
    cancel: CancellationToken,
    progress: impl FnMut(ArchiveProgress) + Send + 'static,
) -> Result<PathBuf, FileError> {
    create_archive_with_controls_and_progress(
        request,
        FileOperationControls::running(cancel),
        progress,
    )
    .await
}

pub async fn create_archive_with_controls_and_progress(
    request: ArchiveCreationRequest,
    mut controls: FileOperationControls,
    progress: impl FnMut(ArchiveProgress) + Send + 'static,
) -> Result<PathBuf, FileError> {
    validate_archive_request(&request)?;
    controls.wait_until_running().await?;
    let sources = scan_sources(&request, &controls).await?;
    if request.format == ArchiveFormat::Zip {
        ensure_utf8_zip_names(&sources)?;
    }
    // 写在目标旁边自己的隐藏目录里，写完才换成正式名。失败、取消时连目录一起删：里面都是这次写的，目标
    // 那个名字上不管有什么都碰不到；坏了的包也不会顶着正常的名字留下来（用户确认要删）。
    let staging = tempfile::Builder::new()
        .prefix(".bennu-compress-")
        .tempdir_in(request.target.parent().unwrap_or(Path::new("/")))
        .map_err(|source| FileError::CreateFile {
            path: request.target.clone(),
            source,
        })?;
    let written = staging
        .path()
        .join(request.target.file_name().expect("目标在入口处有名字"));
    match request.format {
        ArchiveFormat::Zip | ArchiveFormat::SevenZip => {
            ensure_seven_zip_holds(&sources)?;
            write_archive_with_seven_zip(&request, &sources, &written, controls, progress).await?;
        }
        ArchiveFormat::TarGz | ArchiveFormat::TarXz | ArchiveFormat::TarZst => {
            write_compressed_tar_archive(&request, &sources, &written, controls, progress).await?;
        }
    }
    request.publish(staging.path())
}

fn validate_archive_request(request: &ArchiveCreationRequest) -> Result<(), FileError> {
    if request.sources.is_empty() {
        return Err(FileError::InvalidInput {
            path: request.target.clone(),
            message: "archive must contain at least one source".to_owned(),
        });
    }
    if request.target.file_name().is_none() {
        return Err(FileError::InvalidInput {
            path: request.target.clone(),
            message: "archive has no name".to_owned(),
        });
    }
    if !request.format.supports_password() && request.password.is_some() {
        return Err(FileError::InvalidInput {
            path: request.target.clone(),
            message: format!(
                "{} archives do not support passwords",
                request.format.extension()
            ),
        });
    }
    if request.volume_size.is_some() && !request.format.supports_volumes() {
        return Err(FileError::InvalidInput {
            path: request.target.clone(),
            message: format!(
                "{} archives cannot be split into volumes",
                request.format.extension()
            ),
        });
    }
    if let Some(existing) = request.existing_outputs().into_iter().next() {
        return Err(FileError::CreateFile {
            path: existing,
            source: io::Error::new(io::ErrorKind::AlreadyExists, "target already exists"),
        });
    }
    Ok(())
}

async fn scan_sources(
    request: &ArchiveCreationRequest,
    controls: &FileOperationControls,
) -> Result<ArchiveSources, FileError> {
    let sources = request.sources.clone();
    let target = request.target.clone();
    let cancel = controls.cancellation_token();
    tokio::task::spawn_blocking(move || {
        let base_directory = common_source_parent(&sources)?;
        ensure_target_is_outside(&target, &sources)?;
        let mut relative_sources = Vec::with_capacity(sources.len());
        let mut entries = Vec::new();
        for source in sources.iter() {
            let relative_path = archive_relative_path(source, &base_directory)?;
            relative_sources.push(relative_path.clone());
            collect_archive_entry(source, relative_path, &cancel, &mut entries)?;
        }
        let total_bytes = archive_source_bytes(&entries, &target)?;
        Ok(ArchiveSources {
            base_directory,
            relative_sources,
            entries,
            total_bytes,
        })
    })
    .await
    .map_err(|error| FileError::Archive {
        path: request.target.clone(),
        message: error.to_string(),
    })?
}

/// 包放在被压缩的文件夹里面，会把写到一半的自己也压进去。
fn ensure_target_is_outside(target: &Path, sources: &[PathBuf]) -> Result<(), FileError> {
    let real = |path: &Path| {
        fs::canonicalize(path).map_err(|source| FileError::Metadata {
            path: path.to_path_buf(),
            source,
        })
    };
    let landing = real(target.parent().unwrap_or(Path::new("/")))?;
    for source in sources {
        let is_directory = fs::symlink_metadata(source).is_ok_and(|metadata| metadata.is_dir());
        if is_directory && landing.starts_with(real(source)?) {
            return Err(FileError::InvalidInput {
                path: target.to_path_buf(),
                message: "the archive cannot be inside a folder that goes into it".to_owned(),
            });
        }
    }
    Ok(())
}

/// 链接存成链接，不跟进去：指向上级的会没完没了，指向 `/` 的会把整个系统打进来，断了的会让整个压缩失败。
fn collect_archive_entry(
    path: &Path,
    relative_path: PathBuf,
    cancel: &CancellationToken,
    entries: &mut Vec<ArchiveEntry>,
) -> Result<(), FileError> {
    if cancel.is_cancelled() {
        return Err(FileError::Cancelled);
    }
    let metadata = fs::symlink_metadata(path).map_err(|source| FileError::Metadata {
        path: path.to_path_buf(),
        source,
    })?;
    let kind = FileKind::of(metadata.file_type());
    entries.push(ArchiveEntry {
        relative_path: relative_path.clone(),
        kind,
        source_bytes: if kind == FileKind::File {
            metadata.len()
        } else {
            0
        },
    });
    if kind != FileKind::Directory {
        return Ok(());
    }

    let mut children = fs::read_dir(path)
        .map_err(|source| FileError::ReadDirectory {
            path: path.to_path_buf(),
            source,
        })?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|source| FileError::ReadDirectory {
            path: path.to_path_buf(),
            source,
        })?;
    children.sort_by_key(|entry| entry.file_name());
    for child in children {
        let child_relative_path = relative_path.join(child.file_name());
        collect_archive_entry(&child.path(), child_relative_path, cancel, entries)?;
    }
    Ok(())
}

fn archive_source_bytes(entries: &[ArchiveEntry], target: &Path) -> Result<u64, FileError> {
    entries.iter().try_fold(0_u64, |total, entry| {
        total
            .checked_add(entry.source_bytes)
            .ok_or_else(|| FileError::InvalidInput {
                path: target.to_path_buf(),
                message: "archive source byte total exceeds the supported range".to_owned(),
            })
    })
}

fn common_source_parent(sources: &[PathBuf]) -> Result<PathBuf, FileError> {
    let Some(first_parent) = sources.first().and_then(|source| source.parent()) else {
        return Err(FileError::InvalidInput {
            path: PathBuf::new(),
            message: "archive source has no parent directory".to_owned(),
        });
    };
    let mut common = first_parent.to_path_buf();
    for source in sources.iter().skip(1) {
        let Some(parent) = source.parent() else {
            return Err(FileError::InvalidInput {
                path: source.clone(),
                message: "archive source has no parent directory".to_owned(),
            });
        };
        while !parent.starts_with(&common) {
            if !common.pop() {
                return Err(FileError::InvalidInput {
                    path: source.clone(),
                    message: "archive sources do not share a parent directory".to_owned(),
                });
            }
        }
    }
    Ok(common)
}

fn archive_relative_path(path: &Path, base_directory: &Path) -> Result<PathBuf, FileError> {
    let relative = path
        .strip_prefix(base_directory)
        .map_err(|_| FileError::InvalidInput {
            path: path.to_path_buf(),
            message: "archive source is outside the shared parent directory".to_owned(),
        })?;
    if relative.as_os_str().is_empty() || path_has_parent_reference(relative) {
        return Err(FileError::InvalidInput {
            path: path.to_path_buf(),
            message: "archive source name is not safe".to_owned(),
        });
    }
    Ok(relative.to_path_buf())
}

fn path_has_parent_reference(path: &Path) -> bool {
    path.components().any(|component| {
        matches!(
            component,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    })
}

/// zip 的名字按 UTF-8 写（7z 加 `-mcu=on`）：动手前确认每个名字都是 UTF-8，不是就一个
/// 文件都不建、7z 也不启动——否则 7z 会把原始字节标成 UTF-8 写进去。
fn ensure_utf8_zip_names(sources: &ArchiveSources) -> Result<(), FileError> {
    match sources
        .entries
        .iter()
        .find(|entry| entry.relative_path.to_str().is_none())
    {
        Some(entry) => Err(FileError::InvalidInput {
            path: sources.base_directory.join(&entry.relative_path),
            message: "ZIP archive entry names must be valid UTF-8".to_owned(),
        }),
        None => Ok(()),
    }
}

/// 管道、套接字、设备：7z 会去打开它们，管道没有人写就永远等着。tar 自己认得，不用问。
fn ensure_seven_zip_holds(sources: &ArchiveSources) -> Result<(), FileError> {
    match sources
        .entries
        .iter()
        .find(|entry| entry.kind == FileKind::Other)
    {
        Some(entry) => Err(FileError::InvalidInput {
            path: sources.base_directory.join(&entry.relative_path),
            message: "pipes, sockets and devices cannot go into this kind of archive".to_owned(),
        }),
        None => Ok(()),
    }
}
