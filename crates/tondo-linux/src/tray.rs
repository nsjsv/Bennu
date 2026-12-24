//! 托盘里的图标：StatusNotifierItem（多数桌面的托盘都认；不带托盘的桌面要装扩展才显示），菜单走 dbusmenu
//! （[`crate::tray_menu`]）。应用报着 [`Tray`] 就在会话总线上要一个 `org.kde.StatusNotifierItem-<进程号>-<第几个>`
//! 的名字、挂上图标和菜单两个对象，向托盘的登记处（`org.kde.StatusNotifierWatcher`）报到；登记处换了（面板重启）再
//! 报到。不报了就关掉连接：名字没了，托盘自己收掉图标。D-Bus 在事件循环上跑（[`crate::bus`]）。

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use futures_lite::{future, StreamExt};
use tondo::{Image, Tray, TrayEvent};

use crate::bus::{Bus, FromBus};
use crate::icon::straight_argb;
use crate::tray_menu::TrayMenu;

const ITEM_PATH: &str = "/StatusNotifierItem";
const ITEM_INTERFACE: &str = "org.kde.StatusNotifierItem";
pub(crate) const MENU_PATH: &str = "/MenuBar";
const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";

/// 托盘这一刻的样子：D-Bus 那边读属性、要菜单时看它。
pub(crate) struct Shown {
    pub(crate) tray: Tray,
    /// 菜单改了几次（dbusmenu 的布局版本）：托盘按它知道要不要重新要菜单。
    pub(crate) revision: u32,
}

pub(crate) type SharedTray = Arc<Mutex<Shown>>;

pub(crate) fn read(shared: &SharedTray) -> std::sync::MutexGuard<'_, Shown> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 开着的托盘图标。收掉（drop）就从托盘里消失。
pub(crate) struct TrayService {
    shown: SharedTray,
    /// 连上以后有：变了要发信号告诉托盘。
    connection: Rc<RefCell<Option<zbus::Connection>>>,
    /// 关上时 D-Bus 那边的事都停下、连接关掉。
    _stop: async_channel::Sender<()>,
}

/// 照应用现在报的开、改、收托盘图标；`app_id` 是托盘认这个程序用的（跨会话不变）。
pub(crate) fn sync(
    service: &mut Option<TrayService>,
    wanted: Option<Tray>,
    bus: &Bus,
    app_id: &str,
) {
    match (service.as_mut(), wanted) {
        (Some(service), Some(tray)) => service.update(tray, bus),
        (None, Some(tray)) => *service = TrayService::start(tray, bus, app_id),
        (Some(_), None) => *service = None,
        (None, None) => {}
    }
}

impl TrayService {
    fn start(tray: Tray, bus: &Bus, app_id: &str) -> Option<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        let name = format!(
            "org.kde.StatusNotifierItem-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let shown = Arc::new(Mutex::new(Shown { tray, revision: 1 }));
        let item = Item {
            app_id: app_id.to_owned(),
            shown: Arc::clone(&shown),
            events: bus.sender.clone(),
        };
        let menu = TrayMenu::new(Arc::clone(&shown), bus.sender.clone());
        let builder = zbus::connection::Builder::session()
            .and_then(|builder| builder.name(name.clone()))
            .and_then(|builder| builder.serve_at(ITEM_PATH, item))
            .and_then(|builder| builder.serve_at(MENU_PATH, menu))
            .ok()?;
        let (stop, stopped) = async_channel::bounded::<()>(1);
        let connecting = bus.connect(builder);
        let connection = Rc::new(RefCell::new(None));
        let cell = Rc::clone(&connection);
        bus.spawn(async move {
            let Ok(connected) = connecting.await else {
                return;
            };
            *cell.borrow_mut() = Some(connected.clone());
            let stopped = async move {
                let _ = stopped.recv().await;
            };
            future::or(register(&connected, &name), stopped).await;
            cell.borrow_mut().take();
            // 明着关：推连接的那件事拿着它推到关掉为止（见 `Bus::connect`），光丢掉引用名字还在。
            let _ = connected.close().await;
        });
        Some(Self {
            shown,
            connection,
            _stop: stop,
        })
    }

