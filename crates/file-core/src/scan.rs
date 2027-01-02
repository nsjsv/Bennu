use std::ffi::CStr;
use std::ffi::OsString;
use std::mem::MaybeUninit;
use std::path::{Path, PathBuf};

use thiserror::Error;
use tokio::fs;
use tokio::task::spawn_blocking;
use tokio_util::sync::CancellationToken;

use crate::hidden_names::HiddenNames;
use crate::{
    resolve_directory_metadata, sort_discovered_entry_indices, sort_entries, DirectoryEntry,
    DirectoryMetadataRequest, DirectoryMetadataRequirement, DirectoryMetadataResolver,
    DiscoveredDirectoryEntry, FileKind, LeftoverEntry, SortDirection, SortField, UnrestoredEntry,
};

const DIRECTORY_SCAN_BATCH_SIZE: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanOptions {
    pub include_hidden: bool,
    /// 用户点名要去的路径（地址栏输入、定位找到的文件）。不显示隐藏文件时，它途经的隐藏条目
    /// 照样列在各自的上一级里：要去的地方得看得见，其余隐藏条目照旧不列。
    pub revealed_path: Option<PathBuf>,
    pub sort_field: SortField,
    pub sort_direction: SortDirection,
    pub directories_first: bool,
}

impl ScanOptions {
    /// `directory` 里名叫 `name` 的条目会不会出现在列表里。全量扫描、增量变化、文件监听、
    /// 归档和回收站都用这一条规则，否则增量与重扫得到的列表会不一样。算不算隐藏由调用方说：
    /// 条目上记着（见 [`HiddenNames`]）。
    pub fn includes_entry(
        &self,
        directory: &Path,
        name: &std::ffi::OsStr,
        is_hidden: bool,
    ) -> bool {
        self.include_hidden
            || !is_hidden
            || self
                .revealed_path
                .as_deref()
                .and_then(|revealed| revealed.strip_prefix(directory).ok())
                .and_then(|rest| rest.iter().next())
                == Some(name)
    }

