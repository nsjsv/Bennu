//! 二维码临时下载服务：一次性 token 鉴权、HTML 列表、单文件流、目录 zip 流式。
//!
//! 服务生命周期：全部条目下载完成 / 10 分钟无活动 / 句柄 drop 或显式 shutdown。

use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{Path as AxumPath, State};
use axum::http::{header, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use bennu_localization::format_file_size;
use file_core::EntryNameKind;
use futures_util::StreamExt;
use parking_lot::Mutex;
use rustix::fs::Access;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt, DuplexStream};
use tokio::sync::broadcast;
use tokio::task::JoinHandle;
use tokio_util::compat::FuturesAsyncWriteCompatExt;

use crate::error::LocalSendError;
use crate::phone_page::{self, Download};
use crate::receive::numbered_names;
use crate::send::mime_of;
use crate::send::prepare::{collect_directory, FoundFile};
use crate::QrEvent;

/// 无活动自动关停（R4：10 分钟）。
pub(crate) const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(600);
/// 进度/生命周期事件通道容量。
const EVENT_CAPACITY: usize = 64;
/// 传输中报进度的间隔；窗口用相邻两次的差算速度。
const PROGRESS_INTERVAL: Duration = Duration::from_secs(1);
/// zip 流的进程内缓冲窗口（duplex 管道，提供下载背压）。
const DUPLEX_BUFFER: usize = 64 * 1024;

/// 下载条目来源：单文件或目录（目录按 zip 流式打包，不落临时盘）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QrSource {
    File(PathBuf),
    Dir(PathBuf),
}

/// 一次性下载会话的条目。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrItem {
    pub display_name: String,
    pub source: QrSource,
}

/// 列表页/zip 用的元数据（启动时一次探测，请求路径零文件系统统计）。
struct ItemMeta {
    display_name: String,
    source: QrSource,
    size: ItemSize,
    /// 打包时叫什么（文件夹是里面各项的前缀）。
    entry_name: String,
    zip_name: String,
}

/// 目录里有读不了的子目录或条目时 `complete == false`，页面显示"≥ 大小"。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ItemSize {
    bytes: u64,
    complete: bool,
}

struct QrShared {
    computer_name: String,
    token: String,
    items: Vec<ItemMeta>,
    events: broadcast::Sender<QrEvent>,
    /// 全部响应累计发送字节。
    bytes_sent: AtomicU64,
    /// 进行中的响应数量（Progress.active 语义）。
    active: AtomicUsize,
    /// 已完整下载过的条目下标。
    downloaded: Mutex<HashSet<usize>>,
    last_activity: Mutex<Instant>,
    connected: AtomicBool,
    /// 响应开始/结束、条目下载完时唤醒监控任务；Notify 会留着许可，不丢通知。
    changed: tokio::sync::Notify,
}

impl QrShared {
    fn touch(&self) {
        *self.last_activity.lock() = Instant::now();
    }

    fn begin_response(&self) {
        self.touch();
        self.notify_connected();
        self.active.fetch_add(1, Ordering::Relaxed);
        self.changed.notify_one();
    }

    fn end_response(&self) {
        self.active.fetch_sub(1, Ordering::Relaxed);
        self.touch();
        self.changed.notify_one();
    }

    fn mark_downloaded(&self, indices: impl IntoIterator<Item = usize>) {
        self.downloaded.lock().extend(indices);
        self.changed.notify_one();
    }

    fn all_downloaded(&self) -> bool {
        let downloaded = self.downloaded.lock();
        !downloaded.is_empty() && downloaded.len() == self.items.len()
    }

    /// Connected 只发一次：首个扫码请求即建立连接。
    fn notify_connected(&self) {
        if !self.connected.swap(true, Ordering::Relaxed) {
            let _ = self.events.send(QrEvent::Connected);
        }
    }
}

/// 一次性下载服务句柄：`urls` 是各候选网卡地址的下载链接（二维码按
/// 用户选中的地址生成），`events` 驱动窗口进度。
pub struct QrDownloadHandle {
    urls: Vec<String>,
    events: broadcast::Receiver<QrEvent>,
    server: JoinHandle<()>,
    monitor: JoinHandle<()>,
    shutdown_tx: tokio::sync::watch::Sender<bool>,
}

impl QrDownloadHandle {
    /// 全部候选地址的下载链接（按私网优先排序，服务本体只有一个端口/token）。
    pub fn urls(&self) -> &[String] {
        &self.urls
    }

    pub fn events(&self) -> broadcast::Receiver<QrEvent> {
        self.events.resubscribe()
    }

