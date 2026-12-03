//! 新建压缩包：zip、7z 交给系统 7z，tar.gz / tar.xz / tar.zst 交给系统 tar 加对应的压缩程序。

use std::fmt;
use std::fs::{self, File};
use std::io;
use std::num::NonZeroU64;
use std::path::{Component, Path, PathBuf};

use tokio_util::sync::CancellationToken;

use self::compressed_tar::create_compressed_tar_archive;
use self::seven_zip::create_archive_with_seven_zip;
use crate::{ArchiveProgress, FileError, FileOperationControls};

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
}

impl fmt::Debug for ArchivePassword {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ArchivePassword(<redacted>)")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveCreationRequest {
    pub sources: Vec<PathBuf>,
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

    /// 失败、取消后删掉这次写出的半成品：坏了却顶着正常包的名字，留着会被当成好包用
    /// （用户确认要删）。分卷时开始前已确认一卷都不存在，`target.NNN` 都是这次写的。
    fn remove_outputs(&self) {
        let outputs = match self.volume_size {
            Some(_) => self.existing_outputs(),
            None => vec![self.target.clone()],
        };
        for output in outputs {
            let _ = fs::remove_file(output);
        }
    }
}

/// 第 `number` 卷：`x.7z` → `x.7z.001`。
fn volume_path(target: &Path, number: u32) -> PathBuf {
    let mut name = target.as_os_str().to_os_string();
    name.push(format!(".{number:03}"));
    PathBuf::from(name)
}

fn is_volume_of(path: &Path, target_name: &std::ffi::OsStr) -> bool {
    use std::os::unix::ffi::OsStrExt;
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
    is_directory: bool,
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
    match request.format {
        ArchiveFormat::Zip | ArchiveFormat::SevenZip => {
            create_archive_with_seven_zip(request, sources, controls, progress).await
        }
        ArchiveFormat::TarGz | ArchiveFormat::TarXz | ArchiveFormat::TarZst => {
            create_compressed_tar_archive(request, sources, controls, progress).await
        }
    }
}

fn validate_archive_request(request: &ArchiveCreationRequest) -> Result<(), FileError> {
    if request.sources.is_empty() {
        return Err(FileError::InvalidInput {
            path: request.target.clone(),
            message: "archive must contain at least one source".to_owned(),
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
        let mut relative_sources = Vec::with_capacity(sources.len());
        let mut entries = Vec::new();
        for source in &sources {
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

/// 跟着符号链接走（压进去的是链接指向的内容），和外部命令的设置一致。
fn collect_archive_entry(
    path: &Path,
    relative_path: PathBuf,
    cancel: &CancellationToken,
    entries: &mut Vec<ArchiveEntry>,
) -> Result<(), FileError> {
    if cancel.is_cancelled() {
        return Err(FileError::Cancelled);
    }
    let metadata = fs::metadata(path).map_err(|source| FileError::Metadata {
        path: path.to_path_buf(),
        source,
    })?;
    let is_directory = metadata.is_dir();
    entries.push(ArchiveEntry {
        relative_path: relative_path.clone(),
        is_directory,
        source_bytes: if is_directory { 0 } else { metadata.len() },
    });
    if !is_directory {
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

fn create_archive_file(path: &Path) -> Result<File, FileError> {
    File::options()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|source| FileError::CreateFile {
            path: path.to_path_buf(),
            source,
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
