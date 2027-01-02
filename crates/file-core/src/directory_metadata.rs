use std::collections::{BTreeSet, HashMap};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use std::os::unix::fs::MetadataExt;
use tokio::sync::OnceCell;
use tokio_util::sync::CancellationToken;

use crate::entry_record::EntryRecord;
use crate::hidden_names::{is_dot_name, HiddenNames};
use crate::{DirectoryEntry, FileError, FileKind, LinkTarget, ScanWarning};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryFilesystemMetadata {
    pub len: u64,
    pub modified: Option<SystemTime>,
    pub accessed: Option<SystemTime>,
    pub created: Option<SystemTime>,
    /// 状态改变时间（ctime）：内容、权限、所有者、改名、硬链接数变了都会更新，不是创建时间。
    pub changed: Option<SystemTime>,
    pub readonly: bool,
    pub permissions_mode: Option<u32>,
    pub user_id: Option<u32>,
    pub group_id: Option<u32>,
    /// 是链接时跟过去看到的东西；不是链接、跟不过去（没权限、绕成圈）时没有。
    pub link_target: Option<LinkTarget>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryIdentityNames {
    pub owner_name: Option<String>,
    pub group_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryMetadataUnavailable {
    message: String,
}

impl DirectoryMetadataUnavailable {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectoryMetadataState<'a, T> {
    Pending,
    Complete(&'a T),
    Unavailable(&'a DirectoryMetadataUnavailable),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DirectoryMetadataRequirement {
    Filesystem,
    IdentityNames,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryMetadataRequest {
    pub request_generation: u64,
    pub requirement: DirectoryMetadataRequirement,
    /// 要补的条目。补上的信息写进它们共享的记录，指向同一记录的句柄都看得到；请求不按下标找条目，
    /// 列表在请求发出后增删也补得对。
    pub targets: Vec<DirectoryEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryMetadataResolution {
    pub request_generation: u64,
    pub requirement: DirectoryMetadataRequirement,
    pub requested_targets: usize,
    /// 去掉重复之后补了几个条目。
    pub resolved_targets: usize,
    pub warnings: Vec<ScanWarning>,
    pub filesystem_calls: usize,
    pub user_name_lookups: usize,
    pub group_name_lookups: usize,
    pub identity_worker_runs: usize,
}

#[derive(Debug, Default)]
struct DirectoryMetadataCounters {
    filesystem_calls: AtomicUsize,
    user_name_lookups: AtomicUsize,
    group_name_lookups: AtomicUsize,
    identity_worker_runs: AtomicUsize,
}

/// 一个目录的补信息能力：只记目录和属主、属组名缓存，不握条目（条目由请求带来）。
#[derive(Debug, Clone)]
pub struct DirectoryMetadataResolver {
    path: PathBuf,
    user_names: Arc<Mutex<HashMap<u32, String>>>,
    group_names: Arc<Mutex<HashMap<u32, String>>>,
}

impl DirectoryMetadataResolver {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            user_names: Arc::new(Mutex::new(HashMap::new())),
            group_names: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

/// 界面条目背后的那份记录（移动、改名完成时从显示着的条目造新条目）。
impl From<&DirectoryEntry> for DiscoveredDirectoryEntry {
    fn from(entry: &DirectoryEntry) -> Self {
        Self {
            inner: Arc::clone(entry.record()),
        }
    }
}

/// 扫描得到的条目：数据在共享的 [`EntryRecord`] 里，转成界面用的 [`DirectoryEntry`] 只是多一个
/// 指向同一份的句柄。
#[derive(Debug, Clone)]
pub struct DiscoveredDirectoryEntry {
    inner: Arc<EntryRecord>,
}

impl DiscoveredDirectoryEntry {
    pub(crate) fn new(path: PathBuf, name: OsString, kind: FileKind, is_hidden: bool) -> Self {
        Self {
            inner: Arc::new(EntryRecord::new(
                path,
                name,
                kind,
                is_hidden,
                OnceCell::new(),
                OnceCell::new(),
            )),
        }
    }

    pub(crate) fn with_unavailable_filesystem_metadata(
        path: PathBuf,
        name: OsString,
        is_hidden: bool,
        message: impl Into<String>,
    ) -> Self {
        let filesystem_metadata = OnceCell::new();
        filesystem_metadata
            .set(Err(DirectoryMetadataUnavailable::new(message)))
            .expect("new filesystem metadata cell must be empty");
        Self {
            inner: Arc::new(EntryRecord::new(
                path,
                name,
                FileKind::Other,
                is_hidden,
                filesystem_metadata,
                OnceCell::new(),
            )),
        }
    }

    // 增量更新入口：从 std::fs::Metadata 构造，filesystem cell 预填完整，
    // display_entry() 无需再发起 demand。
    /// 增量更新入口的公开构造：测试与跨 crate 应用方需要直接构造带完整元数据的条目。
    pub fn with_complete_filesystem_metadata(
        path: PathBuf,
        name: OsString,
        kind: FileKind,
        is_hidden: bool,
        metadata: &std::fs::Metadata,
    ) -> Self {
        let filesystem_metadata = OnceCell::new();
        filesystem_metadata
            .set(Ok(filesystem_metadata_of(&path, metadata)))
            .expect("new filesystem metadata cell must be empty");
        Self {
            inner: Arc::new(EntryRecord::new(
                path,
                name,
                kind,
                is_hidden,
                filesystem_metadata,
                OnceCell::new(),
            )),
        }
    }

    /// 归档虚拟条目专用构造：元数据来自归档头而非文件系统，边界处
    /// 预填 Complete，让后续 demand（stat / NSS）自然短路。包内条目
    /// 恒为只读，owner/group 无文件系统语义。
    pub(crate) fn with_archive_member_metadata(
        path: PathBuf,
        name: OsString,
        kind: FileKind,
        is_hidden: bool,
        len: u64,
        modified: Option<SystemTime>,
    ) -> Self {
        let filesystem_metadata = OnceCell::new();
        filesystem_metadata
            .set(Ok(DirectoryFilesystemMetadata {
                len,
                modified,
                accessed: None,
                created: None,
                changed: None,
                readonly: true,
                permissions_mode: None,
                user_id: None,
                group_id: None,
                link_target: None,
            }))
            .expect("new filesystem metadata cell must be empty");
        let identity_names = OnceCell::new();
        identity_names
            .set(Ok(DirectoryIdentityNames {
                owner_name: None,
                group_name: None,
            }))
            .expect("new identity names cell must be empty");
        let record = EntryRecord::new(
            path,
            name,
            kind,
            is_hidden,
            filesystem_metadata,
            identity_names,
        );
        // 包里的条目没有扩展属性可读。
        record
            .attributes
            .set(None)
            .expect("new attributes cell must be empty");
        Self {
            inner: Arc::new(record),
        }
    }

    /// rename 不改变文件元数据：已填写的 metadata/identity cells 照用，
    /// 仅替换 path/name。未填写的 cell 克隆后仍是待解析状态。新名字写没写在那边的 `.hidden` 里
    /// 要读盘才知道，这里只看点开头，监视器随后报来的条目会说准。
    pub fn renamed_to(&self, path: PathBuf, name: OsString) -> Self {
        let is_hidden = is_dot_name(&name);
        Self {
            inner: Arc::new(self.inner.renamed_to(path, name, is_hidden)),
        }
    }

    pub(crate) fn record(&self) -> &Arc<EntryRecord> {
        &self.inner
    }

    pub fn path(&self) -> &Path {
        self.inner.path()
    }

    pub fn name(&self) -> &OsStr {
        self.inner.name()
    }

    pub fn kind(&self) -> FileKind {
        self.inner.kind
    }

    pub fn is_hidden(&self) -> bool {
        self.inner.is_hidden
    }

    pub fn filesystem_metadata(&self) -> DirectoryMetadataState<'_, DirectoryFilesystemMetadata> {
        self.inner.filesystem_metadata()
    }

    pub fn identity_names(&self) -> DirectoryMetadataState<'_, DirectoryIdentityNames> {
        self.inner.identity_names()
    }

    /// 磁盘上这个路径现在是什么（监视器报来的变化、放到书架上的）。阻塞。顺带读扩展属性：带标签的文件被编辑
    /// 后，换上的新条目一进列表就有标签，圆点不会先消失再出现；改了样式的文件夹马上换样子。
    /// `hidden_names` 是它所在文件夹的。
    pub fn read(path: &Path, hidden_names: &HiddenNames) -> std::io::Result<Self> {
        let metadata = std::fs::symlink_metadata(path)?;
        let name = path.file_name().unwrap_or(path.as_os_str()).to_os_string();
        let is_hidden = hidden_names.includes(&name);
        let kind = FileKind::of(metadata.file_type());
        let entry = Self::with_complete_filesystem_metadata(
            path.to_path_buf(),
            name,
            kind,
            is_hidden,
            &metadata,
        );
        entry.inner.read_attributes();
        Ok(entry)
    }

    /// 界面用的条目：指向同一份记录，之后补上的文件信息两边都看得到。
    pub fn display_entry(&self) -> DirectoryEntry {
        DirectoryEntry::from_record(Arc::clone(&self.inner))
    }

    /// 文件信息和属主都齐了才算完整（旧的一次扫完接口只要完整的条目）。
    pub(crate) fn complete_entry(&self) -> Option<DirectoryEntry> {
        let complete = matches!(
            self.filesystem_metadata(),
            DirectoryMetadataState::Complete(_)
        ) && matches!(self.identity_names(), DirectoryMetadataState::Complete(_));
        complete.then(|| self.display_entry())
    }
}

pub async fn resolve_directory_metadata(
    resolver: DirectoryMetadataResolver,
    request: DirectoryMetadataRequest,
    cancellation: CancellationToken,
) -> Result<DirectoryMetadataResolution, FileError> {
    if cancellation.is_cancelled() {
        return Err(FileError::Cancelled);
    }
    let DirectoryMetadataRequest {
        request_generation,
        requirement,
        targets,
    } = request;
    let requested_targets = targets.len();
    let mut targets = targets
        .iter()
        .map(|entry| Arc::clone(entry.record()))
        .collect::<Vec<_>>();
    targets.sort_unstable_by_key(Arc::as_ptr);
    targets.dedup_by(|left, right| Arc::ptr_eq(left, right));
    let counters = Arc::new(DirectoryMetadataCounters::default());
    let warnings = match requirement {
        DirectoryMetadataRequirement::Filesystem => {
            resolver
                .resolve_filesystem_metadata_in_bulk(&targets, &cancellation, &counters)
                .await?
        }
        DirectoryMetadataRequirement::IdentityNames => {
            resolver
                .resolve_identity_names(&targets, &cancellation, Arc::clone(&counters))
                .await?
        }
    };
    Ok(DirectoryMetadataResolution {
        request_generation,
        requirement,
        requested_targets,
        resolved_targets: targets.len(),
        warnings,
        filesystem_calls: counters.filesystem_calls.load(Ordering::Relaxed),
        user_name_lookups: counters.user_name_lookups.load(Ordering::Relaxed),
        group_name_lookups: counters.group_name_lookups.load(Ordering::Relaxed),
        identity_worker_runs: counters.identity_worker_runs.load(Ordering::Relaxed),
    })
}

/// 一批里每个线程至少分这么多条：少于它不值得开线程（可见的几十行就在一个线程里做完）。
const FILESYSTEM_ENTRIES_PER_WORKER: usize = 2048;

impl DirectoryMetadataResolver {
    /// 一批条目的文件信息在阻塞线程里一口气补完，条目多时按核数分块并行。原来每条各走一次异步
    /// 文件调用（每次都要换一次线程），10 万个条目光是来回调度就比 stat 本身贵；状态栏总大小
    /// 要补全目录，这条路径必须便宜。已经补上或正在由别的请求补的条目跳过。
    /// 补上还没有的文件信息。返回这一次读失败的警告：格子只写一次，读不到的条目之后每个请求都会
    /// 带上它，按格子状态报会让同一个失败每次请求都弹一遍（列表在变时一秒几十次，2026-12-04 日志
    /// 里 13 秒 539 条）。读的时候文件已经不在了不算：列出和读之间被删是常事，监视器随后会把它拿掉。
    async fn resolve_filesystem_metadata_in_bulk(
        &self,
        targets: &[Arc<EntryRecord>],
        cancellation: &CancellationToken,
        counters: &Arc<DirectoryMetadataCounters>,
    ) -> Result<Vec<ScanWarning>, FileError> {
        let pending = targets
            .iter()
            .filter(|record| !record.filesystem_metadata.initialized())
            .cloned()
            .collect::<Vec<_>>();
        if pending.is_empty() {
            return Ok(Vec::new());
        }
        let worker_cancellation = cancellation.clone();
        let counters = Arc::clone(counters);
        let warnings = tokio::task::spawn_blocking(move || {
            let workers = std::thread::available_parallelism()
                .map(std::num::NonZeroUsize::get)
                .unwrap_or(1)
                .min(pending.len().div_ceil(FILESYSTEM_ENTRIES_PER_WORKER))
                .max(1);
            let chunk = pending.len().div_ceil(workers);
            std::thread::scope(|scope| {
                let workers = pending
                    .chunks(chunk)
                    .map(|entries| {
                        let (cancellation, counters) = (&worker_cancellation, &counters);
                        scope.spawn(move || {
                            let mut warnings = Vec::new();
                            for entry in entries {
                                if cancellation.is_cancelled() {
                                    break;
                                }
                                counters.filesystem_calls.fetch_add(1, Ordering::Relaxed);
                                let read = read_filesystem_metadata(entry.path());
                                let warning = read
                                    .as_ref()
                                    .err()
                                    .filter(|error| error.kind() != std::io::ErrorKind::NotFound)
                                    .map(|error| ScanWarning {
                                        path: entry.path().to_path_buf(),
                                        message: error.to_string(),
                                    });
                                let read = read.map_err(|error| {
                                    DirectoryMetadataUnavailable::new(error.to_string())
                                });
                                // 别的请求正在补这一条时 set 失败，留给它（警告也归它报）。
                                if entry.filesystem_metadata.set(read).is_ok() {
                                    warnings.extend(warning);
                                }
                            }
                            warnings
                        })
                    })
                    .collect::<Vec<_>>();
                workers
                    .into_iter()
                    .flat_map(|worker| worker.join().unwrap_or_default())
                    .collect::<Vec<_>>()
            })
        })
        .await
        .map_err(|error| FileError::InvalidInput {
            path: self.path.clone(),
            message: format!("directory metadata worker failed: {error}"),
        })?;
        if cancellation.is_cancelled() {
            return Err(FileError::Cancelled);
        }
        Ok(warnings)
    }

    async fn resolve_identity_names(
        &self,
        targets: &[Arc<EntryRecord>],
        cancellation: &CancellationToken,
        counters: Arc<DirectoryMetadataCounters>,
    ) -> Result<Vec<ScanWarning>, FileError> {
        let warnings = self
            .resolve_filesystem_metadata_in_bulk(targets, cancellation, &counters)
            .await?;

        let mut user_ids = BTreeSet::new();
        let mut group_ids = BTreeSet::new();
        for entry in targets {
            if !matches!(entry.identity_names(), DirectoryMetadataState::Pending) {
                continue;
            }
            match entry.filesystem_metadata() {
                DirectoryMetadataState::Complete(metadata) => {
                    user_ids.extend(metadata.user_id);
                    group_ids.extend(metadata.group_id);
                }
                DirectoryMetadataState::Unavailable(unavailable) => {
                    let _ = entry
                        .identity_names
                        .set(Err(DirectoryMetadataUnavailable::new(
                            unavailable.message().to_owned(),
                        )));
                }
                DirectoryMetadataState::Pending => {
                    return Err(FileError::InvalidInput {
                        path: entry.path().to_path_buf(),
                        message: "filesystem metadata stayed pending after resolution".to_owned(),
                    })
                }
            }
        }
        user_ids.retain(|user_id| {
            !self
                .user_names
                .lock()
                .expect("user-name cache lock")
                .contains_key(user_id)
        });
        group_ids.retain(|group_id| {
            !self
                .group_names
                .lock()
                .expect("group-name cache lock")
                .contains_key(group_id)
        });
        if !user_ids.is_empty() || !group_ids.is_empty() {
            let resolver = self.clone();
            let worker_counters = Arc::clone(&counters);
            tokio::task::spawn_blocking(move || {
                worker_counters
                    .identity_worker_runs
                    .fetch_add(1, Ordering::Relaxed);
                for user_id in user_ids {
                    resolver.cached_user_name(user_id, &worker_counters);
                }
                for group_id in group_ids {
                    resolver.cached_group_name(group_id, &worker_counters);
                }
            })
            .await
            .map_err(|source| FileError::InvalidInput {
                path: self.path.clone(),
                message: format!("identity-name worker failed: {source}"),
            })?;
        }
        if cancellation.is_cancelled() {
            return Err(FileError::Cancelled);
        }
        for entry in targets {
            if !matches!(entry.identity_names(), DirectoryMetadataState::Pending) {
                continue;
            }
            let DirectoryMetadataState::Complete(metadata) = entry.filesystem_metadata() else {
                continue;
            };
            let _ = entry
                .identity_names
                .set(Ok(self.identity_names_from_cache(metadata)));
        }
        Ok(warnings)
    }

    fn identity_names_from_cache(
        &self,
        metadata: &DirectoryFilesystemMetadata,
    ) -> DirectoryIdentityNames {
        DirectoryIdentityNames {
            owner_name: metadata.user_id.map(|user_id| {
                self.user_names
                    .lock()
                    .expect("user-name cache lock")
                    .get(&user_id)
                    .expect("prefetched user name")
                    .clone()
            }),
            group_name: metadata.group_id.map(|group_id| {
                self.group_names
                    .lock()
                    .expect("group-name cache lock")
                    .get(&group_id)
                    .expect("prefetched group name")
                    .clone()
            }),
        }
    }

    fn cached_user_name(&self, user_id: u32, counters: &DirectoryMetadataCounters) -> String {
        let mut names = self.user_names.lock().expect("user-name cache lock");
        if let Some(name) = names.get(&user_id) {
            return name.clone();
        }
        counters.user_name_lookups.fetch_add(1, Ordering::Relaxed);
        let name = user_name(user_id);
        names.insert(user_id, name.clone());
        name
    }

    fn cached_group_name(&self, group_id: u32, counters: &DirectoryMetadataCounters) -> String {
        let mut names = self.group_names.lock().expect("group-name cache lock");
        if let Some(name) = names.get(&group_id) {
            return name.clone();
        }
        counters.group_name_lookups.fetch_add(1, Ordering::Relaxed);
        let name = group_name(group_id);
        names.insert(group_id, name.clone());
        name
    }
}

/// 一批条目的所有者、组叫什么，各查一次：查一次要读一遍账号文件，连着公司账号的还要问服务器。
#[derive(Default)]
pub(crate) struct AccountNames {
    users: HashMap<u32, String>,
    groups: HashMap<u32, String>,
}

impl AccountNames {
    fn of(&mut self, metadata: &DirectoryFilesystemMetadata) -> DirectoryIdentityNames {
        let user = |id| (self.users.entry(id).or_insert_with(|| user_name(id))).clone();
        let group = |id| (self.groups.entry(id).or_insert_with(|| group_name(id))).clone();
        DirectoryIdentityNames {
            owner_name: metadata.user_id.map(user),
            group_name: metadata.group_id.map(group),
        }
    }
}

pub(crate) fn complete_entry_from_metadata(
    path: PathBuf,
    name: OsString,
    is_hidden: bool,
    metadata: &std::fs::Metadata,
    account_names: &mut AccountNames,
) -> DirectoryEntry {
    let kind = FileKind::of(metadata.file_type());
    let filesystem_metadata = filesystem_metadata_of(&path, metadata);
    let identity_names = account_names.of(&filesystem_metadata);
    DirectoryEntry::from_record(Arc::new(EntryRecord::new(
        path,
        name,
        kind,
        is_hidden,
        OnceCell::new_with(Some(Ok(filesystem_metadata))),
        OnceCell::new_with(Some(Ok(identity_names))),
    )))
}

/// 一个条目的文件信息（见 [`filesystem_metadata_of`]）。
pub(crate) fn read_filesystem_metadata(
    path: &Path,
) -> std::io::Result<DirectoryFilesystemMetadata> {
    let metadata = std::fs::symlink_metadata(path)?;
    Ok(filesystem_metadata_of(path, &metadata))
}

/// `metadata` 是 `path` 链接本身的（`lstat`，不跟随）；是链接就再跟过去 `stat` 一次，记下指向什么。
/// 补信息、监视器、回收站、显示时补链接都经这里，几条路得到的一样；列目录不经这里（不碰链接目标）。
fn filesystem_metadata_of(
    path: &Path,
    metadata: &std::fs::Metadata,
) -> DirectoryFilesystemMetadata {
    DirectoryFilesystemMetadata {
        len: metadata.len(),
        modified: metadata.modified().ok(),
        accessed: metadata.accessed().ok(),
        created: metadata.created().ok(),
        changed: status_changed(metadata),
        readonly: metadata.permissions().readonly(),
        permissions_mode: permissions_mode(metadata),
        user_id: user_id(metadata),
        group_id: group_id(metadata),
        link_target: metadata
            .file_type()
            .is_symlink()
            .then(|| link_target(path))
            .flatten(),
    }
}

fn link_target(path: &Path) -> Option<LinkTarget> {
    match std::fs::metadata(path) {
        Ok(target) if target.is_dir() => Some(LinkTarget::Directory),
        Ok(target) if target.is_file() => Some(LinkTarget::File),
        Ok(_) => Some(LinkTarget::Other),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(LinkTarget::Missing),
        // 没权限、绕成圈：只知道它是个链接，不算坏（指向的东西可能还在）。
        Err(_) => None,
    }
}

/// 标准库只给修改、访问、创建三个时间，ctime 要从 stat 的秒和纳秒拼。
pub fn status_changed(metadata: &std::fs::Metadata) -> Option<SystemTime> {
    let seconds = std::time::Duration::from_secs(metadata.ctime().unsigned_abs());
    let whole_seconds = if metadata.ctime() >= 0 {
        SystemTime::UNIX_EPOCH.checked_add(seconds)
    } else {
        SystemTime::UNIX_EPOCH.checked_sub(seconds)
    }?;
    let nanoseconds = u64::try_from(metadata.ctime_nsec()).ok()?;
    whole_seconds.checked_add(std::time::Duration::from_nanos(nanoseconds))
}

fn permissions_mode(metadata: &std::fs::Metadata) -> Option<u32> {
    Some(metadata.mode() & 0o7777)
}

fn user_id(metadata: &std::fs::Metadata) -> Option<u32> {
    Some(metadata.uid())
}

fn group_id(metadata: &std::fs::Metadata) -> Option<u32> {
    Some(metadata.gid())
}

/// 用户名；查不到（没有这个用户）就是数字。列表的所有者列和属性窗口同一份。
pub fn user_name(user_id: u32) -> String {
    crate::scan::lookup_unix_user_name(user_id)
}

/// 组名；查不到就是数字。
pub fn group_name(group_id: u32) -> String {
    crate::scan::lookup_unix_group_name(group_id)
}

pub(crate) fn metadata_state<T>(
    cell: &OnceCell<Result<T, DirectoryMetadataUnavailable>>,
) -> DirectoryMetadataState<'_, T> {
    match cell.get() {
        None => DirectoryMetadataState::Pending,
        Some(Ok(metadata)) => DirectoryMetadataState::Complete(metadata),
        Some(Err(unavailable)) => DirectoryMetadataState::Unavailable(unavailable),
    }
}
