//! 私有的 dbus-daemon 上当一回别的程序：不碰用户的会话。

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

use futures::StreamExt;
use zbus::zvariant::OwnedValue;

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
        Self { daemon, address }
    }

    async fn connect(&self) -> zbus::Connection {
        let builder = zbus::connection::Builder::address(self.address.trim());
        builder
            .expect("bus address")
            .build()
            .await
            .expect("connect")
    }
}

impl Drop for PrivateBus {
    fn drop(&mut self) {
        self.daemon.kill().expect("stop the private dbus-daemon");
        self.daemon.wait().expect("reap the private dbus-daemon");
    }
}

const REQUEST: &str = "/org/freedesktop/portal/desktop/request/1_9/pick";
const REQUEST_INTERFACE: &str = "org.freedesktop.impl.portal.Request";

#[tokio::test]
async fn an_app_that_no_longer_wants_a_file_takes_its_window_back() {
    let bus = PrivateBus::start();
    let (bridge, mut events) = mpsc::channel(4);
    let service = bus.connect().await;
    let chooser = FileChooserInterface::new(bridge);
    (service.object_server().at("/chooser", chooser).await).expect("serve");
    let name = service.unique_name().expect("on a bus").to_owned();

    let app = bus.connect().await;
    let request = zbus::Proxy::new(&app, name.clone(), REQUEST, REQUEST_INTERFACE);
    let request = request.await.expect("proxy");
    let mut created = request.receive_signal("Created").await.expect("listen");
    let asking = tokio::spawn({
        let app = app.clone();
        async move {
            let options = HashMap::<&str, Value<'_>>::new();
            let handle = ObjectPath::try_from(REQUEST).expect("a path");
            let interface = "org.freedesktop.impl.portal.FileChooser";
            let body = (handle, "app", "", "Pick", options);
            app.call_method(Some(name), "/chooser", Some(interface), "OpenFile", &body)
                .await
        }
    });
    let Some(BridgeEvent::Invocation(invocation)) = events.recv().await else {
        panic!("a window is asked for first");
    };
    created.next().await.expect("the request can be taken back");
    request.call_method("Close", &()).await.expect("taken back");
    let Some(BridgeEvent::Withdrawn { request_path }) = events.recv().await else {
        panic!("the window is told");
    };
    assert_eq!(request_path, invocation.request_path);

    // 窗口关了就答「没选」，请求对象跟着没了。
    let _ = invocation.reply.send(PickerResolution::Cancelled);
    let answer = asking.await.expect("still asking").expect("answered");
    let (response, _): (u32, HashMap<String, OwnedValue>) =
        answer.body().deserialize().expect("an answer");
    assert_eq!(response, RESPONSE_CANCELLED);
    assert!(request.call_method("Close", &()).await.is_err());
}
