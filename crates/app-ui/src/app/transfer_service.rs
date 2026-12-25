//! 常驻 LocalSend 服务的装配层：事件订阅、看设备列表的凭据与服务配置。
//!
//! 从 transfer.rs 拆出的服务接线职责：状态机只消费这里的产物，
//! 不直接接触协议装配细节。

use std::sync::Arc;

use local_send::{
    AcceptPolicy, DeviceListWatch, Inbox, ReceiveEvent, ReceiverConfig, ServiceConfig,
    ServiceEvents, ServiceEventsError,
};
use parking_lot::Mutex;
use tokio::sync::mpsc;
use tracing::warn;

use super::transfer::{service_favorites, ReceiverRole, TransferMessage};
use crate::config::TransferAcceptMode;
use crate::model::Message;

/// 设备身份文件（证书 + 私钥，权限 600），放在应用数据目录下。
const LOCAL_SEND_IDENTITY_FILE_NAME: &str = "localsend-identity.pem";

/// 只有一个的接收端：每次重算订阅都带着它，真开流的那一次取走。
pub(crate) struct OnlyReceiver<T>(Arc<Mutex<Option<T>>>);

impl<T> OnlyReceiver<T> {
    pub(super) fn new(events: T) -> Self {
        Self(Arc::new(Mutex::new(Some(events))))
    }

    pub(super) fn share(&self) -> Self {
        Self(Arc::clone(&self.0))
    }

    fn take(&self) -> T {
        self.0.lock().take().expect("一个接收端只开一次流")
    }
}

/// 别人发来的东西和它们的事件：整个进程只有一份，服务重启、没开起来都不换，正在收的不受影响。
pub(crate) struct LocalSendInbox {
    pub(super) inbox: Inbox,
    events: OnlyReceiver<mpsc::Receiver<ReceiveEvent>>,
}

impl Default for LocalSendInbox {
    fn default() -> Self {
        let (inbox, events) = Inbox::new();
        Self {
            inbox,
            events: OnlyReceiver::new(events),
        }
    }
}

impl LocalSendInbox {
    pub(super) fn subscription(&self) -> crate::subscription::Subscription<Message> {
        crate::subscription::Subscription::run_with(
            ReceiveEventKey(self.events.share()),
            receive_event_stream,
        )
    }
}

/// 整个应用只有这一条流，哈希不随内容变，外壳不会重建它。
struct ReceiveEventKey(OnlyReceiver<mpsc::Receiver<ReceiveEvent>>);

impl std::hash::Hash for ReceiveEventKey {
    fn hash<H: std::hash::Hasher>(&self, _state: &mut H) {}
}

fn receive_event_stream(
    ReceiveEventKey(seed): &ReceiveEventKey,
) -> impl futures::Stream<Item = Message> + 'static {
    futures::stream::unfold(seed.take(), |mut events| async move {
        let event = events.recv().await?;
        Some((
            Message::Transfer(TransferMessage::ReceiveEvent(event)),
            events,
        ))
    })
}

/// 常驻服务事件订阅键：仅以 generation 参与去重，种子接收端不参与比较。
pub(crate) struct LocalSendEventKey {
    generation: u64,
    seed: OnlyReceiver<ServiceEvents>,
}

impl PartialEq for LocalSendEventKey {
    fn eq(&self, other: &Self) -> bool {
        self.generation == other.generation
    }
}

impl Eq for LocalSendEventKey {}

impl std::hash::Hash for LocalSendEventKey {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.generation.hash(state);
    }
}

pub(super) fn local_send_event_subscription(
    generation: u64,
    seed: OnlyReceiver<ServiceEvents>,
) -> crate::subscription::Subscription<Message> {
    crate::subscription::Subscription::run_with(
        LocalSendEventKey { generation, seed },
        local_send_event_stream,
    )
}

