use std::fs::{File, OpenOptions};
use std::future::Future;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::UnixListener as StdUnixListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use file_search::{read_service_request, write_service_event};
use tokio::io::AsyncRead;
use tokio::net::UnixListener;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;

use crate::database::SearchDatabase;
use crate::error::{SearchError, SearchResult};
use crate::model::{
    BusiestDirectories, IndexStatus, IndexedQueryAvailability, SearchPathConfigurationStatus,
    SearchProviderFailure, SearchQuery, SearchServicePhase, SearchServiceRequest,
    SearchServiceStatus,
};
use crate::query_state::QueryState;
use crate::recent_files::RecentFiles;
use crate::writer::KnownTags;
use crate::{SearchPathPreferences, VersionedSearchPathPreferences};

const MAX_ACTIVE_CLIENTS: usize = 8;
/// 订阅已知标签的连接另算：每个 Bennu 进程一条，空着时只是一个等通知的任务。满了就关掉新来的，
/// 客户端过一会儿重连。
const MAX_TAG_WATCHERS: usize = 64;
const CLIENT_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_QUERY_TERMS_BYTES: usize = 4_096;
const MAX_QUERY_PATH_BYTES: usize = 4_096;
const MAX_QUERY_MIME_BYTES: usize = 255;
const MAX_QUERY_ENTRY_TYPE_RULES: usize = 32;
const MAX_QUERY_OFFSET: usize = 1_000_000;

#[path = "protocol_client_session.rs"]
mod client_session;

use client_session::{handle_client, ClientSessionEnd};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SocketIdentity {
    device: u64,
    inode: u64,
}

impl SocketIdentity {
    fn from_metadata(metadata: &std::fs::Metadata) -> Self {
        Self {
            device: metadata.dev(),
            inode: metadata.ino(),
        }
    }
}

/// 同时持有进程锁、listener 和路径身份，确保只有真实 owner 能删除 socket。
pub struct BoundSearchSocket {
    listener: Option<StdUnixListener>,
    socket_path: PathBuf,
    socket_identity: SocketIdentity,
    _instance_lock: File,
}

impl BoundSearchSocket {
    pub fn bind(socket_path: PathBuf) -> SearchResult<Self> {
        if let Some(parent) = socket_path.parent() {
            std::fs::create_dir_all(parent).map_err(|source| SearchError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }

        let instance_lock = acquire_socket_lock(&socket_path)?;
        reclaim_stale_socket(&socket_path)?;
        let listener = StdUnixListener::bind(&socket_path).map_err(|source| SearchError::Io {
            path: socket_path.clone(),
            source,
        })?;
        let metadata = match (|| -> SearchResult<std::fs::Metadata> {
            std::fs::set_permissions(&socket_path, std::fs::Permissions::from_mode(0o600))
                .map_err(|source| SearchError::Io {
                    path: socket_path.clone(),
                    source,
                })?;
            std::fs::symlink_metadata(&socket_path).map_err(|source| SearchError::Io {
                path: socket_path.clone(),
                source,
            })
        })() {
            Ok(metadata) => metadata,
            Err(error) => {
                drop(listener);
                let _ = std::fs::remove_file(&socket_path);
                return Err(error);
            }
        };

        Ok(Self {
            listener: Some(listener),
            socket_path,
            socket_identity: SocketIdentity::from_metadata(&metadata),
            _instance_lock: instance_lock,
        })
    }

    pub fn path(&self) -> &Path {
        &self.socket_path
    }

    fn take_tokio_listener(&mut self) -> SearchResult<UnixListener> {
        let listener = self.listener.take().expect("bound listener already taken");
        listener
            .set_nonblocking(true)
            .map_err(|source| SearchError::Io {
                path: self.socket_path.clone(),
                source,
            })?;
        UnixListener::from_std(listener).map_err(|source| SearchError::Io {
            path: self.socket_path.clone(),
            source,
        })
    }

    fn remove_owned_socket(&self) -> SearchResult<()> {
        let metadata = match std::fs::symlink_metadata(&self.socket_path) {
            Ok(metadata) => metadata,
            Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(source) => {
                return Err(SearchError::Io {
                    path: self.socket_path.clone(),
                    source,
                });
            }
        };
        if SocketIdentity::from_metadata(&metadata) != self.socket_identity {
            return Ok(());
        }
        std::fs::remove_file(&self.socket_path).map_err(|source| SearchError::Io {
            path: self.socket_path.clone(),
            source,
        })
    }
}

impl Drop for BoundSearchSocket {
    fn drop(&mut self) {
        let _ = self.remove_owned_socket();
    }
}

fn acquire_socket_lock(socket_path: &Path) -> SearchResult<File> {
    let lock_path = socket_path.with_extension("lock");
    let lock_file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW)
        .open(&lock_path)
        .map_err(|source| SearchError::Io {
            path: lock_path.clone(),
            source,
        })?;
    lock_file
        .set_permissions(std::fs::Permissions::from_mode(0o600))
        .map_err(|source| SearchError::Io {
            path: lock_path.clone(),
            source,
        })?;