    /// 只有条目完整路径时的同一条规则。
    pub fn includes_path(&self, path: &Path, is_hidden: bool) -> bool {
        match (path.parent(), path.file_name()) {
            (Some(directory), Some(name)) => self.includes_entry(directory, name, is_hidden),
            _ => true,
        }
    }
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            include_hidden: false,
            revealed_path: None,
            sort_field: SortField::Name,
            sort_direction: SortDirection::Ascending,
            directories_first: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct DirectoryDiscovery {
    pub path: PathBuf,
    /// 扫描顺序。
    pub entries: Vec<DiscoveredDirectoryEntry>,
    /// 按扫描规则排好的下标。
    pub order: Vec<usize>,
    pub metadata_resolver: DirectoryMetadataResolver,
    pub warnings: Vec<ScanWarning>,
    /// 读到的隐藏条目数，不论这次列没列出来：状态栏不显示隐藏文件时也要告诉用户有几个。
    pub hidden_entries: usize,
}

#[derive(Debug, Clone)]
pub struct DirectoryDiscoveryBatch {
    pub path: PathBuf,
    pub entries: Vec<DiscoveredDirectoryEntry>,
    pub warnings: Vec<ScanWarning>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryScan {
    pub path: PathBuf,
    pub entries: Vec<DirectoryEntry>,
    pub skipped: Vec<ScanWarning>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanWarning {
    pub path: PathBuf,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryScanBatch {
    pub path: PathBuf,
    pub entries: Vec<DirectoryEntry>,
    pub skipped: Vec<ScanWarning>,
}

pub async fn discover_directory_with_progress(
    path: impl AsRef<Path>,
    options: ScanOptions,
    cancellation: CancellationToken,
    mut on_batch: impl FnMut(DirectoryDiscoveryBatch),
) -> Result<DirectoryDiscovery, FileError> {
    let path = path.as_ref().to_path_buf();
    if cancellation.is_cancelled() {
        return Err(FileError::Cancelled);
    }
    if let Some(resolved) = crate::archive_vfs::resolve_archive_virtual_path(&path) {
        return crate::archive_vfs::discover_archive_directory(
            &path,
            &resolved,
            options,
            cancellation,
        )
        .await;
    }
    // 一起读：网络盘上先读清单再读目录要多等一个来回。
    let folder = path.clone();
    let (reader, hidden_names) = tokio::join!(
        fs::read_dir(&path),
        spawn_blocking(move || HiddenNames::of(&folder)),
    );
    let mut reader = reader.map_err(|source| FileError::ReadDirectory {
        path: path.clone(),
        source,
    })?;
    let hidden_names = hidden_names.expect("读清单不会崩");
    let mut entries = Vec::new();
    let mut warnings = Vec::new();
    let mut batch_entries = Vec::new();
    let mut batch_warnings = Vec::new();
    let mut hidden_entries = 0;

    loop {
        let next_entry = tokio::select! {
            _ = cancellation.cancelled() => return Err(FileError::Cancelled),
            next_entry = reader.next_entry() => next_entry,
        };
        let dir_entry = match next_entry {
            Ok(Some(dir_entry)) => dir_entry,
            Ok(None) => break,
            Err(source) => {
                return Err(FileError::ReadEntry {
                    path: path.clone(),
                    source,
                })
            }
        };
        let name = dir_entry.file_name();
        let is_hidden = hidden_names.includes(&name);
        hidden_entries += usize::from(is_hidden);
        if !options.includes_entry(&path, &name, is_hidden) {
            continue;
        }
        let entry_path = dir_entry.path();
        let file_type = tokio::select! {
            _ = cancellation.cancelled() => return Err(FileError::Cancelled),
            file_type = dir_entry.file_type() => file_type,
        };
        let entry = match file_type {
            Ok(file_type) => {
                let kind = FileKind::of(file_type);
                DiscoveredDirectoryEntry::new(entry_path, name, kind, is_hidden)
            }
            Err(source) => {
                let warning = ScanWarning {
                    path: entry_path.clone(),
                    message: source.to_string(),
                };
                warnings.push(warning.clone());
                batch_warnings.push(warning);
                DiscoveredDirectoryEntry::with_unavailable_filesystem_metadata(
                    entry_path,
                    name,
                    is_hidden,
                    source.to_string(),
                )
            }
        };
        entries.push(entry.clone());
        batch_entries.push(entry);

        if batch_entries.len() + batch_warnings.len() >= DIRECTORY_SCAN_BATCH_SIZE {
            emit_directory_discovery_batch(
                &path,
                &mut batch_entries,
                &mut batch_warnings,
                &mut on_batch,
            );
        }
    }
    emit_directory_discovery_batch(
        &path,
        &mut batch_entries,
        &mut batch_warnings,
        &mut on_batch,
    );
    let order = sort_discovered_entry_indices(&entries, &options);
    let metadata_resolver = DirectoryMetadataResolver::new(path.clone());

    Ok(DirectoryDiscovery {
        path,
        entries,
        order,
        metadata_resolver,
        warnings,
        hidden_entries,
    })
}

fn emit_directory_discovery_batch(
    path: &Path,
    entries: &mut Vec<DiscoveredDirectoryEntry>,
    warnings: &mut Vec<ScanWarning>,
    on_batch: &mut impl FnMut(DirectoryDiscoveryBatch),
) {
    if entries.is_empty() && warnings.is_empty() {
        return;
    }
    on_batch(DirectoryDiscoveryBatch {
        path: path.to_path_buf(),
        entries: std::mem::take(entries),
        warnings: std::mem::take(warnings),
    });
}

pub async fn scan_directory(
    path: impl AsRef<Path>,
    options: ScanOptions,
) -> Result<DirectoryScan, FileError> {
    scan_directory_with_progress(path, options, CancellationToken::new(), |_| {}).await
}

pub async fn scan_directory_with_progress(
    path: impl AsRef<Path>,
    options: ScanOptions,
    cancellation: CancellationToken,
    mut on_batch: impl FnMut(DirectoryScanBatch),
) -> Result<DirectoryScan, FileError> {
    let discovery =
        discover_directory_with_progress(path, options.clone(), cancellation.clone(), |_| {})
            .await?;
    let metadata_resolution = resolve_directory_metadata(
        discovery.metadata_resolver.clone(),
        DirectoryMetadataRequest {
            request_generation: 0,
            requirement: DirectoryMetadataRequirement::IdentityNames,
            targets: discovery
                .entries
                .iter()
                .map(DiscoveredDirectoryEntry::display_entry)
                .collect(),
        },
        cancellation,
    )
    .await?;
    let mut entries = discovery
        .entries
        .iter()
        .filter_map(DiscoveredDirectoryEntry::complete_entry)
        .collect::<Vec<_>>();
    sort_entries(&mut entries, &options);
    let mut skipped = discovery.warnings;
    for warning in metadata_resolution.warnings {
        if !skipped.contains(&warning) {
            skipped.push(warning);
        }
    }
    emit_complete_scan_batches(&discovery.path, &entries, &skipped, &mut on_batch);

    Ok(DirectoryScan {
        path: discovery.path,
        entries,
        skipped,
    })
}

fn emit_complete_scan_batches(
    path: &Path,
    entries: &[DirectoryEntry],
    skipped: &[ScanWarning],
    on_batch: &mut impl FnMut(DirectoryScanBatch),
) {
    let mut pending_skipped = skipped.to_vec();
    for chunk in entries.chunks(DIRECTORY_SCAN_BATCH_SIZE) {
        on_batch(DirectoryScanBatch {
            path: path.to_path_buf(),
            entries: chunk.to_vec(),
            skipped: std::mem::take(&mut pending_skipped),
        });
    }
    if entries.is_empty() && !pending_skipped.is_empty() {
        on_batch(DirectoryScanBatch {
            path: path.to_path_buf(),
            entries: Vec::new(),
            skipped: pending_skipped,
        });
    }
}

pub(crate) fn lookup_unix_user_name(uid: u32) -> String {
    let mut buffer = vec![0_u8; unix_account_lookup_buffer_len()];
    loop {
        let mut passwd = MaybeUninit::<libc::passwd>::zeroed();
        let mut result: *mut libc::passwd = std::ptr::null_mut();
        let status = unsafe {
            libc::getpwuid_r(
                uid as libc::uid_t,
                passwd.as_mut_ptr(),
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                &mut result,
            )
        };
        if status == 0 {
            if result.is_null() {
                return uid.to_string();
            }
            let name_ptr = unsafe { (*result).pw_name };
            if name_ptr.is_null() {
                return uid.to_string();
            }
            return unsafe { CStr::from_ptr(name_ptr) }
                .to_string_lossy()
                .into_owned();
        }
        if status == libc::ERANGE {
            buffer.resize(buffer.len().saturating_mul(2).max(1), 0);
            continue;
        }
        return uid.to_string();
    }
}

pub(crate) fn lookup_unix_group_name(gid: u32) -> String {
    let mut buffer = vec![0_u8; unix_group_lookup_buffer_len()];
    loop {
        let mut group = MaybeUninit::<libc::group>::zeroed();
        let mut result: *mut libc::group = std::ptr::null_mut();
        let status = unsafe {
            libc::getgrgid_r(
                gid as libc::gid_t,
                group.as_mut_ptr(),
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                &mut result,
            )
        };
        if status == 0 {
            if result.is_null() {
                return gid.to_string();
            }
            let name_ptr = unsafe { (*result).gr_name };
            if name_ptr.is_null() {
                return gid.to_string();
            }
            return unsafe { CStr::from_ptr(name_ptr) }
                .to_string_lossy()
                .into_owned();
        }
        if status == libc::ERANGE {
            buffer.resize(buffer.len().saturating_mul(2).max(1), 0);
            continue;
        }
        return gid.to_string();
    }
}

fn unix_account_lookup_buffer_len() -> usize {
    let size = unsafe { libc::sysconf(libc::_SC_GETPW_R_SIZE_MAX) };
    if size > 0 {
        size as usize
    } else {
        1024
    }
}

fn unix_group_lookup_buffer_len() -> usize {
    let size = unsafe { libc::sysconf(libc::_SC_GETGR_R_SIZE_MAX) };
    if size > 0 {
        size as usize
    } else {
        1024
    }
}

/// 要做的事本身不成立，再试几次也一样。
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("a directory cannot go inside itself")]
    DirectoryIntoItself,
    #[error("the source lies inside the directory it would replace")]
    ReplacingItsSource,
    #[error("a link cannot replace what it points to or into")]
    LinkOverWhatItPointsTo,
    #[error("the source and the target are the same item")]
    SameItem,
    #[error("pipes, sockets and devices cannot be copied")]
    SpecialFile,
    #[error("pipes, sockets and devices cannot go into this kind of archive")]
    SpecialFileInArchive,
    #[error("the archive cannot be inside a folder that goes into it")]
    ArchiveInsideItsSource,
    #[error("ZIP archive entry names must be valid UTF-8")]
    ZipNameNotUtf8,
    #[error("the trash is inside it")]
    HoldsTheTrash,
    /// 列出来以后别的程序动过它：不知道还是不是用户看着的那一个。
    #[error("it changed since the trash was listed")]
    ChangedInTrash,
}

/// 包为什么打不开。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveDamage {
    /// 开头就不对：坏了，或者根本不是压缩包。
    Unreadable,
    /// 开头是好的，后面少了一截：多半没下载完。
    CutShort,
    /// 分卷里靠后的一卷，得从第一卷打开。
    LaterVolume,
}

#[derive(Debug, Error)]
pub enum FileError {
    #[error("could not read directory {path:?}: {source}")]
    ReadDirectory {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("could not read directory entry in {path:?}: {source}")]
    ReadEntry {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("could not read metadata for {path:?}: {source}")]
    Metadata {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("could not create directory {path:?}: {source}")]
    CreateDirectory {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("could not create file {path:?}: {source}")]
    CreateFile {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("could not create link {link:?} to {target:?}: {source}")]
    CreateSymbolicLink {
        link: PathBuf,
        target: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("could not rename {from:?} to {to:?}: {source}")]
    Rename {
        from: PathBuf,
        to: PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// 改名或移动失败后回滚没能回到操作前。`cause` 是最初的失败,
    /// `unrestored` 逐条记录没恢复的条目此刻在哪里,`leftover_entries`
    /// 是本次新建、回滚时却没能删掉的目录或链接。
    #[error("{cause}; {}", rollback_details(.unrestored, .leftover_entries))]
    EntryMovesIncomplete {
        cause: Box<FileError>,
        unrestored: Vec<UnrestoredEntry>,
        leftover_entries: Vec<LeftoverEntry>,
    },
    #[error("could not copy {from:?} to {to:?}: {source}")]
    Copy {
        from: PathBuf,
        to: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("could not move {from:?} to {to:?}: {source}")]
    Move {
        from: PathBuf,
        to: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("could not preserve timestamps for {path:?}: {source}")]
    PreserveTimes {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// 跨盘移动：内容拷完了，但没能真写到盘上。
    #[error("could not finish writing to the disk at {path:?}: {source}; the originals were kept")]
    Flush {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("could not delete {path:?}: {source}")]
    Delete {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("could not move {path:?} to trash: {source}")]
    MoveToTrash {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// 回收站（或者里面的一项）不对劲，没有动它。
    #[error("{path:?}: {message}")]
    Trash { path: PathBuf, message: String },
    /// 清空时不止一项没删掉。
    #[error("{} item(s) in the trash were not deleted: {first}{}", .others.len() + 1, .others.iter().map(|other| format!("; {other}")).collect::<String>())]
    TrashNotEmptied {
        first: Box<FileError>,
        others: Vec<FileError>,
    },
    /// 这个位置用不了回收站（建不起合规的回收站、系统内部挂载等），什么都没动。
    /// 调用方据此问用户要不要直接永久删除。
    #[error("{path:?} cannot be moved to Trash: {reason}")]
    TrashUnavailable { path: PathBuf, reason: String },
    #[error("archive {path:?}: {message}")]
    Archive { path: PathBuf, message: String },
    /// 整个包打不开，再试也没用；`reported` 是工具的原话，给日志看。
    #[error("archive {path:?} cannot be read ({damage:?}): {reported}")]
    DamagedArchive {
        path: PathBuf,
        damage: ArchiveDamage,
        reported: String,
    },
    #[error("could not convert {path:?}: {message}")]
    Convert { path: PathBuf, message: String },
    /// 要抽声音的视频里没有音轨;转换失败原因按界面语言写给用户。
    #[error("{path:?} has no audio track")]
    NoAudioTrack { path: PathBuf },
    /// 要转换的文件坏了，或者不是它扩展名说的那种。
    #[error("{path:?} is damaged or not in a readable format")]
    DamagedMedia { path: PathBuf },
    #[error("could not read {path:?} for checksum computation: {source}")]
    Checksum {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("archive {path:?} requires a password")]
    ArchivePasswordRequired { path: PathBuf },
    #[error("archive {path:?} password is incorrect")]
    ArchiveInvalidPassword { path: PathBuf },
    /// 放不下，一个字节都还没写：腾出地方再来一次就行。
    #[error(
        "{:?} needs {} bytes, but only {} are free there",
        .0.destination, .0.required_bytes, .0.available_bytes
    )]
    NotEnoughSpace(crate::SpaceShortage),
    #[error("{path:?}: {reason}")]
    Refused { path: PathBuf, reason: Refusal },
    #[error("invalid input for {path:?}: {message}")]
    InvalidInput { path: PathBuf, message: String },
    #[error("no available name based on {base:?} in {directory:?}")]
    EntryNameCandidatesExhausted { directory: PathBuf, base: OsString },
    #[error("invalid name {name:?}: {reason}")]
    InvalidEntryName {
        name: OsString,
        reason: crate::entry_naming::InvalidEntryName,
    },
    #[error("{path:?} already exists")]
    EntryNameTaken { path: PathBuf },
    #[error("operation cancelled")]
    Cancelled,
    #[error("application is stopping")]
    ApplicationStopping,
    #[error("unsupported operation: {0}")]
    Unsupported(&'static str),
    /// 可选的外部工具没装。文字里带上安装命令：错误转成文字后一路传到界面。
    #[error("{0} is not installed; {}", crate::external_tools::install_hint(*.0))]
    ToolMissing(crate::ExternalTool),
}

fn rollback_details(unrestored: &[UnrestoredEntry], leftover_entries: &[LeftoverEntry]) -> String {
    let mut parts = Vec::new();
    if !unrestored.is_empty() {
        let items = unrestored
            .iter()
            .map(|item| format!("{:?} -> {:?} ({})", item.original, item.current, item.error))
            .collect::<Vec<_>>()
            .join("; ");
        parts.push(format!("could not restore original names: {items}"));
    }
    if !leftover_entries.is_empty() {
        let entries = leftover_entries
            .iter()
            .map(|entry| format!("{:?} ({})", entry.path, entry.error))
            .collect::<Vec<_>>()
            .join("; ");
        parts.push(format!("could not remove created entries: {entries}"));
    }
    parts.join("; ")
}