    /// 应用改了图标、说明、菜单：存下，告诉托盘哪样变了（它再来读）。
    fn update(&mut self, tray: Tray, bus: &Bus) {
        let mut shown = read(&self.shown);
        if shown.tray == tray {
            return;
        }
        let before = std::mem::replace(&mut shown.tray, tray);
        let now = &shown.tray;
        let mut signals = Vec::new();
        if (&before.icon_name, &before.icon) != (&now.icon_name, &now.icon) {
            signals.push("NewIcon");
        }
        if before.title != now.title {
            signals.push("NewTitle");
        }
        if before.tooltip != now.tooltip {
            signals.push("NewToolTip");
        }
        let status = (before.attention != now.attention).then(|| status(now).to_owned());
        let menu = (before.menu != now.menu).then(|| {
            shown.revision += 1;
            shown.revision
        });
        drop(shown);
        let Some(connection) = self.connection.borrow().clone() else {
            return;
        };
        bus.spawn(async move {
            for signal in signals {
                let _ = connection
                    .emit_signal(None::<&str>, ITEM_PATH, ITEM_INTERFACE, signal, &())
                    .await;
            }
            if let Some(status) = status {
                let _ = connection
                    .emit_signal(
                        None::<&str>,
                        ITEM_PATH,
                        ITEM_INTERFACE,
                        "NewStatus",
                        &status,
                    )
                    .await;
            }
            if let Some(revision) = menu {
                let _ = connection
                    .emit_signal(
                        None::<&str>,
                        MENU_PATH,
                        "com.canonical.dbusmenu",
                        "LayoutUpdated",
                        &(revision, 0i32),
                    )
                    .await;
            }
        });
    }
}

/// 向登记处报到；登记处换了主人（面板重启、后来才装上托盘）再报到。一直等着，直到托盘图标收掉。
async fn register(connection: &zbus::Connection, name: &str) {
    let Ok(bus) = zbus::fdo::DBusProxy::new(connection).await else {
        return;
    };
    let Ok(mut owners) = bus
        .receive_name_owner_changed_with_args(&[(0, WATCHER)])
        .await
    else {
        return;
    };
    loop {
        // 没有登记处（托盘没开、桌面不带托盘）时报不上：等它出现。
        let _ = connection
            .call_method(
                Some(WATCHER),
                WATCHER_PATH,
                Some(WATCHER),
                "RegisterStatusNotifierItem",
                &(name,),
            )
            .await;
        if owners.next().await.is_none() {
            return;
        }
    }
}

fn status(tray: &Tray) -> &'static str {
    match tray.attention {
        true => "NeedsAttention",
        false => "Active",
    }
}

/// 图标的几种大小：宽、高、像素。
type Pixmaps = Vec<(i32, i32, Vec<u8>)>;

/// 图标的像素：一张 ARGB32、网络字节序（大端）、不预乘透明度。
fn pixmap(image: Option<&Image>) -> Pixmaps {
    let Some(image) = image else {
        return Vec::new();
    };
    let pixels = straight_argb(image).flat_map(u32::to_be_bytes).collect();
    vec![(image.width() as i32, image.height() as i32, pixels)]
}

/// 托盘读的图标、说明，点了交回事件循环。
struct Item {
    app_id: String,
    shown: SharedTray,
    events: calloop::channel::Sender<FromBus>,
}

#[zbus::interface(name = "org.kde.StatusNotifierItem")]
impl Item {
    #[zbus(property)]
    fn category(&self) -> &str {
        "ApplicationStatus"
    }

    #[zbus(property)]
    fn id(&self) -> &str {
        &self.app_id
    }

    #[zbus(property)]
    fn title(&self) -> String {
        read(&self.shown).tray.title.clone()
    }

    #[zbus(property)]
    fn status(&self) -> &str {
        status(&read(&self.shown).tray)
    }

    #[zbus(property)]
    fn icon_name(&self) -> String {
        read(&self.shown).tray.icon_name.clone()
    }

