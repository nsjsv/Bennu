//! 集成测试：对真实 HTTPS 接收端跑 A3/A4/A5 验收路径，发送方带自己的设备证书。
//! 全部封在 127.0.0.1 随机端口与临时目录内，不触碰真实组播网络。

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{broadcast, mpsc, watch, Mutex};

use crate::device::{DeviceInfo, FileMetadata, PrepareUploadRequest, PrepareUploadResponse};
use crate::discovery::DeviceTable;
use crate::identity::DeviceIdentity;
use crate::receive::{port_already_released, spawn_server, PortReleased, ReceiveState};
use crate::{AcceptPolicy, Favorite, Inbox, ReceiveEvent, ReceiverConfig, ServiceEvents};

use upload::{run_trusted_session, upload_text};

mod cancel;
mod events;
mod find_device;
mod link;
mod mtls;
mod pin;
mod qr;
mod restart;
mod send;
mod text;
mod upload;

use events::wait_for;

pub(crate) const TEST_TIMEOUT: Duration = Duration::from_secs(15);

fn remote_device(fingerprint: &str, alias: &str) -> DeviceInfo {
    DeviceInfo {
        alias: alias.into(),
        version: "2.0".into(),
        fingerprint: fingerprint.into(),
        device_model: None,
        device_type: None,
        download: None,
        port: crate::DEFAULT_PORT,
        protocol: "http".into(),
        address: None,
    }
}

fn meta(id: &str, name: &str, size: u64) -> FileMetadata {
    FileMetadata {
        id: id.into(),
        file_name: name.into(),
        size,
        file_type: Some("text/plain".into()),
        sha256: None,
        preview: None,
    }
}

fn files_map(entries: Vec<(&str, FileMetadata)>) -> HashMap<String, FileMetadata> {
    entries
        .into_iter()
        .map(|(id, meta)| (id.to_string(), meta))
        .collect()
}

/// 一台带新设备身份的对端：服务唯一的出站客户端与它的证书指纹（接收端按它认人）。
pub(crate) struct TestPeer {
    pub(crate) client: reqwest::Client,
    pub(crate) fingerprint: String,
}

pub(crate) fn test_peer() -> TestPeer {
    let dir = tempfile::tempdir().unwrap();
    let identity = DeviceIdentity::load_or_create(&dir.path().join("identity.pem")).unwrap();
    TestPeer {
        client: crate::outbound_tls::OutboundTls::new(&identity)
            .unwrap()
            .client(None)
            .unwrap(),
        fingerprint: identity.fingerprint().to_owned(),
    }
}

/// 真实接收端（TLS + 强制客户端证书）与一台发送方。
pub(crate) struct ReceiveServer {
    pub(crate) base: String,
    pub(crate) port: u16,
    pub(crate) state: Arc<ReceiveState>,
    pub(crate) events: mpsc::Receiver<ReceiveEvent>,
    pub(crate) service_events: ServiceEvents,
    /// 置位即优雅关停；drop 同样会关停，测试期间必须持有。
    pub(crate) shutdown: watch::Sender<bool>,
    pub(crate) released: PortReleased,
    /// 接收端自己的证书指纹（直推时对端声明的 fingerprint）。
    pub(crate) fingerprint: String,
    /// 收藏快照：app-ui 改收藏时做的就是换掉它。
    pub(crate) favorites: watch::Sender<Vec<Favorite>>,
    pub(crate) sender: TestPeer,
    /// 下载目录，随句柄一起释放：服务任务持有的 download_dir 在测试期间始终有效。
    pub(crate) _dir: tempfile::TempDir,
}

impl ReceiveServer {
    /// 让这台设备成为收藏（自动收）。
    pub(crate) fn favor(&self, fingerprint: &str) {
        self.favorites.send_replace(vec![favorite(fingerprint)]);
    }