    /// 显式关停（窗口关闭时调用）；Drop 同样关停。
    pub fn shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
        self.server.abort();
        self.monitor.abort();
    }
}

impl Drop for QrDownloadHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// LocalSend 契约入口：启动一次性下载服务（默认 10 分钟无活动关停）。
pub(crate) async fn start(
    computer_name: String,
    items: Vec<QrItem>,
) -> Result<QrDownloadHandle, LocalSendError> {
    start_with_idle_timeout(computer_name, items, DEFAULT_IDLE_TIMEOUT).await
}

/// 测试可注入空闲超时的启动变体。
pub(crate) async fn start_with_idle_timeout(
    computer_name: String,
    items: Vec<QrItem>,
    idle_timeout: Duration,
) -> Result<QrDownloadHandle, LocalSendError> {
    if items.is_empty() {
        return Err(LocalSendError::InvalidPath {
            path: PathBuf::new(),
        });
    }
    let mut metas = Vec::with_capacity(items.len());
    let mut entry_names = HashSet::new();
    for item in items {
        let size = source_size(&item.source).await?;
        // 从不同文件夹选来的可以同名：包里同名的话，手机解开时后一个盖掉前一个。
        let kind = match &item.source {
            QrSource::Dir(_) => EntryNameKind::Directory,
            QrSource::File(_) => EntryNameKind::File,
        };
        let entry_name = numbered_names(&item.display_name, kind)
            .find(|name| entry_names.insert(name.clone()))
            .ok_or_else(|| LocalSendError::InvalidPath {
                path: PathBuf::from(&item.display_name),
            })?;
        let zip_name = match &item.source {
            QrSource::Dir(dir) => {
                let name = dir
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("download")
                    .to_string();
                format!("{name}.zip")
            }
            QrSource::File(_) => "download.zip".to_string(),
        };
        metas.push(ItemMeta {
            display_name: item.display_name,
            source: item.source,
            size,
            entry_name,
            zip_name,
        });
    }

    // 监听随机端口；为每个局域网候选地址各生成一条链接（私网优先），
    // 二维码按用户点选的地址渲染，服务本体只有一份（随机端口 + token）。
    let listener = tokio::net::TcpListener::bind("0.0.0.0:0")
        .await
        .map_err(|source| LocalSendError::Io { path: None, source })?;
    let port = listener
        .local_addr()
        .map_err(|source| LocalSendError::Io { path: None, source })?
        .port();
    let lan_ips = crate::discovery::lan_candidates()?;
    if lan_ips.is_empty() {
        return Err(LocalSendError::NoLocalInterface(
            "no usable LAN address".to_owned(),
        ));
    }
    let token = crate::random_id();

    let (events_tx, events_rx) = broadcast::channel(EVENT_CAPACITY);
    let shared = Arc::new(QrShared {
        computer_name,
        token,
        items: metas,
        events: events_tx,
        bytes_sent: AtomicU64::new(0),
        active: AtomicUsize::new(0),
        downloaded: Mutex::new(HashSet::new()),
        last_activity: Mutex::new(Instant::now()),
        connected: AtomicBool::new(false),
        changed: tokio::sync::Notify::new(),
    });

    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let router = router(Arc::clone(&shared));
    let server = tokio::spawn(async move {
        // shutdown：立即停监听断连接；临时服务无需优雅排空。
        tokio::select! {
            _ = axum::serve(listener, router) => {}
            _ = shutdown_watch(shutdown_rx) => {}
        }
    });
    let monitor = tokio::spawn(run_monitor(
        Arc::clone(&shared),
        idle_timeout,
        shutdown_tx.clone(),
        server.abort_handle(),
    ));

    Ok(QrDownloadHandle {
        urls: lan_ips
            .into_iter()
            .map(|(_, ip)| format!("http://{ip}:{port}/{}", shared.token))
            .collect(),
        events: events_rx,
        server,
        monitor,
        shutdown_tx,
    })
}

async fn shutdown_watch(mut rx: tokio::sync::watch::Receiver<bool>) {
    while !*rx.borrow_and_update() {
        if rx.changed().await.is_err() {
            return;
        }
    }
}