    #[zbus(property)]
    fn icon_pixmap(&self) -> Pixmaps {
        pixmap(read(&self.shown).tray.icon.as_ref())
    }

    #[zbus(property)]
    /// 图标名、图标像素、标题、说明。
    fn tool_tip(&self) -> (String, Pixmaps, String, String) {
        let shown = read(&self.shown);
        let tray = &shown.tray;
        (
            tray.icon_name.clone(),
            pixmap(tray.icon.as_ref()),
            tray.title.clone(),
            tray.tooltip.clone(),
        )
    }

    /// 点图标是「打开」（[`TrayEvent::Activated`]），菜单另外右键弹。
    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn menu(&self) -> zbus::zvariant::ObjectPath<'static> {
        zbus::zvariant::ObjectPath::from_static_str_unchecked(MENU_PATH)
    }

    fn activate(&self, _x: i32, _y: i32) {
        let _ = self.events.send(FromBus::Tray(TrayEvent::Activated));
    }

    /// 中键：和点一下一样。
    fn secondary_activate(&self, x: i32, y: i32) {
        self.activate(x, y);
    }

    /// 托盘自己按 dbusmenu 弹菜单，这里不用做什么。
    fn context_menu(&self, _x: i32, _y: i32) {}

    fn scroll(&self, _delta: i32, _orientation: String) {}
}

#[cfg(test)]
mod tests {
    use super::pixmap;
    use tondo::Image;

    #[test]
    fn icon_pixels_go_out_as_straight_big_endian_argb() {
        let image = Image::from_rgba(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 128]).unwrap();
        let [(width, height, pixels)] = pixmap(Some(&image)).try_into().unwrap();
        assert_eq!((width, height), (2, 1));
        assert_eq!(&pixels[..4], [255, 255, 0, 0], "不透明的红");
        assert_eq!(&pixels[4..], [128, 0, 0, 255], "半透明的蓝，不预乘");
        assert!(pixmap(None).is_empty());
    }
}

/// 真经 D-Bus：沙盒的会话总线上假装托盘（登记处 + 读图标、菜单、点菜单的那一方），事件循环在测试线程上跑。
#[cfg(test)]
mod bus_tests {
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use futures_lite::future::block_on;
    use tondo::{Tray, TrayEvent, TrayItem};
    use zbus::zvariant::{OwnedValue, Value};

    use super::{sync, TrayService, MENU_PATH, WATCHER};
    use crate::bus::FromBus;

    fn tray(title: &str) -> Tray {
        Tray {
            icon_name: "folder".into(),
            icon: None,
            title: title.into(),
            tooltip: "后台在跑".into(),
            attention: false,
            menu: vec![
                TrayItem::Action {
                    id: 7,
                    label: "显示窗口".into(),
                    enabled: true,
                },
                TrayItem::Separator,
                TrayItem::Check {
                    id: 9,
                    label: "开机启动".into(),
                    checked: true,
                },
            ],
        }
    }

    /// 在会话总线上占登记处的名字，把报到的名字交回来。
    fn fake_watcher(registered: mpsc::Sender<String>) {
        std::thread::spawn(move || {
            block_on(async move {
                let connection = zbus::connection::Builder::session()
                    .unwrap()
                    .name(WATCHER)
                    .unwrap()
                    .build()
                    .await
                    .unwrap();
                let mut calls = zbus::MessageStream::from(&connection);
                while let Some(Ok(call)) = futures_lite::StreamExt::next(&mut calls).await {
                    let header = call.header();
                    if header.member().map(|member| member.as_str())
                        != Some("RegisterStatusNotifierItem")
                    {
                        continue;
                    }
                    let name: String = call.body().deserialize().unwrap();
                    let reply = zbus::message::Message::method_return(&header)
                        .unwrap()
                        .build(&())
                        .unwrap();
                    connection.send(&reply).await.unwrap();
                    registered.send(name).unwrap();
                }
            });
        });
        std::thread::sleep(Duration::from_millis(300));
    }