    /// 直推目标：本接收端。
    fn target(&self) -> DeviceInfo {
        DeviceInfo {
            address: Some("127.0.0.1".parse().unwrap()),
            port: self.port,
            protocol: "https".into(),
            ..remote_device(&self.fingerprint, "Receiver")
        }
    }
}

pub(crate) fn favorite(fingerprint: &str) -> Favorite {
    Favorite {
        fingerprint: fingerprint.to_owned(),
        address: None,
    }
}

pub(crate) fn receiver_config(
    download_dir: &std::path::Path,
    accept: AcceptPolicy,
    pin: Option<&str>,
) -> ReceiverConfig {
    ReceiverConfig {
        download_dir: download_dir.to_path_buf(),
        accept,
        pin: pin.map(str::to_owned),
    }
}

/// 启动接收端但不等它就绪（端口可能被占）；没有收藏设备、收藏自动收、不要 PIN。
pub(crate) fn start_receiver(
    alias: &str,
    port: u16,
    previous_released: PortReleased,
    confirm_timeout: Duration,
) -> ReceiveServer {
    start_receiver_with(
        alias,
        port,
        previous_released,
        confirm_timeout,
        AcceptPolicy::AcceptFavorites,
        None,
    )
}

pub(crate) fn start_receiver_with(
    alias: &str,
    port: u16,
    previous_released: PortReleased,
    confirm_timeout: Duration,
    accept: AcceptPolicy,
    pin: Option<&str>,
) -> ReceiveServer {
    start_receiver_into(
        Inbox::new(),
        alias,
        port,
        previous_released,
        confirm_timeout,
        accept,
        pin,
    )
}

fn start_receiver_into(
    (inbox, events): (Inbox, mpsc::Receiver<ReceiveEvent>),
    alias: &str,
    port: u16,
    previous_released: PortReleased,
    confirm_timeout: Duration,
    accept: AcceptPolicy,
    pin: Option<&str>,
) -> ReceiveServer {
    let dir = tempfile::tempdir().unwrap();
    let identity_dir = tempfile::tempdir().unwrap();
    let identity =
        DeviceIdentity::load_or_create(&identity_dir.path().join("identity.pem")).unwrap();
    let (discovery, failure, service_events) = ServiceEvents::channel();
    inbox.listen_on(Some(port));
    let (favorites, favorites_rx) = watch::channel(Vec::new());
    let state = Arc::new(ReceiveState::new(
        crate::own_device_info(alias.to_owned(), None, port, &identity),
        receiver_config(dir.path(), accept, pin),
        favorites_rx,
        Arc::new(Mutex::new(DeviceTable::new(
            identity.fingerprint().to_owned(),
        ))),
        discovery,
        inbox,
        confirm_timeout,
    ));
    let (shutdown, shutdown_rx) = watch::channel(false);
    let released = spawn_server(
        Arc::clone(&state),
        port,
        crate::receive::server_config(&identity).unwrap(),
        previous_released,
        failure,
        shutdown_rx,
    );
    ReceiveServer {
        base: format!("https://127.0.0.1:{port}"),
        port,
        state,
        events,
        service_events,
        shutdown,
        released,
        fingerprint: identity.fingerprint().to_owned(),
        favorites,
        sender: test_peer(),
        _dir: dir,
    }
}

pub(crate) async fn free_port() -> u16 {
    let probe = tokio::net::TcpListener::bind("0.0.0.0:0").await.unwrap();
    probe.local_addr().unwrap().port()
}