/// 监控任务：全部下载完成 → 立刻 Finished；空闲到点 → TimedOut；两个终态都
/// 必须真正关停 HTTP 服务（R4：传完/超时后端口不再监听）。传输中每秒报一次
/// 进度，窗口据此算速度。
async fn run_monitor(
    shared: Arc<QrShared>,
    idle_timeout: Duration,
    shutdown_tx: tokio::sync::watch::Sender<bool>,
    server_abort: tokio::task::AbortHandle,
) {
    let mut reported = (0u64, false);
    loop {
        let progress = (
            shared.bytes_sent.load(Ordering::Relaxed),
            shared.active.load(Ordering::Relaxed) > 0,
        );
        if progress != reported {
            reported = progress;
            let _ = shared.events.send(QrEvent::Progress {
                bytes_sent: progress.0,
                active: progress.1,
            });
        }
        if shared.all_downloaded() {
            let _ = shared.events.send(QrEvent::Finished);
            stop_server(&shutdown_tx, &server_abort);
            return;
        }
        let changed = shared.changed.notified();
        if progress.1 {
            tokio::select! {
                _ = changed => {}
                _ = tokio::time::sleep(PROGRESS_INTERVAL) => {}
            }
            continue;
        }
        let idle_deadline = *shared.last_activity.lock() + idle_timeout;
        tokio::select! {
            _ = changed => {}
            _ = tokio::time::sleep_until(idle_deadline.into()) => {
                if shared.active.load(Ordering::Relaxed) == 0
                    && shared.last_activity.lock().elapsed() >= idle_timeout
                {
                    let _ = shared.events.send(QrEvent::TimedOut);
                    stop_server(&shutdown_tx, &server_abort);
                    return;
                }
            }
        }
    }
}

fn stop_server(
    shutdown_tx: &tokio::sync::watch::Sender<bool>,
    server_abort: &tokio::task::AbortHandle,
) {
    let _ = shutdown_tx.send(true);
    server_abort.abort();
}

async fn source_size(source: &QrSource) -> Result<ItemSize, LocalSendError> {
    match source {
        QrSource::File(path) => {
            let meta = tokio::fs::metadata(path)
                .await
                .map_err(|source| LocalSendError::Io {
                    path: Some(path.clone()),
                    source,
                })?;
            if !meta.is_file() {
                return Err(LocalSendError::InvalidPath { path: path.clone() });
            }
            Ok(ItemSize {
                bytes: meta.len(),
                complete: true,
            })
        }
        QrSource::Dir(path) => {
            let meta = tokio::fs::metadata(path)
                .await
                .map_err(|source| LocalSendError::Io {
                    path: Some(path.clone()),
                    source,
                })?;
            if !meta.is_dir() {
                return Err(LocalSendError::InvalidPath { path: path.clone() });
            }
            let directory = path.clone();
            tokio::task::spawn_blocking(move || dir_size(&directory))
                .await
                .expect("算大小不会崩")
        }
    }
}

/// 与主程序文件夹大小同一规则：目录本身读不了就报错；更深处读不了的跳过，并标明大小不完整。打包时跳过的
/// 也是这些（`collect_directory`）。
fn dir_size(dir: &Path) -> Result<ItemSize, LocalSendError> {
    std::fs::read_dir(dir).map_err(|source| LocalSendError::Io {
        path: Some(dir.to_path_buf()),
        source,
    })?;
    let contents = collect_directory(dir, "");
    let readable = |file: &FoundFile| rustix::fs::access(&file.path, Access::READ_OK).is_ok();
    Ok(ItemSize {
        bytes: contents.files.iter().map(|file| file.size).sum(),
        complete: contents.unreadable.is_empty() && contents.files.iter().all(readable),
    })
}

fn router(shared: Arc<QrShared>) -> Router {
    Router::new()
        .route("/{token}", get(index_page))
        .route("/{token}/file/{index}", get(serve_file))
        .route("/{token}/zip/{index}", get(serve_folder))
        .route("/{token}/zip", get(serve_everything))
        .with_state(shared)
}

/// token 是唯一鉴权：不匹配一律 404，不区分路径阶段。
fn check_token(shared: &QrShared, token: &str) -> bool {
    shared.token == token
}

async fn index_page(
    State(shared): State<Arc<QrShared>>,
    AxumPath(token): AxumPath<String>,
) -> Response {
    if !check_token(&shared, &token) {
        return StatusCode::NOT_FOUND.into_response();
    }
    shared.touch();
    shared.notify_connected();
    let downloads: Vec<Download> = shared
        .items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let size = format_file_size(item.size.bytes);
            Download {
                href: match item.source {
                    QrSource::File(_) => format!("/{token}/file/{index}"),
                    QrSource::Dir(_) => format!("/{token}/zip/{index}"),
                },
                name: item.display_name.clone(),
                size: match item.size.complete {
                    true => size,
                    false => format!("≥ {size}"),
                },
            }
        })
        .collect();
    let all = (downloads.len() > 1).then(|| format!("/{token}/zip"));
    Html(phone_page::download(
        &shared.computer_name,
        &downloads,
        all.as_deref(),
    ))
    .into_response()
}