    // advisory lock 会在进程异常退出时由内核释放，不会留下无法回收的逻辑 owner。
    let lock_status = unsafe { libc::flock(lock_file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if lock_status == 0 {
        return Ok(lock_file);
    }
    let source = io::Error::last_os_error();
    if source.kind() == io::ErrorKind::WouldBlock {
        return Err(SearchError::SocketAlreadyOwned {
            path: socket_path.to_path_buf(),
        });
    }
    Err(SearchError::Io {
        path: lock_path,
        source,
    })
}

fn reclaim_stale_socket(socket_path: &Path) -> SearchResult<()> {
    let stale_metadata = match std::fs::symlink_metadata(socket_path) {
        Ok(metadata) => metadata,
        Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(source) => {
            return Err(SearchError::Io {
                path: socket_path.to_path_buf(),
                source,
            });
        }
    };
    if !stale_metadata.file_type().is_socket() {
        return Err(SearchError::Io {
            path: socket_path.to_path_buf(),
            source: io::Error::new(
                io::ErrorKind::AlreadyExists,
                "search socket path is not a Unix socket",
            ),
        });
    }

    match std::os::unix::net::UnixStream::connect(socket_path) {
        Ok(_) => {
            return Err(SearchError::SocketAlreadyOwned {
                path: socket_path.to_path_buf(),
            });
        }
        Err(source)
            if matches!(
                source.kind(),
                io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound
            ) => {}
        Err(source) => {
            return Err(SearchError::Io {
                path: socket_path.to_path_buf(),
                source,
            });
        }
    }

    // connect 与 unlink 之间再次核对身份，避免删除刚替换到同一路径的新 peer。
    let current_metadata = match std::fs::symlink_metadata(socket_path) {
        Ok(metadata) => metadata,
        Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(source) => {
            return Err(SearchError::Io {
                path: socket_path.to_path_buf(),
                source,
            });
        }
    };
    if SocketIdentity::from_metadata(&current_metadata)
        != SocketIdentity::from_metadata(&stale_metadata)
    {
        return Err(SearchError::SocketAlreadyOwned {
            path: socket_path.to_path_buf(),
        });
    }
    std::fs::remove_file(socket_path).map_err(|source| SearchError::Io {
        path: socket_path.to_path_buf(),
        source,
    })
}

pub trait SearchSocketService: Send + Sync + 'static {
    fn status(&self) -> SearchServiceStatus;

    fn open_query_reader(&self) -> Result<SearchDatabase, SearchProviderFailure>;

    /// 目录范围的查询能不能由索引回答（见 `SearchIndexConfig::indexes_directory`）。答不了的回
    /// `ScopeNotIndexed`，客户端改去当场遍历。没有搜索位置配置的服务（测试替身）库里有什么都算数。
    fn indexes_directory(&self, _directory: &Path) -> bool {
        true
    }

    /// 已知标签的订阅；索引还没打开时没有，客户端过一会儿重连。
    fn known_tags(&self) -> Option<tokio::sync::watch::Receiver<KnownTags>> {
        None
    }

    /// 客户端刚改了这些路径：不等监听的静默和退避，马上排进维护（见
    /// `SearchServiceRequest::PathsChanged`）。维护没在跑时不用管，下次启动的全量检查会看到。
    fn observe_changed_paths(&self, _paths: Vec<PathBuf>) {}

    /// 服务这次启动以来变化最多的文件夹（见 `SearchServiceRequest::BusiestDirectories`）。
    /// 没有维护核心时（索引还没打开、测试替身）什么都没记。
    fn busiest_directories(&self) -> BusiestDirectories {
        nothing_counted_yet()
    }

    fn path_configuration(
        &self,
    ) -> Result<
        (
            VersionedSearchPathPreferences,
            SearchPathConfigurationStatus,
        ),
        SearchProviderFailure,
    > {
        Err(SearchProviderFailure::Unavailable {
            message: "search path configuration is unavailable".to_owned(),
        })
    }

    fn configure_path_preferences(
        &self,
        _expected_revision: u64,
        _preferences: SearchPathPreferences,
    ) -> Result<
        (
            VersionedSearchPathPreferences,
            SearchPathConfigurationStatus,
        ),
        SearchProviderFailure,
    > {
        Err(SearchProviderFailure::Unavailable {
            message: "search path configuration is unavailable".to_owned(),
        })
    }
}

#[derive(Clone)]
enum SearchServiceBackend {
    DirectDatabase {
        database_path: PathBuf,
        status: Arc<Mutex<IndexStatus>>,
    },
    Runtime(Arc<dyn SearchSocketService>),
}

pub async fn serve_search_socket(
    socket_path: PathBuf,
    database_path: PathBuf,
    status: IndexStatus,
) -> SearchResult<()> {
    serve_search_socket_with_status(
        socket_path,
        database_path,
        Arc::new(Mutex::new(status)),
        || async { Ok(()) },
    )
    .await
}

pub async fn serve_search_socket_with_status<ShutdownFuture, ShutdownHandler>(
    socket_path: PathBuf,
    database_path: PathBuf,
    status: Arc<Mutex<IndexStatus>>,
    on_shutdown: ShutdownHandler,
) -> SearchResult<()>
where
    ShutdownFuture: Future<Output = SearchResult<()>> + Send,
    ShutdownHandler: FnOnce() -> ShutdownFuture + Send,
{
    let bound_socket = BoundSearchSocket::bind(socket_path)?;
    serve_search_socket_with_backend(
        bound_socket,
        SearchServiceBackend::DirectDatabase {
            database_path,
            status,
        },
        QueryState::default(),
        on_shutdown,
    )
    .await
}

/// `recently_used_file` 是系统最近使用列表（`$XDG_DATA_HOME/recently-used.xbel`），
/// 搜索排序拿它给最近打开过的文件加分；文件不存在时不加分。
pub async fn serve_bound_search_socket<ShutdownFuture, ShutdownHandler>(
    bound_socket: BoundSearchSocket,
    service: Arc<dyn SearchSocketService>,
    recently_used_file: PathBuf,
    on_shutdown: ShutdownHandler,
) -> SearchResult<()>
where
    ShutdownFuture: Future<Output = SearchResult<()>> + Send,
    ShutdownHandler: FnOnce() -> ShutdownFuture + Send,
{
    serve_search_socket_with_backend(
        bound_socket,
        SearchServiceBackend::Runtime(service),
        QueryState {
            recent_files: RecentFiles::at(recently_used_file),
            ..QueryState::default()
        },
        on_shutdown,
    )
    .await
}

async fn serve_search_socket_with_backend<ShutdownFuture, ShutdownHandler>(
    mut bound_socket: BoundSearchSocket,
    backend: SearchServiceBackend,
    query_state: QueryState,
    on_shutdown: ShutdownHandler,
) -> SearchResult<()>
where
    ShutdownFuture: Future<Output = SearchResult<()>> + Send,
    ShutdownHandler: FnOnce() -> ShutdownFuture + Send,
{
    let listener = bound_socket.take_tokio_listener()?;
    let query_state = Arc::new(query_state);
    let result_snapshot_release =
        tokio::spawn(Arc::clone(&query_state.result_snapshots).release_idle_snapshots());
    let (shutdown_requested_sender, mut shutdown_requested_receiver) = watch::channel(false);
    let (shutdown_finished_sender, _) = watch::channel(false);
    let (client_ready_sender, mut client_ready_receiver) = mpsc::unbounded_channel();
    let mut client_tasks = JoinSet::new();
    let mut tag_watchers = JoinSet::new();

    let accept_outcome = loop {
        tokio::select! {
            biased;
            changed = shutdown_requested_receiver.changed() => {
                if changed.is_err() || *shutdown_requested_receiver.borrow_and_update() {
                    break Ok(());
                }
            }
            accepted = listener.accept(), if client_tasks.len() < MAX_ACTIVE_CLIENTS => {
                let (stream, _) = match accepted {
                    Ok(accepted) => accepted,
                    Err(source) => {
                        break Err(SearchError::Io {
                            path: bound_socket.socket_path.clone(),
                            source,
                        });
                    }
                };
                client_tasks.spawn(handle_client(
                    stream,
                    backend.clone(),
                    Arc::clone(&query_state),
                    shutdown_requested_sender.clone(),
                    shutdown_requested_sender.subscribe(),
                    shutdown_finished_sender.subscribe(),
                    client_ready_sender.clone(),
                ));
            }
            joined = client_tasks.join_next(), if !client_tasks.is_empty() => {
                // 单个客户端出错只结束它自己的会话，服务继续。客户端中途断开
                // 也会走到会话错误，所以只记 debug；任务 panic 是本服务的缺陷。
                match joined {
                    Some(Ok(Err(error))) => tracing::debug!(
                        target: "file_search::protocol",
                        event = "client_session_failed",
                        error = %crate::logging::bounded_search_log_detail(&error.to_string()),
                        "search client session ended with an error"
                    ),
                    Some(Err(error)) => tracing::error!(
                        target: "file_search::protocol",
                        event = "client_task_panicked",
                        error = %error,
                        "search client task panicked"
                    ),
                    Some(Ok(Ok(ClientSessionEnd::TagWatch(watch)))) => {
                        if tag_watchers.len() < MAX_TAG_WATCHERS {
                            tag_watchers.spawn(watch.serve());
                        }
                    }
                    Some(Ok(Ok(ClientSessionEnd::Closed))) | None => {}
                }
                let _ = client_ready_receiver.recv().await;
            }
            // 结束了的订阅只要收走；断开是常事，不记。
            _ = tag_watchers.join_next(), if !tag_watchers.is_empty() => {}
        };
    };

    shutdown_requested_sender.send_replace(true);
    drop(listener);
    result_snapshot_release.abort();
    tag_watchers.abort_all();
    for _ in 0..client_tasks.len() {
        let _ = client_ready_receiver.recv().await;
    }
    let shutdown_outcome = on_shutdown().await;
    let socket_cleanup_outcome = bound_socket.remove_owned_socket();
    shutdown_finished_sender.send_replace(true);
    while client_tasks.join_next().await.is_some() {}

    accept_outcome?;
    shutdown_outcome?;
    socket_cleanup_outcome
}

fn validate_wire_query(query: &SearchQuery) -> Result<(), String> {
    if query.terms.len() > MAX_QUERY_TERMS_BYTES {
        return Err(format!(
            "search terms exceed the {MAX_QUERY_TERMS_BYTES} byte limit"
        ));
    }
    if let crate::model::SearchScope::Directory(path) = &query.scope {
        if path.as_os_str().as_encoded_bytes().len() > MAX_QUERY_PATH_BYTES {
            return Err(format!(
                "search scope exceeds the {MAX_QUERY_PATH_BYTES} byte path limit"
            ));
        }
    }
    if query.filters.entry_type_rules.len() > MAX_QUERY_ENTRY_TYPE_RULES {
        return Err(format!(
            "search entry type filter exceeds the {MAX_QUERY_ENTRY_TYPE_RULES} rule limit"
        ));
    }
    for pattern in query
        .filters
        .entry_type_rules
        .iter()
        .filter_map(|rule| match rule {
            crate::model::SearchEntryTypeRule::Kind(_) => None,
            crate::model::SearchEntryTypeRule::Mime(pattern) => Some(pattern),
        })
    {
        let (value, permits_empty_subtype) = match pattern {
            crate::model::MimePattern::Exact(value)
            | crate::model::MimePattern::Inheriting(value) => (value.as_str(), false),
            crate::model::MimePattern::Prefix(value) => (value.as_str(), true),
        };
        if value.len() > MAX_QUERY_MIME_BYTES {
            return Err(format!(
                "search MIME filter exceeds the {MAX_QUERY_MIME_BYTES} byte limit"
            ));
        }
        if !is_valid_mime_pattern_value(value, permits_empty_subtype) {
            return Err("search MIME filter contains an invalid media type pattern".to_owned());
        }
    }
    if query.filters.extensions.len() > crate::model::MAX_QUERY_EXTENSIONS {
        return Err(format!(
            "search extension filter exceeds the {} extension limit",
            crate::model::MAX_QUERY_EXTENSIONS
        ));
    }
    if query
        .filters
        .extensions
        .iter()
        .any(|extension| !crate::model::extension_token_is_valid(extension))
    {
        return Err("search extension filter contains an invalid extension token".to_owned());
    }
    if !(1..=crate::model::MAX_QUERY_RESULTS).contains(&query.limit) {
        return Err(format!(
            "search result limit must be between 1 and {}",
            crate::model::MAX_QUERY_RESULTS
        ));
    }
    // 偏移翻页每页都要跳过前面的行，所以限住偏移；定格位置在查询时按定格长度检查。
    if matches!(
        query.cursor,
        Some(crate::model::SearchCursor::Offset { offset }) if offset > MAX_QUERY_OFFSET
    ) {
        return Err(format!(
            "search cursor exceeds the {MAX_QUERY_OFFSET} row offset limit"
        ));
    }
    for range in [
        query.filters.modified,
        query.filters.accessed,
        query.filters.created,
    ]
    .into_iter()
    .flatten()
    {
        if range.start_ms > range.end_ms {
            return Err("search time range starts after it ends".to_owned());
        }
    }
    Ok(())
}

fn is_valid_mime_pattern_value(value: &str, permits_empty_subtype: bool) -> bool {
    let Some((top_level, subtype)) = value.split_once('/') else {
        return false;
    };
    !top_level.is_empty()
        && (permits_empty_subtype || !subtype.is_empty())
        && !subtype.contains('/')
        && top_level.bytes().all(is_mime_name_byte)
        && subtype.bytes().all(is_mime_name_byte)
}

fn is_mime_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(
            byte,
            b'!' | b'#' | b'$' | b'&' | b'-' | b'^' | b'_' | b'.' | b'+'
        )
}

