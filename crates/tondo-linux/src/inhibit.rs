//! 不让屏幕变黑（[`tondo::Window::keep_awake`]）经 D-Bus 的那条路：先找门户（`org.freedesktop.portal.Inhibit`，
//! 多数桌面都有，X11 会话里也有），没有再找 `org.freedesktop.ScreenSaver`（老一点的桌面）。Wayland 上合成器有
//! idle-inhibit 时用不着这个。单开一条连接拿着，收掉时先撤销再关连接。

use std::collections::HashMap;

use zbus::zvariant::{OwnedObjectPath, Value};

use crate::bus::Bus;

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
/// 门户的 `Inhibit` 里「别进入空闲」那一位。
const IDLE: u32 = 8;
const SCREEN_SAVER: &str = "org.freedesktop.ScreenSaver";

/// 拿着的「别黑屏」。收掉（drop）就撤销。
pub(crate) struct BusInhibit {
    _stop: async_channel::Sender<()>,
}

impl BusInhibit {
    pub(crate) fn start(bus: &Bus, app_id: &str, reason: &str) -> Option<Self> {
        let builder = zbus::connection::Builder::session().ok()?;
        let (stop, stopped) = async_channel::bounded::<()>(1);
        let connecting = bus.connect(builder);
        let (app_id, reason) = (app_id.to_owned(), reason.to_owned());
        bus.spawn(async move {
            let Ok(connection) = connecting.await else {
                return;
            };
            let stopped = async move {
                let _ = stopped.recv().await;
            };
            hold(&connection, &app_id, &reason, stopped).await;
            let _ = connection.close().await;
        });
        Some(Self { _stop: stop })
    }
}

/// 要来，等到 `stopped`，撤销。
async fn hold(
    connection: &zbus::Connection,
    app_id: &str,
    reason: &str,
    stopped: impl std::future::Future<Output = ()>,
) {
    let options = HashMap::from([("reason", Value::from(reason))]);
    let portal: zbus::Result<OwnedObjectPath> = connection
        .call_method(
            Some(PORTAL),
            PORTAL_PATH,
            Some("org.freedesktop.portal.Inhibit"),
            "Inhibit",
            // 第一个是调用方窗口的句柄，空的也行。
            &("", IDLE, options),
        )
        .await
        .and_then(|reply| reply.body().deserialize());
    if let Ok(request) = portal {
        stopped.await;
        let _ = connection
            .call_method(
                Some(PORTAL),
                request.as_str(),
                Some("org.freedesktop.portal.Request"),
                "Close",
                &(),
            )
            .await;
        return;
    }
    let cookie: zbus::Result<u32> = connection
        .call_method(
            Some(SCREEN_SAVER),
            "/org/freedesktop/ScreenSaver",
            Some(SCREEN_SAVER),
            "Inhibit",
            &(app_id, reason),
        )
        .await
        .and_then(|reply| reply.body().deserialize());
    let Ok(cookie) = cookie else {
        return;
    };
    stopped.await;
    let _ = connection
        .call_method(
            Some(SCREEN_SAVER),
            "/org/freedesktop/ScreenSaver",
            Some(SCREEN_SAVER),
            "UnInhibit",
            &(cookie,),
        )
        .await;
}

/// 真经 D-Bus：沙盒的会话总线上假装门户，看要了、撤了。假装的门户跑到进程结束，和别的假装门户的测试占同一个
/// 名字：一个测试一次（`--exact` 按全名跑）。
#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use futures_lite::future::block_on;
    use futures_lite::StreamExt;

    use super::{BusInhibit, PORTAL};

    /// 记下门户收到的调用（方法名、对象路径），`Inhibit` 回一个请求对象的路径。
    fn fake_portal(calls: mpsc::Sender<(String, String)>) {
        std::thread::spawn(move || {
            block_on(async move {
                let connection = zbus::connection::Builder::session()
                    .unwrap()
                    .name(PORTAL)
                    .unwrap()
                    .build()
                    .await
                    .unwrap();
                let mut incoming = zbus::MessageStream::from(&connection);
                while let Some(Ok(call)) = incoming.next().await {
                    let header = call.header();
                    let (Some(member), Some(path)) = (header.member(), header.path()) else {
                        continue;
                    };
                    let reply = zbus::message::Message::method_return(&header).unwrap();
                    let reply = match member.as_str() {
                        "Inhibit" => reply
                            .build(&(zbus::zvariant::ObjectPath::from_static_str_unchecked(
                                "/org/freedesktop/portal/desktop/request/1/t",
                            ),))
                            .unwrap(),
                        _ => reply.build(&()).unwrap(),
                    };
                    connection.send(&reply).await.unwrap();
                    calls.send((member.to_string(), path.to_string())).unwrap();
                }
            });
        });
        std::thread::sleep(Duration::from_millis(300));
    }

    #[test]
    #[ignore = "要会话总线，且上面没有真的门户"]
    fn keeping_awake_asks_the_portal_and_closing_lets_go() {
        let (calls, received) = mpsc::channel();
        fake_portal(calls);
        let mut event_loop = calloop::EventLoop::<()>::try_new().unwrap();
        let bus = crate::bus::start(&event_loop.handle(), |_, _| {}).unwrap();
        let held = BusInhibit::start(&bus, "tondo.demo", "正在播放视频").expect("有会话总线");
        let mut seen = Vec::new();
        let mut run_until = |count: usize, seen: &mut Vec<(String, String)>| {
            let started = Instant::now();
            while seen.len() < count && started.elapsed() < Duration::from_secs(5) {
                event_loop
                    .dispatch(Some(Duration::from_millis(20)), &mut ())
                    .unwrap();
                // 事件循环上的设置监听也会来问门户（`ReadAll`），不看它。
                seen.extend(
                    received
                        .try_iter()
                        .filter(|(member, _)| member == "Inhibit" || member == "Close"),
                );
            }
        };
        run_until(1, &mut seen);
        assert_eq!(seen[0].0, "Inhibit");
        drop(held);
        run_until(2, &mut seen);
        assert_eq!(
            seen[1],
            (
                "Close".to_owned(),
                "/org/freedesktop/portal/desktop/request/1/t".to_owned()
            ),
            "收掉就撤销"
        );
    }
}