async fn serve_file(
    State(shared): State<Arc<QrShared>>,
    AxumPath((token, index)): AxumPath<(String, usize)>,
) -> Response {
    if !check_token(&shared, &token) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(item) = shared.items.get(index) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let QrSource::File(path) = &item.source else {
        // 列表页对目录条目只提供 zip 链接；/file/{i} 指向目录时同样 404。
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(file) = tokio::fs::File::open(path).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(metadata) = file.metadata().await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let size = metadata.len();
    shared.begin_response();

    let reader = CountingReader {
        // 说好多大就给多大：传着又变长的不算，变短了下载会断掉，不会把半截当成下完。
        inner: file.take(size),
        shared: Arc::clone(&shared),
        index,
    };
    let body = Body::from_stream(tokio_util::io::ReaderStream::new(reader));
    let headers = [
        (
            header::CONTENT_DISPOSITION,
            content_disposition(&item.display_name),
        ),
        // 手机靠它显示下了多少、还剩多久。
        (header::CONTENT_LENGTH, size.into()),
        (
            header::CONTENT_TYPE,
            header::HeaderValue::from_static(mime_of(&item.display_name)),
        ),
    ];
    (headers, body).into_response()
}

/// 点了一个文件夹：只打包它。
async fn serve_folder(
    State(shared): State<Arc<QrShared>>,
    AxumPath((token, index)): AxumPath<(String, usize)>,
) -> Response {
    if !check_token(&shared, &token) || index >= shared.items.len() {
        return StatusCode::NOT_FOUND.into_response();
    }
    zip_response(shared, index..index + 1)
}

async fn serve_everything(
    State(shared): State<Arc<QrShared>>,
    AxumPath(token): AxumPath<String>,
) -> Response {
    if !check_token(&shared, &token) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let everything = 0..shared.items.len();
    zip_response(shared, everything)
}

/// 把这几样打成一个包发过去。
fn zip_response(shared: Arc<QrShared>, packed: Range<usize>) -> Response {
    shared.begin_response();
    let zip_name = match &shared.items[packed.clone()] {
        [only] => only.zip_name.clone(),
        _ => "download.zip".to_string(),
    };

    // zip 流式写进程内管道：async_zip 产出 → duplex → HTTP body，无临时文件。
    let (tx, rx) = tokio::io::duplex(DUPLEX_BUFFER);
    let zip_shared = Arc::clone(&shared);
    let written = tokio::spawn(async move {
        let mut tx = tx;
        let written = write_zip_stream(&mut tx, &zip_shared, packed.clone()).await;
        if written.is_ok() {
            // 完整写出 zip = 这几样已交付（duplex 背压保证消费完才算成功）。
            zip_shared.mark_downloaded(packed);
        }
        let _ = tx.shutdown().await;
        zip_shared.end_response();
        written
    });
    // 打到一半出错时让下载断掉：好好地结束的话，手机会把半个包当成下完了。
    let failure = futures_util::stream::once(async move {
        let written = written.await.map_err(std::io::Error::other).flatten();
        written.err().inspect(|error| {
            // 客户端中断（duplex 对端关闭）属正常下载取消，其余错误记日志。
            if error.kind() != std::io::ErrorKind::BrokenPipe {
                tracing::warn!(event = "localsend_qr_zip_failed", %error, "zip stream failed");
            }
        })
    })
    .filter_map(|failure| std::future::ready(failure.map(Err)));

    let body = Body::from_stream(tokio_util::io::ReaderStream::new(rx).chain(failure));
    let mut response = Response::new(body);
    response
        .headers_mut()
        .insert(header::CONTENT_DISPOSITION, content_disposition(&zip_name));
    response
}

/// 逐个文件边读边压，不落盘，也不把整个文件读进内存。
async fn write_zip_stream(
    sink: &mut DuplexStream,
    shared: &Arc<QrShared>,
    packed: Range<usize>,
) -> std::io::Result<()> {
    let mut writer = async_zip::tokio::write::ZipFileWriter::with_tokio(sink);
    for item in &shared.items[packed] {
        let files = match &item.source {
            QrSource::File(path) => vec![(item.entry_name.clone(), path.clone())],
            QrSource::Dir(directory) => {
                let (directory, prefix) = (directory.clone(), item.entry_name.clone());
                let contents =
                    tokio::task::spawn_blocking(move || collect_directory(&directory, &prefix))
                        .await
                        .map_err(std::io::Error::other)?;
                contents
                    .files
                    .into_iter()
                    .map(|file| (file.file_name, file.path))
                    .collect()
            }
        };
        for (name, path) in files {
            let mut file = match tokio::fs::File::open(&path).await {
                Ok(file) => file,
                // 文件夹里打不开的跳过，页面上的大小已经标了「≥」；单独选的那个文件打不开就是错。
                Err(error) if matches!(item.source, QrSource::Dir(_)) => {
                    tracing::warn!(
                        event = "localsend_qr_file_skipped",
                        path = %path.display(),
                        %error,
                        "a file in a shared folder could not be opened"
                    );
                    continue;
                }
                Err(error) => return Err(error),
            };
            let entry =
                async_zip::ZipEntryBuilder::new(name.into(), async_zip::Compression::Deflate);
            let mut entry = writer
                .write_entry_stream(entry)
                .await
                .map_err(std::io::Error::other)?
                .compat_write();
            let mut buffer = vec![0; DUPLEX_BUFFER];
            loop {
                let read = file.read(&mut buffer).await?;
                if read == 0 {
                    break;
                }
                entry.write_all(&buffer[..read]).await?;
                shared.bytes_sent.fetch_add(read as u64, Ordering::Relaxed);
                shared.touch();
            }
            entry
                .into_inner()
                .close()
                .await
                .map_err(std::io::Error::other)?;
        }
    }
    writer.close().await.map_err(std::io::Error::other)?;
    Ok(())
}

fn content_disposition(name: &str) -> header::HeaderValue {
    let mut encoded = String::from("attachment; filename*=UTF-8''");
    for byte in name.as_bytes() {
        let c = *byte as char;
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '~') {
            encoded.push(c);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    header::HeaderValue::from_str(&encoded)
        .unwrap_or(header::HeaderValue::from_static("attachment"))
}

/// 发一个文件：交出去多少随时记着。响应结束（发完、对方断开）时它跟着丢掉，全交出去了的才算下完：
/// 传够了说好的大小，服务器就不再往下读，等不到读到头。
struct CountingReader {
    inner: tokio::io::Take<tokio::fs::File>,
    shared: Arc<QrShared>,
    index: usize,
}

impl AsyncRead for CountingReader {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let this = self.get_mut();
        let before = buf.filled().len();
        let result = Pin::new(&mut this.inner).poll_read(cx, buf);
        let read = (buf.filled().len() - before) as u64;
        if read > 0 {
            this.shared.bytes_sent.fetch_add(read, Ordering::Relaxed);
            this.shared.touch();
        }
        result
    }
}

impl Drop for CountingReader {
    fn drop(&mut self) {
        if self.inner.limit() == 0 {
            self.shared.mark_downloaded([self.index]);
        }
        self.shared.end_response();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shared_folder_with_unreadable_contents_reports_an_incomplete_size() {
        use std::os::unix::fs::PermissionsExt;

        let directory = tempfile::tempdir().unwrap();
        let blocked = directory.path().join("blocked");
        std::fs::write(directory.path().join("top.txt"), b"top").unwrap();
        std::fs::create_dir(&blocked).unwrap();
        std::fs::write(blocked.join("secret.txt"), b"secret").unwrap();
        std::fs::set_permissions(&blocked, std::fs::Permissions::from_mode(0o000)).unwrap();
        // root 不受目录权限限制，读得到就测不出这条路径。
        if std::fs::read_dir(&blocked).is_ok() {
            std::fs::set_permissions(&blocked, std::fs::Permissions::from_mode(0o755)).unwrap();
            return;
        }

        let size = dir_size(directory.path());
        std::fs::set_permissions(&blocked, std::fs::Permissions::from_mode(0o755)).unwrap();

        assert_eq!(
            size.unwrap(),
            ItemSize {
                bytes: 3,
                complete: false,
            }
        );
    }

    #[test]
    fn a_shared_folder_that_cannot_be_read_at_all_is_an_error() {
        let directory = tempfile::tempdir().unwrap();

        assert!(dir_size(&directory.path().join("missing")).is_err());
    }

    #[test]
    fn content_disposition_encodes_utf8() {
        let value = content_disposition("报告 report.pdf")
            .to_str()
            .unwrap()
            .to_string();
        assert!(value.starts_with("attachment; filename*=UTF-8''"));
        assert!(value.contains("%E6%8A%A5"));
    }
}