async fn read_service_request_before(
    reader: &mut (impl AsyncRead + Unpin),
    idle_timeout: Duration,
) -> SearchResult<Option<SearchServiceRequest>> {
    match tokio::time::timeout(idle_timeout, read_service_request(reader)).await {
        Ok(request) => request.map(Some),
        Err(_) => Ok(None),
    }
}

/// 还没开始记：从现在算起，一个都没有。
pub(crate) fn nothing_counted_yet() -> BusiestDirectories {
    BusiestDirectories {
        since_unix_seconds: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |now| now.as_secs()),
        directories: Vec::new(),
    }
}

fn service_status(backend: &SearchServiceBackend) -> SearchServiceStatus {
    match backend {
        SearchServiceBackend::DirectDatabase { status, .. } => {
            available_service_status(status.lock().expect("search status mutex poisoned").clone())
        }
        SearchServiceBackend::Runtime(service) => service.status(),
    }
}

fn available_service_status(index_status: IndexStatus) -> SearchServiceStatus {
    SearchServiceStatus {
        phase: SearchServicePhase::Ready,
        query_availability: IndexedQueryAvailability::Available,
        index_status: Some(index_status),
    }
}

fn search_provider_failure_from_error(error: SearchError) -> SearchProviderFailure {
    match error {
        SearchError::InvalidQuery(message) => SearchProviderFailure::InvalidQuery { message },
        SearchError::SearchFailed { failure, .. } => failure,
        error => SearchProviderFailure::Fatal {
            message: error.to_string(),
        },
    }
}

async fn wait_for_signal(receiver: &mut watch::Receiver<bool>) {
    loop {
        if *receiver.borrow_and_update() {
            return;
        }
        if receiver.changed().await.is_err() {
            return;
        }
    }
}

#[cfg(all(test, unix))]
#[path = "protocol_path_tests.rs"]
mod path_tests;

#[cfg(all(test, unix))]
#[path = "protocol_ranked_paging_tests.rs"]
mod ranked_paging_tests;

#[cfg(test)]
#[path = "protocol_tests.rs"]
mod tests;