/// 端口上回应 info 的是名为 `alias` 的接收端，才算它在服务。
pub(crate) async fn wait_until_serving(client: &reqwest::Client, port: u16, alias: &str) {
    let url = format!("https://127.0.0.1:{port}/api/localsend/v2/info");
    tokio::time::timeout(TEST_TIMEOUT, async {
        loop {
            if let Ok(response) = client.get(&url).send().await {
                if let Ok(device) = response.json::<DeviceInfo>().await {
                    if device.alias == alias {
                        return;
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("receiver never started serving");
}

/// `sender_is_favorite`：测试自带的发送方（`server.sender`）是不是收藏设备。
async fn spawn_receive(sender_is_favorite: bool, confirm_timeout: Duration) -> ReceiveServer {
    let server = start_receiver(
        "TestPC",
        free_port().await,
        port_already_released(),
        confirm_timeout,
    );
    if sender_is_favorite {
        server.favor(&server.sender.fingerprint.clone());
    }
    wait_until_serving(&server.sender.client, server.port, "TestPC").await;
    server
}

/// 二维码下载服务是明文 HTTP，用普通客户端。
fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(2))
        .no_proxy()
        .build()
        .unwrap()
}

async fn prepare(
    server: &ReceiveServer,
    files: HashMap<String, FileMetadata>,
) -> reqwest::Response {
    prepare_with(server.sender.client.clone(), server.base.clone(), files).await
}

/// 发送方自报一个与证书无关的 fingerprint：接收端必须按证书认人。拿所有权，
/// 便于在挂起等确认的用例里 spawn。
async fn prepare_with(
    client: reqwest::Client,
    base: String,
    files: HashMap<String, FileMetadata>,
) -> reqwest::Response {
    client
        .post(format!("{base}/api/localsend/v2/prepare-upload"))
        .json(&PrepareUploadRequest {
            info: remote_device("sender-fp", "Sender"),
            files,
        })
        .send()
        .await
        .unwrap()
}

fn post(server: &ReceiveServer, path: &str) -> reqwest::RequestBuilder {
    server.sender.client.post(format!("{}{path}", server.base))
}

async fn next_event<T: Clone>(events: &mut broadcast::Receiver<T>) -> T {
    tokio::time::timeout(TEST_TIMEOUT, events.recv())
        .await
        .unwrap()
        .unwrap()
}

/// 等到匹配的事件；中间事件（如 prepare 的 RequestAccepted）直接跳过。
async fn wait_for_broadcast<E: Clone>(
    events: &mut broadcast::Receiver<E>,
    want: fn(&E) -> bool,
) -> E {
    loop {
        let event = next_event(events).await;
        if want(&event) {
            return event;
        }
    }
}

// —— A3：receive 端点 ——

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn register_replies_with_own_device_and_updates_table() {
    let mut server = spawn_receive(true, Duration::from_secs(10)).await;
    // 自报与证书一致才登记；大小写不论（官方转大写后比较）。
    let claimed = server.sender.fingerprint.to_ascii_lowercase();
    let response = post(&server, "/api/localsend/v2/register")
        .json(&remote_device(&claimed, "Phone"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let device: DeviceInfo = response.json().await.unwrap();
    assert_eq!(device.alias, "TestPC");
    // register 是双向发现的另一半：来源设备必须进设备表并广播 DeviceSeen。
    let device = server.next_device_seen().await;
    assert_eq!(device.fingerprint, server.sender.fingerprint);
    assert_eq!(device.address, Some("127.0.0.1".parse().unwrap()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn trusted_prepare_upload_returns_session_and_tokens() {
    let server = spawn_receive(true, Duration::from_secs(10)).await;
    let response = prepare(
        &server,
        files_map(vec![
            ("0", meta("0", "a.txt", 5)),
            ("1", meta("1", "b.txt", 6)),
        ]),
    )
    .await;
    assert_eq!(response.status(), 201);
    let payload: PrepareUploadResponse = response.json().await.unwrap();
    assert!(!payload.session_id.is_empty());
    assert_eq!(payload.files.len(), 2);
    assert!(payload.files.values().all(|token| token.len() == 32));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_request_from_a_non_favorite_waits_for_confirmation() {
    let mut server = spawn_receive(false, Duration::from_secs(10)).await;
    let task = tokio::spawn(prepare_with(
        server.sender.client.clone(),
        server.base.clone(),
        files_map(vec![("0", meta("0", "a.txt", 5))]),
    ));

    let event = server.next_event().await;
    let ReceiveEvent::IncomingRequest {
        device,
        session_id,
        files,
    } = event
    else {
        unreachable!()
    };
    // 自报的 "sender-fp" 不作数：确认框里的设备（以及加进收藏的身份）是证书指纹；
    // 地址是连接来源，加进收藏时要记住。
    assert_eq!(device.fingerprint, server.sender.fingerprint);
    assert_eq!(device.address, Some("127.0.0.1".parse().unwrap()));
    assert_eq!(files.len(), 1);

    assert!(server.state.resolve_pending(&session_id, true));
    let response = task.await.unwrap();
    assert_eq!(response.status(), 201);
    assert!(matches!(
        server.next_event().await,
        ReceiveEvent::RequestAccepted { session_id: accepted, .. } if accepted == session_id
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn changing_favorites_takes_effect_on_the_next_request() {
    let mut server = spawn_receive(false, Duration::from_millis(300)).await;
    let single = || files_map(vec![("0", meta("0", "a.txt", 5))]);

    // 加进收藏（接收确认里勾"加入收藏"、点 ☆）：下一个请求直接收，不用重启。
    server.favor(&server.sender.fingerprint.clone());
    assert_eq!(prepare(&server, single()).await.status(), 201);

    // 取消收藏：又要确认（这里没人确认，超时 403）。
    server.favorites.send_replace(Vec::new());
    assert_eq!(prepare(&server, single()).await.status(), 403);
    wait_for(&mut server.events, |event| {
        matches!(event, ReceiveEvent::IncomingRequest { .. })
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn untrusted_prepare_upload_rejects_and_stale_resolve_fails() {
    let mut server = spawn_receive(false, Duration::from_secs(10)).await;
    let task = tokio::spawn(prepare_with(
        server.sender.client.clone(),
        server.base.clone(),
        files_map(vec![("0", meta("0", "a.txt", 5))]),
    ));
    let event = wait_for(&mut server.events, |e| {
        matches!(e, ReceiveEvent::IncomingRequest { .. })
    })
    .await;
    let ReceiveEvent::IncomingRequest { session_id, .. } = event else {
        unreachable!()
    };
    assert!(server.state.resolve_pending(&session_id, false));
    assert_eq!(task.await.unwrap().status(), 403);
    let event = wait_for(&mut server.events, |e| {
        matches!(e, ReceiveEvent::RequestRejected { .. })
    })
    .await;
    let ReceiveEvent::RequestRejected {
        session_id: rejected,
    } = event
    else {
        unreachable!()
    };
    assert_eq!(rejected, session_id);
    // 决策已消费：重复回写必须返回 false，UI 据此感知决策落空。
    assert!(!server.state.resolve_pending(&session_id, true));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn untrusted_prepare_upload_times_out_with_403() {
    let mut server = spawn_receive(false, Duration::from_millis(200)).await;
    let response = prepare(&server, files_map(vec![("0", meta("0", "a.txt", 5))])).await;
    assert_eq!(response.status(), 403);
    let ReceiveEvent::IncomingRequest { session_id, .. } = server.events.try_recv().unwrap() else {
        panic!("应先发出确认请求");
    };
    assert!(matches!(
        server.events.try_recv().unwrap(),
        ReceiveEvent::RequestRejected { session_id: rejected } if rejected == session_id
    ));
    assert!(!server.state.resolve_pending(&session_id, true));
}

fn sha256_hex(data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(data))
}

// —— A4：send 端到端 ——

pub(crate) async fn prepared(items: Vec<std::path::PathBuf>) -> crate::PreparedFiles {
    crate::prepare_files(
        items,
        tokio::sync::mpsc::channel(1).0,
        crate::CancellationToken::new(),
    )
    .await
    .unwrap()
}