    /// 托盘那一方：读属性、要菜单、点一项、点图标，结果交回来。
    fn fake_host(name: String, done: mpsc::Sender<(String, usize, bool)>) {
        std::thread::spawn(move || {
            block_on(async move {
                let connection = zbus::Connection::session().await.unwrap();
                let item = zbus::Proxy::new(
                    &connection,
                    name.clone(),
                    "/StatusNotifierItem",
                    "org.kde.StatusNotifierItem",
                )
                .await
                .unwrap();
                let title: String = item.get_property("Title").await.unwrap();
                let menu = zbus::Proxy::new(&connection, name, MENU_PATH, "com.canonical.dbusmenu")
                    .await
                    .unwrap();
                type Layout = (
                    u32,
                    (
                        i32,
                        std::collections::HashMap<String, OwnedValue>,
                        Vec<OwnedValue>,
                    ),
                );
                let (_, (_, _, children)): Layout = menu
                    .call("GetLayout", &(0i32, -1i32, Vec::<String>::new()))
                    .await
                    .unwrap();
                let unknown: Vec<i32> = menu
                    .call(
                        "EventGroup",
                        &(vec![(3i32, "clicked", Value::from(""), 0u32)],),
                    )
                    .await
                    .unwrap();
                let () = item.call("Activate", &(0i32, 0i32)).await.unwrap();
                done.send((title, children.len(), unknown.is_empty()))
                    .unwrap();
            });
        });
    }

    #[test]
    #[ignore = "要会话总线，且上面没有真的托盘"]
    fn the_tray_registers_serves_its_menu_and_goes_away() {
        let (registered, registration) = mpsc::channel();
        fake_watcher(registered);
        let mut event_loop = calloop::EventLoop::<Vec<TrayEvent>>::try_new().unwrap();
        let bus = crate::bus::start(&event_loop.handle(), |seen: &mut Vec<_>, message| {
            if let FromBus::Tray(event) = message {
                seen.push(event);
            }
        })
        .unwrap();
        let mut service: Option<TrayService> = None;
        sync(&mut service, Some(tray("演示")), &bus, "tondo.demo");
        let mut seen = Vec::new();
        let run_until = |event_loop: &mut calloop::EventLoop<Vec<TrayEvent>>,
                         seen: &mut Vec<TrayEvent>,
                         done: &mut dyn FnMut(&Vec<TrayEvent>) -> bool| {
            let started = Instant::now();
            while !done(seen) && started.elapsed() < Duration::from_secs(5) {
                event_loop
                    .dispatch(Some(Duration::from_millis(20)), seen)
                    .unwrap();
            }
        };
        let mut name = None;
        run_until(&mut event_loop, &mut seen, &mut |_| {
            name = name.take().or_else(|| registration.try_recv().ok());
            name.is_some()
        });
        let name = name.expect("向登记处报到了");
        assert!(name.starts_with("org.kde.StatusNotifierItem-"), "{name}");
        let (done, results) = mpsc::channel();
        fake_host(name.clone(), done);
        let mut result = None;
        run_until(&mut event_loop, &mut seen, &mut |seen| {
            result = result.take().or_else(|| results.try_recv().ok());
            result.is_some() && seen.len() >= 2
        });
        assert_eq!(
            result,
            Some(("演示".to_owned(), 3, true)),
            "标题、三项菜单、点的那项认得"
        );
        assert_eq!(seen, [TrayEvent::Menu(9), TrayEvent::Activated]);
        sync(&mut service, None, &bus, "tondo.demo");
        let closing = Instant::now();
        run_until(&mut event_loop, &mut seen, &mut |_| {
            closing.elapsed() > Duration::from_millis(300)
        });
        let gone = block_on(async {
            let connection = zbus::Connection::session().await.unwrap();
            let bus = zbus::fdo::DBusProxy::new(&connection).await.unwrap();
            !bus.name_has_owner(name.as_str().try_into().unwrap())
                .await
                .unwrap()
        });
        assert!(gone, "不报了名字就没了，托盘收掉图标");
    }
}
