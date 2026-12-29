//! LocalSend 接收端常驻 HTTPS 服务（TCP，端口可配，默认 53317）。
//!
//! 对端身份只在 TLS 握手处确定（强制客户端证书，见 `listener` 与 `tls`）：信任判定、
//! 挂起确认、会话归属都按证书指纹，请求体里自报的 fingerprint 不作数。
//!
//! 端点（前缀 /api/localsend/v2）：`info`、`register`、`prepare-upload`、`upload`、`cancel`；
//! 另回应 v1 的 `info`（同官方：老版官方 App 扫描时探测 v1 路由）。
//! 未信任设备的 prepare-upload 挂起等待 UI 确认（oneshot 回写），超时 30s 回 403，
//! 与 LocalSend 官方 App 行为一致。

use std::collections::HashMap;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::{ConnectInfo, DefaultBodyLimit, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use parking_lot::Mutex as SyncMutex;
use tokio::sync::{broadcast, mpsc, oneshot, watch, Mutex};
use tokio::time::{timeout_at, Instant};

use crate::device::{DeviceInfo, FileMetadata, PrepareUploadRequest, PrepareUploadResponse};
use crate::{AcceptPolicy, Favorite, ReceiveEvent, ReceiverConfig, ServiceEvent};

mod destination;
mod inbox;
mod listener;
mod partial_file;
mod report;
mod sessions;
mod tls;

pub(crate) use destination::numbered_names;
pub use inbox::Inbox;
pub(crate) use listener::{port_already_released, spawn_server, Peer, PortReleased};
pub use report::{ReceiveReport, ReceivedFile, ReceivedOutcome};
pub(crate) use sessions::{Arrival, CancelQuery, ReceiveSessions, SessionEvents, UploadQuery};
pub(crate) use tls::server_config;

/// 不是收藏的设备 prepare-upload 挂起等用户确认多久，过了回 403。人不在窗口前时从通知里答，还可能要拿两台设备对照
/// 四行字：三十秒不够。
pub const CONFIRM_TIMEOUT: Duration = Duration::from_secs(180);

/// 一条收到的文字还在排队或还弹着：事件、界面的队列各拿一份，界面关掉这条就丢掉它的那份。没有别人
/// 拿着时陌生设备的文字才收（`ReceiveState::claim_text`）；按份数算，关一条不会把后面排着的也算成关了。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextLease(Arc<()>);

/// 新来的请求收不收；已经放行的会话不受影响。
enum NewRequests {
    /// 不是收藏的设备的挂起确认：session_id → 决策回写端。
    Taken(HashMap<String, oneshot::Sender<bool>>),
    Refused,
}

/// receive 服务共享状态。
pub(crate) struct ReceiveState {
    own_device: DeviceInfo,
    /// 新开的会话收到这里；已经开了的还收到它们开的时候那个。
    download_dir: PathBuf,
    accept: AcceptPolicy,
    pin: Option<String>,
    /// 每个 IP 连续输错 PIN 的次数；接收端换代（重启、改 PIN）即清零。
    pin_failures: Mutex<HashMap<IpAddr, u32>>,
    /// 收藏设备算信任；app-ui 改收藏时立刻换掉快照。
    favorites: watch::Receiver<Vec<Favorite>>,
    new_requests: SyncMutex<NewRequests>,
    text_lease: SyncMutex<TextLease>,
    /// 放行之后的会话（发送方按握手证书指纹认）和收到的东西的事件。
    pub(crate) inbox: Inbox,
    devices: Arc<Mutex<crate::discovery::DeviceTable>>,
    discovery: broadcast::Sender<ServiceEvent>,
    confirm_timeout: Duration,
}

impl ReceiveState {
    pub(crate) fn new(
        own_device: DeviceInfo,
        receiver: ReceiverConfig,
        favorites: watch::Receiver<Vec<Favorite>>,
        devices: Arc<Mutex<crate::discovery::DeviceTable>>,
        discovery: broadcast::Sender<ServiceEvent>,
        inbox: Inbox,
        confirm_timeout: Duration,
    ) -> Self {
        ReceiveState {
            own_device,
            download_dir: receiver.download_dir,
            accept: receiver.accept,
            pin: receiver.pin,
            pin_failures: Mutex::new(HashMap::new()),
            favorites,
            new_requests: SyncMutex::new(NewRequests::Taken(HashMap::new())),
            text_lease: SyncMutex::default(),
            inbox,
            devices,
            discovery,
            confirm_timeout,
        }
    }

    /// UI 确认回写：accept=true 放行挂起的 prepare-upload；返回 false 表示会话已不存在。
    pub(crate) fn resolve_pending(&self, session_id: &str, accept: bool) -> bool {
        match &mut *self.new_requests.lock() {
            NewRequests::Taken(pending) => pending
                .remove(session_id)
                .is_some_and(|sender| sender.send(accept).is_ok()),
            NewRequests::Refused => false,
        }
    }

    /// 从现在起不收新的，还在等确认的也按拒绝答；正在传的照常传完。
    pub(crate) fn refuse_new_requests(&self) {
        *self.new_requests.lock() = NewRequests::Refused;
    }

    pub(crate) fn take_new_requests(&self) {
        let mut new_requests = self.new_requests.lock();
        if matches!(*new_requests, NewRequests::Refused) {
            *new_requests = NewRequests::Taken(HashMap::new());
        }
    }

    /// 不用确认就收：按接收确认档位。
    fn accepts_without_asking(&self, fingerprint: &str) -> bool {
        match self.accept {
            AcceptPolicy::AskEveryone => false,
            AcceptPolicy::AcceptFavorites => self.is_favorite(fingerprint),
            AcceptPolicy::AcceptEveryone => true,
        }
    }

    /// 收藏按握手时的证书指纹比。
    fn is_favorite(&self, fingerprint: &str) -> bool {
        self.favorites
            .borrow()
            .iter()
            .any(|favorite| favorite.fingerprint == fingerprint)
    }

    /// 陌生设备的文字只在没有别的文字排着、弹着时收：局域网里谁都能不经确认发文字，不拦会被刷到内存
    /// 爆掉；收藏设备的照收，排在后面弹。拿着锁数份数再领一份，两个同时来的不会都当自己是第一个。
    fn claim_text(&self, fingerprint: &str) -> Option<TextLease> {
        let lease = self.text_lease.lock();
        (Arc::strong_count(&lease.0) == 1 || self.is_favorite(fingerprint)).then(|| lease.clone())
    }

    /// 照官方 `pin.rs`：要 PIN 时每个 prepare-upload 都查（收藏也一样）。没带或不对
    /// 回 401；同一 IP 错满 3 次后一律 429（填对也不行），直到接收端换代；填对一次
    /// 清零；没带不算错。
    async fn check_pin(&self, ip: IpAddr, given: Option<&str>) -> Result<(), StatusCode> {
        let Some(required) = &self.pin else {
            return Ok(());
        };
        let mut failures = self.pin_failures.lock().await;
        let count = failures.get(&ip).copied().unwrap_or(0);
        if count >= MAX_PIN_FAILURES {
            return Err(StatusCode::TOO_MANY_REQUESTS);
        }
        match given {
            Some(pin) if pin == required => {
                failures.remove(&ip);
                Ok(())
            }
            Some(_) => {
                failures.insert(ip, count + 1);
                Err(StatusCode::UNAUTHORIZED)
            }
            None => Err(StatusCode::UNAUTHORIZED),
        }
    }
}

/// 同一 IP 连续输错几次 PIN 后拦住（同官方）。
const MAX_PIN_FAILURES: u32 = 3;

/// 对方先发来的文件清单最多多大。一个文件两三百字节：十万个约 25 MB，默认的 2 MB 只够八千个。
pub(crate) const FILE_LIST_LIMIT: usize = 64 * 1024 * 1024;

/// 清单里的文件；编号以清单的键为准（令牌、进度都认它），里面写的是对方随手填的。
pub(crate) fn listed_files(files: HashMap<String, FileMetadata>) -> Vec<FileMetadata> {
    files
        .into_iter()
        .map(|(id, file)| FileMetadata { id, ..file })
        .collect()
}

/// prepare-upload 的查询参数：发送方带的 PIN。
#[derive(serde::Deserialize)]
struct PinQuery {
    pin: Option<String>,
}

pub(crate) fn router(state: Arc<ReceiveState>) -> Router {
    Router::new()
        .route("/api/localsend/v1/info", get(info))
        .route("/api/localsend/v2/info", get(info))
        .route("/api/localsend/v2/register", post(register))
        .route(
            "/api/localsend/v2/prepare-upload",
            post(prepare_upload).layer(DefaultBodyLimit::max(FILE_LIST_LIMIT)),
        )
        .route("/api/localsend/v2/upload", post(upload))
        .route("/api/localsend/v2/cancel", post(cancel))
        .with_state(state)
}

/// 只查询、不登记：不露面的扫描方（关了接收的 Bennu）与老版官方 App 靠它发现本机。
async fn info(State(state): State<Arc<ReceiveState>>) -> Json<DeviceInfo> {
    Json(state.own_device.clone())
}

/// 对端回应我们的 announce 或扫描到本机：登记进设备表并广播 DeviceSeen（双向发现
/// 的另一半）。自报 fingerprint 与证书对不上的不登记，但照常回 200（同官方）。
async fn register(
    State(state): State<Arc<ReceiveState>>,
    ConnectInfo(peer): ConnectInfo<Peer>,
    Json(mut device): Json<DeviceInfo>,
) -> impl IntoResponse {
    if device.fingerprint.to_ascii_uppercase() == peer.fingerprint {
        device.fingerprint = peer.fingerprint;
        let changed = state.devices.lock().await.upsert(
            device,
            peer.address.ip(),
            tokio::time::Instant::now(),
        );
        if let Some(device) = changed {
            let _ = state.discovery.send(ServiceEvent::DeviceSeen(device));
        }
    }
    (StatusCode::OK, Json(state.own_device.clone()))
}

/// 这个请求是不是一段文字消息（官方 `ReceiveSessionState.message` 的规则）：只有一个
/// 文件、类型是 `text/*`（旧版直接写 `text`）、带 preview。
fn text_message(files: &mut HashMap<String, FileMetadata>) -> Option<String> {
    let mut files = files.values_mut();
    let (Some(file), None) = (files.next(), files.next()) else {
        return None;
    };
    let file_type = file.file_type.as_deref()?;
    let is_text = file_type == "text" || file_type.starts_with("text/");
    is_text.then(|| file.preview.take()).flatten()
}

/// 生成接收端会话 id / 上传令牌（随机 16 字节 hex，见 lib::random_id）。
fn random_id() -> String {
    crate::random_id()
}

async fn prepare_upload(
    State(state): State<Arc<ReceiveState>>,
    ConnectInfo(peer): ConnectInfo<Peer>,
    Query(query): Query<PinQuery>,
    Json(mut request): Json<PrepareUploadRequest>,
) -> impl IntoResponse {
    if matches!(*state.new_requests.lock(), NewRequests::Refused) {
        return (StatusCode::FORBIDDEN, Json(None));
    }
    if let Err(status) = state
        .check_pin(peer.address.ip(), query.pin.as_deref())
        .await
    {
        return (status, Json(Option::<PrepareUploadResponse>::None));
    }
    // 发送方是证书证明的那台设备（同官方 `certFingerprint ?? info.fingerprint`）；
    // 地址是连接来源，"加入收藏"要记住它。
    request.info.fingerprint = peer.fingerprint;
    request.info.address = Some(peer.address.ip());
    if request.files.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(Option::<PrepareUploadResponse>::None),
        );
    }

    // 文字消息：内容就在请求里，回 204（不要文件内容）。不走接收确认：弹出来的就是
    // 内容本身，没什么要先决定的（同官方，Quick Save 也不管文字）。
    if let Some(text) = text_message(&mut request.files) {
        let Some(lease) = state.claim_text(&request.info.fingerprint) else {
            return (StatusCode::CONFLICT, Json(None));
        };
        let message = ReceiveEvent::MessageReceived {
            device: request.info,
            text,
            lease,
        };
        return match state.inbox.events.send(message).await {
            Ok(()) => (StatusCode::NO_CONTENT, Json(None)),
            Err(_) => (StatusCode::SERVICE_UNAVAILABLE, Json(None)),
        };
    }

    let session_id = random_id();
    let accepted = match request_acceptance(&state, &session_id, &request).await {
        Ok(permit) => permit,
        Err(status) => return (status, Json(None)),
    };
    let response = state
        .inbox
        .sessions
        .open(
            &session_id,
            Arrival {
                owner: &request.info.fingerprint,
                port: state.own_device.port,
                download_dir: &state.download_dir,
            },
            &request.files,
        )
        .await;
    accepted.send(ReceiveEvent::RequestAccepted {
        session_id,
        device: request.info,
        files: listed_files(request.files),
    });
    (StatusCode::CREATED, Json(Some(response)))
}