fn local_send_event_stream(
    key: &LocalSendEventKey,
) -> impl futures::Stream<Item = Message> + 'static {
    futures::stream::unfold(key.seed.take(), |mut events| async move {
        let message = match events.recv().await {
            Ok(event) => TransferMessage::ServiceEvent(event),
            Err(ServiceEventsError::DevicesLagged(_)) => TransferMessage::DevicesRefreshRequested,
            Err(ServiceEventsError::Closed) => return None,
        };
        Some((Message::Transfer(message), events))
    })
}

/// 设备列表显示着时挂上：订阅拿着看列表的凭据，服务只在有凭据时主动找设备。窗口关了
/// 订阅被丢掉，凭据随之放掉；服务换代时按 generation 重挂到新服务上。
struct DeviceListWatchKey {
    generation: u64,
    watch: DeviceListWatch,
}

impl PartialEq for DeviceListWatchKey {
    fn eq(&self, other: &Self) -> bool {
        self.generation == other.generation
    }
}

impl Eq for DeviceListWatchKey {}

impl std::hash::Hash for DeviceListWatchKey {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.generation.hash(state);
    }
}

pub(crate) fn device_list_watch_subscription(
    generation: u64,
    watch: DeviceListWatch,
) -> crate::subscription::Subscription<Message> {
    crate::subscription::Subscription::run_with(
        DeviceListWatchKey { generation, watch },
        device_list_watch_stream,
    )
}

/// 什么都不发，只在活着期间拿着凭据。
fn device_list_watch_stream(
    key: &DeviceListWatchKey,
) -> impl futures::Stream<Item = Message> + 'static {
    let lease = key.watch.lease();
    bennu_ui_types::stream::channel(1, async move |_output| {
        let _lease = lease;
        std::future::pending::<()>().await;
    })
}

/// 接收保存目录：用户配置优先，缺省 ~/Downloads；尽力创建。
pub(crate) fn transfer_download_dir(user_config: &crate::config::UserConfig) -> std::path::PathBuf {
    let dir = user_config
        .transfer_download_dir
        .clone()
        .unwrap_or_else(|| local_send::default_download_dir(&file_core::app_dirs::home_dir()));
    // 目录不存在时尽力创建；失败由每次写入的 per-file 错误暴露。
    if let Err(error) = std::fs::create_dir_all(&dir) {
        warn!(event = "transfer_download_dir_create_failed", %error, "create download dir failed");
    }
    dir
}

/// 组装常驻服务配置：本机设备信息、收藏设备；这个进程负责接收且接收开着时，再带上接收
/// 目录、确认档位与 PIN。
pub(crate) fn service_config(
    user_config: &crate::config::UserConfig,
    role: &ReceiverRole,
) -> ServiceConfig {
    let receiver =
        (role.is_receiving() && user_config.transfer_receive_enabled).then(|| ReceiverConfig {
            download_dir: transfer_download_dir(user_config),
            accept: match user_config.transfer_accept_mode {
                TransferAcceptMode::AskEveryone => AcceptPolicy::AskEveryone,
                TransferAcceptMode::AcceptFavorites => AcceptPolicy::AcceptFavorites,
                TransferAcceptMode::AcceptEveryone => AcceptPolicy::AcceptEveryone,
            },
            pin: user_config.transfer_receive_pin.clone(),
        });
    ServiceConfig {
        alias: user_config
            .transfer_device_alias
            .clone()
            .filter(|alias| !alias.trim().is_empty())
            .unwrap_or_else(local_send::default_device_alias),
        // LocalSend 官方设备类型词表（mobile/desktop/web/headless/server）的桌面端取值。
        device_type: Some("desktop".to_owned()),
        port: user_config.transfer_port,
        identity_path: file_core::app_dirs::app_data_dir().join(LOCAL_SEND_IDENTITY_FILE_NAME),
        receiver,
        favorites: service_favorites(&user_config.transfer_favorite_devices),
    }
}
