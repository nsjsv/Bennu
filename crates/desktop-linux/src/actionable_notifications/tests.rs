//! 私有的 dbus-daemon 上起一个假的通知服务：不碰用户桌面。

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use tokio::sync::{mpsc, oneshot};
use zbus::object_server::SignalEmitter;

use super::*;

struct PrivateBus {
    daemon: Child,
    address: String,
}

impl PrivateBus {
    fn start() -> Self {
        let mut daemon = Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("start a private dbus-daemon");
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().expect("piped stdout"))
            .read_line(&mut address)
            .expect("read the bus address");
        Self {
            daemon,
            address: address.trim().to_owned(),
        }
    }

    async fn connect(&self) -> zbus::Connection {
        zbus::connection::Builder::address(self.address.as_str())
            .expect("parse bus address")
            .build()
            .await
            .expect("connect to the private bus")
    }
}

impl Drop for PrivateBus {
    fn drop(&mut self) {
        self.daemon.kill().expect("stop the private dbus-daemon");
        self.daemon.wait().expect("reap the private dbus-daemon");
    }
}

/// 收到的一次 Notify。
#[derive(Debug, Clone)]
struct Shown {
    body: String,
    actions: Vec<String>,
    expire_timeout: i32,
}

struct FakeNotifications {
    capabilities: Vec<String>,
    shown: mpsc::UnboundedSender<Shown>,
    closed: Arc<Mutex<Vec<u32>>>,
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl FakeNotifications {
    fn get_capabilities(&self) -> Vec<String> {
        self.capabilities.clone()
    }

    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        _app_name: String,
        _replaces: u32,
        _icon: String,
        _summary: String,
        body: String,
        actions: Vec<String>,
        _hints: HashMap<String, zbus::zvariant::OwnedValue>,
        expire_timeout: i32,
    ) -> u32 {
        self.shown
            .send(Shown {
                body,
                actions,
                expire_timeout,
            })
            .expect("the test still listens");
        7
    }

    fn close_notification(&self, id: u32) {
        self.closed.lock().expect("closed ids").push(id);
    }

    #[zbus(signal)]
    async fn action_invoked(emitter: &SignalEmitter<'_>, id: u32, key: &str) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn activation_token(
        emitter: &SignalEmitter<'_>,
        id: u32,
        token: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn notification_closed(
        emitter: &SignalEmitter<'_>,
        id: u32,
        reason: u32,
    ) -> zbus::Result<()>;
}

struct Desktop {
    server: zbus::Connection,
    client: zbus::Connection,
    shown: mpsc::UnboundedReceiver<Shown>,
    closed: Arc<Mutex<Vec<u32>>>,
    _bus: PrivateBus,
}

async fn desktop(capabilities: &[&str]) -> Desktop {
    let bus = PrivateBus::start();
    let (sender, shown) = mpsc::unbounded_channel();
    let closed = Arc::default();
    let server = bus.connect().await;
    server
        .object_server()
        .at(
            NOTIFICATIONS_OBJECT_PATH,
            FakeNotifications {
                capabilities: capabilities.iter().map(|name| (*name).to_owned()).collect(),
                shown: sender,
                closed: Arc::clone(&closed),
            },
        )
        .await
        .expect("serve the fake notification service");
    server
        .request_name(NOTIFICATIONS_BUS_NAME)
        .await
        .expect("own the notification name");
    let client = bus.connect().await;
    Desktop {
        server,
        client,
        shown,
        closed,
        _bus: bus,
    }
}

impl Desktop {
    async fn emitter(&self) -> SignalEmitter<'static> {
        self.server
            .object_server()
            .interface::<_, FakeNotifications>(NOTIFICATIONS_OBJECT_PATH)
            .await
            .expect("fake service is registered")
            .signal_emitter()
            .to_owned()
    }

    /// 发一条请求通知，返回收回它用的一头和它的结局。
    fn show(
        &self,
    ) -> (
        oneshot::Sender<()>,
        tokio::task::JoinHandle<Result<Option<NotificationChoice>, NotificationError>>,
    ) {
        let (withdraw, withdrawn) = oneshot::channel::<()>();
        let client = self.client.clone();
        let outcome = tokio::spawn(async move {
            show_on(
                &client,
                ActionableNotification {
                    summary: "Phone wants to send 1 item(s)".to_owned(),
                    body: "a <b> & c".to_owned(),
                    buttons: vec![(NotificationAction::Accept, "Accept".to_owned())],
                    expires_after: Some(Duration::from_secs(30)),
                },
                async move {
                    // 发送端丢掉也算收回。
                    let _ = withdrawn.await;
                },
            )
            .await
        });
        (withdraw, outcome)
    }
}

#[tokio::test]
async fn a_pressed_button_comes_back_with_the_activation_token() {
    let mut desktop = desktop(&["actions", "body-markup"]).await;
    let (_withdraw, outcome) = desktop.show();
    let shown = desktop.shown.recv().await.expect("notified");
    assert_eq!(shown.actions, ["default", "", "accept", "Accept"]);
    assert_eq!(shown.body, "a &lt;b&gt; &amp; c");
    assert_eq!(shown.expire_timeout, 30_000);

    let emitter = desktop.emitter().await;
    // 别的通知的动作不算。
    FakeNotifications::action_invoked(&emitter, 8, "reject")
        .await
        .expect("emit");
    FakeNotifications::activation_token(&emitter, 7, "token-1")
        .await
        .expect("emit");
    FakeNotifications::action_invoked(&emitter, 7, "accept")
        .await
        .expect("emit");

    assert_eq!(
        outcome.await.expect("join").expect("notification"),
        Some(NotificationChoice {
            action: NotificationAction::Accept,
            activation_token: Some("token-1".to_owned()),
        })
    );
}

#[tokio::test]
async fn a_dismissed_notification_answers_nothing() {
    let mut desktop = desktop(&["actions"]).await;
    let (_withdraw, outcome) = desktop.show();
    desktop.shown.recv().await.expect("notified");

    FakeNotifications::notification_closed(&desktop.emitter().await, 7, 2)
        .await
        .expect("emit");

    assert_eq!(outcome.await.expect("join").expect("notification"), None);
    assert!(desktop.closed.lock().expect("closed ids").is_empty());
}

#[tokio::test]
async fn withdrawing_closes_the_notification_and_a_server_without_actions_gets_no_buttons() {
    let mut desktop = desktop(&[]).await;
    let (withdraw, outcome) = desktop.show();
    let shown = desktop.shown.recv().await.expect("notified");
    assert!(shown.actions.is_empty());
    assert_eq!(shown.body, "a <b> & c");

    drop(withdraw);

    assert_eq!(outcome.await.expect("join").expect("notification"), None);
    assert_eq!(*desktop.closed.lock().expect("closed ids"), [7]);
}