struct PendingRequest<'a, 'id> {
    state: &'a ReceiveState,
    session_id: &'id str,
    decision: Option<mpsc::Permit<'a, ReceiveEvent>>,
}

impl Drop for PendingRequest<'_, '_> {
    fn drop(&mut self) {
        if let Some(permit) = self.decision.take() {
            if let NewRequests::Taken(pending) = &mut *self.state.new_requests.lock() {
                pending.remove(self.session_id);
            }
            permit.send(ReceiveEvent::RequestRejected {
                session_id: self.session_id.to_owned(),
            });
        }
    }
}

async fn request_acceptance<'a>(
    state: &'a ReceiveState,
    session_id: &str,
    request: &PrepareUploadRequest,
) -> Result<mpsc::Permit<'a, ReceiveEvent>, StatusCode> {
    if state.accepts_without_asking(&request.info.fingerprint) {
        return state
            .inbox
            .events
            .reserve()
            .await
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE);
    }

    let deadline = Instant::now() + state.confirm_timeout;
    let mut permits = timeout_at(deadline, state.inbox.events.reserve_many(2))
        .await
        .map_err(|_| StatusCode::FORBIDDEN)?
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let (answer, decision) = oneshot::channel();
    match &mut *state.new_requests.lock() {
        NewRequests::Taken(pending) => pending.insert(session_id.to_owned(), answer),
        NewRequests::Refused => return Err(StatusCode::FORBIDDEN),
    };
    let mut pending = PendingRequest {
        state,
        session_id,
        decision: permits.next(),
    };
    permits
        .next()
        .expect("已为请求和答复预留两个位置")
        .send(ReceiveEvent::IncomingRequest {
            device: request.info.clone(),
            session_id: session_id.to_owned(),
            files: listed_files(request.files.clone()),
        });
    let answer = tokio::select! {
        answer = timeout_at(deadline, decision) => answer,
        () = state.inbox.events.closed() => return Err(StatusCode::SERVICE_UNAVAILABLE),
    };
    match answer {
        Ok(Ok(true)) => Ok(pending
            .decision
            .take()
            .expect("只有确认通过才取走答复的位置")),
        Ok(Ok(false)) | Ok(Err(_)) | Err(_) => Err(StatusCode::FORBIDDEN),
    }
}

async fn upload(
    State(state): State<Arc<ReceiveState>>,
    ConnectInfo(peer): ConnectInfo<Peer>,
    Query(query): Query<UploadQuery>,
    body: Body,
) -> impl IntoResponse {
    // 另起一个任务收：连接断了这里就不再往下走，文件槽会一直停在「正在收」。
    tokio::spawn(async move {
        state
            .inbox
            .sessions
            .upload(&peer.fingerprint, &query, body)
            .await
    })
    .await
    .expect("收文件的任务没有人取消")
}

/// 对方取消：只有发起这次会话的那张证书能取消。
async fn cancel(
    State(state): State<Arc<ReceiveState>>,
    ConnectInfo(peer): ConnectInfo<Peer>,
    Query(query): Query<CancelQuery>,
) -> StatusCode {
    state
        .inbox
        .sessions
        .cancel_from(&peer.fingerprint, &query.session_id)
        .await
}
