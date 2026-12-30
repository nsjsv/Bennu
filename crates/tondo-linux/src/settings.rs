//! 系统设置（桌面的设置门户 `org.freedesktop.portal.Settings`）：深浅、强调色、高对比、少动画在标准的外观命名
//! 空间里；字体缩放、双击间隔、光标闪烁各家桌面放在自己的命名空间（门户把各家桌面自己的设置转过来）。
//! 读一次、订阅变化，读到、变了都交回事件循环（D-Bus 怎么在事件循环上跑见 [`crate::bus`]）；连不上门户（没有会话
//! 总线、桌面没实现）就一直用默认值，不重连。
//!
//! 光标主题和大小不在这里：Wayland 上合成器画光标（cursor-shape-v1），没有时按环境变量；X11 按
//! `RESOURCE_MANAGER`。按键重复由合成器、X 服务器给，本来就跟着系统。

use std::collections::HashMap;
use std::time::Duration;

use calloop::channel::Sender;
use futures_lite::StreamExt;
use tondo::{Color, SystemSettings};
use zbus::zvariant::{OwnedValue, Value};

use crate::bus::{Bus, FromBus};

const SERVICE: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const INTERFACE: &str = "org.freedesktop.portal.Settings";
const APPEARANCE: &str = "org.freedesktop.appearance";
/// 字体缩放、光标闪烁在这里（gsettings 的桌面界面设置）。
const DESKTOP_INTERFACE: &str = "org.gnome.desktop.interface";
/// 双击间隔在这两处：gsettings 的鼠标设置，另一家桌面全局配置文件里的一组（光标闪烁也在这一组）。
const MOUSE: &str = "org.gnome.desktop.peripherals.mouse";
const GLOBALS: &str = "org.kde.kdeglobals.KDE";
const NAMESPACES: [&str; 4] = [APPEARANCE, DESKTOP_INTERFACE, MOUSE, GLOBALS];

/// 读着门户时手里的：认出来的设置，和各处要不要少动画。
#[derive(Clone, Copy, Default)]
struct Reading {
    settings: SystemSettings,
    motion: MotionOff,
}

/// 要不要少动画，桌面在三处说：标准的外观命名空间、gsettings 的动画开关、另一家桌面的动画快慢（0 是关）。只装了
/// 后两家之一的门户时标准的那处没有；都有时谁说关就关。
#[derive(Clone, Copy, Default)]
struct MotionOff {
    standard: bool,
    interface: bool,
    globals: bool,
}

/// 读系统设置、跟着变，读到、变了交回事件循环（[`FromBus::Settings`]）。连不上门户就算了，不重连。
pub(crate) fn watch(bus: &Bus) {
    let Ok(builder) = zbus::connection::Builder::session() else {
        return;
    };
    let sender = bus.sender.clone();
    let connecting = bus.connect(builder);
    bus.spawn(async move {
        let _ = follow(connecting.await, sender).await;
    });
}

/// 读一次，再一直等门户说哪个变了。
async fn follow(
    connection: zbus::Result<zbus::Connection>,
    sender: Sender<FromBus>,
) -> zbus::Result<()> {
    let connection = connection?;
    let proxy = zbus::Proxy::new(&connection, SERVICE, PATH, INTERFACE).await?;
    // 先订阅再读，读和订阅之间的改动不会丢。
    let mut changes = proxy.receive_signal("SettingChanged").await?;
    let all: HashMap<String, HashMap<String, OwnedValue>> =
        proxy.call("ReadAll", &(NAMESPACES.as_slice(),)).await?;
    let mut reading = Reading::default();
    for (namespace, values) in &all {
        for (key, value) in values {
            reading.apply(namespace, key, value);
        }
    }
    if sender.send(FromBus::Settings(reading.settings)).is_err() {
        return Ok(());
    }
    while let Some(message) = changes.next().await {
        let body = message.body();
        let Ok((namespace, key, value)) = body.deserialize::<(String, String, Value)>() else {
            continue;
        };
        let before = reading.settings;
        reading.apply(&namespace, &key, &value);
        let settings = reading.settings;
        if settings != before && sender.send(FromBus::Settings(settings)).is_err() {
            break;
        }
    }
    Ok(())
}

impl Reading {
    /// 门户里一个设置换进来；认不得的、值不对的不管。
    fn apply(&mut self, namespace: &str, key: &str, value: &Value) {
        let motion = &mut self.motion;
        match (namespace, key) {
            (APPEARANCE, "reduced-motion") => motion.standard = number(value) == Some(1),
            (DESKTOP_INTERFACE, "enable-animations") => {
                motion.interface = flag(value) == Some(false)
            }
            (GLOBALS, "AnimationDurationFactor") => motion.globals = decimal(value) == Some(0.0),
            _ => return apply(&mut self.settings, namespace, key, value),
        }
        self.settings.reduced_motion = motion.standard || motion.interface || motion.globals;
    }
}

/// 只看一处就定下来的设置。
fn apply(settings: &mut SystemSettings, namespace: &str, key: &str, value: &Value) {
    match (namespace, key) {
        // 0 没偏好、1 深色、2 浅色。
        (APPEARANCE, "color-scheme") => {
            settings.dark = match number(value) {
                Some(1) => Some(true),
                Some(2) => Some(false),
                _ => None,
            };
        }
        // 0 到 1 的 sRGB；范围外的是「没设」。
        (APPEARANCE, "accent-color") => {
            settings.accent = value
                .try_clone()
                .ok()
                .and_then(|value| value.downcast::<(f64, f64, f64)>().ok())
                .filter(|channels| {
                    [channels.0, channels.1, channels.2]
                        .iter()
                        .all(|channel| (0.0..=1.0).contains(channel))
                })
                .map(|(r, g, b)| Color::rgba(r as f32, g as f32, b as f32, 1.0));
        }
        (APPEARANCE, "contrast") => settings.high_contrast = number(value) == Some(1),
        (DESKTOP_INTERFACE, "text-scaling-factor") => {
            if let Ok(factor) = value.downcast_ref::<f64>() {
                settings.text_scale = (factor as f32).clamp(0.5, 3.0);
            }
        }
        (MOUSE, "double-click") | (GLOBALS, "DoubleClickInterval") => {
            if let Some(milliseconds) = number(value) {
                settings.double_click = Duration::from_millis(milliseconds.clamp(100, 2000));
            }
        }
        (DESKTOP_INTERFACE, "cursor-blink") => {
            if let Some(enabled) = flag(value) {
                settings.caret_blink.enabled = enabled;
            }
        }
        (DESKTOP_INTERFACE, "cursor-blink-time") => {
            if let Some(milliseconds) = number(value) {
                settings.caret_blink.cycle = Duration::from_millis(milliseconds.clamp(100, 2500));
            }
        }
        (DESKTOP_INTERFACE, "cursor-blink-timeout") => {
            if let Some(seconds) = number(value) {
                settings.caret_blink.timeout = Duration::from_secs(seconds.clamp(1, 3600));
            }
        }
        // 这一家只有一轮多久，0 是不闪。
        (GLOBALS, "CursorBlinkRate") => {
            if let Some(milliseconds) = number(value) {
                settings.caret_blink.enabled = milliseconds > 0;
                if milliseconds > 0 {
                    settings.caret_blink.cycle =
                        Duration::from_millis(milliseconds.clamp(100, 2500));
                }
            }
        }
        _ => {}
    }
}

/// 开关设置：gsettings 给布尔，配置文件转过来的是字符串。
fn flag(value: &Value) -> Option<bool> {
    let value = match value {
        Value::Value(inner) => inner,
        other => other,
    };
    match value {
        Value::Bool(enabled) => Some(*enabled),
        Value::Str(text) => text.trim().parse().ok(),
        _ => None,
    }
}

/// 整数设置：有的门户给 `u32`、`i32`，有的把配置文件里的字照原样给成字符串。
fn number(value: &Value) -> Option<u64> {
    let value = match value {
        Value::Value(inner) => inner,
        other => other,
    };
    match value {
        Value::U32(number) => Some(u64::from(*number)),
        Value::I32(number) => u64::try_from(*number).ok(),
        Value::Str(text) => text.trim().parse().ok(),
        _ => None,
    }
}

/// 小数设置：配置文件转过来的是字符串。
fn decimal(value: &Value) -> Option<f64> {
    let value = match value {
        Value::Value(inner) => inner,
        other => other,
    };
    match value {
        Value::F64(number) => Some(*number),
        Value::Str(text) => text.trim().parse().ok(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tondo::CaretBlink;

    fn applied(entries: &[(&str, &str, Value)]) -> SystemSettings {
        let mut reading = Reading::default();
        for (namespace, key, value) in entries {
            reading.apply(namespace, key, value);
        }
        reading.settings
    }

    #[test]
    fn animations_turned_off_in_any_desktop_are_off_whatever_order_they_are_read_in() {
        let off = [
            (APPEARANCE, "reduced-motion", Value::U32(1)),
            (DESKTOP_INTERFACE, "enable-animations", Value::Bool(false)),
            (GLOBALS, "AnimationDurationFactor", Value::Str("0".into())),
        ];
        let on = [
            (APPEARANCE, "reduced-motion", Value::U32(0)),
            (DESKTOP_INTERFACE, "enable-animations", Value::Bool(true)),
            (GLOBALS, "AnimationDurationFactor", Value::Str("0.5".into())),
        ];
        assert!(!applied(&on).reduced_motion);
        for one_off in off {
            let mut entries = on.clone().to_vec();
            entries.retain(|(namespace, _, _)| *namespace != one_off.0);
            entries.insert(0, one_off.clone());
            assert!(applied(&entries).reduced_motion, "{one_off:?}");
            entries.reverse();
            assert!(applied(&entries).reduced_motion, "{one_off:?}");
            // 又打开了就又有动画。
            entries.extend(on.clone());
            assert!(!applied(&entries).reduced_motion, "{one_off:?}");
        }
    }

    #[test]
    fn portal_values_map_onto_the_settings() {
        let settings = applied(&[
            (APPEARANCE, "color-scheme", Value::U32(1)),
            (APPEARANCE, "accent-color", Value::from((0.2, 0.4, 0.8))),
            (APPEARANCE, "contrast", Value::U32(1)),
            (APPEARANCE, "reduced-motion", Value::U32(1)),
            (DESKTOP_INTERFACE, "text-scaling-factor", Value::F64(1.25)),
            (MOUSE, "double-click", Value::I32(250)),
            (DESKTOP_INTERFACE, "cursor-blink-time", Value::I32(800)),
            (DESKTOP_INTERFACE, "cursor-blink-timeout", Value::I32(5)),
        ]);
        assert_eq!(settings.dark, Some(true));
        assert_eq!(settings.accent, Some(Color::rgba(0.2, 0.4, 0.8, 1.0)));
        assert!(settings.high_contrast && settings.reduced_motion);
        assert_eq!(settings.text_scale, 1.25);
        assert_eq!(settings.double_click, Duration::from_millis(250));
        assert_eq!(
            settings.caret_blink,
            CaretBlink {
                enabled: true,
                cycle: Duration::from_millis(800),
                timeout: Duration::from_secs(5),
            }
        );
    }

    #[test]
    fn either_desktop_can_turn_the_caret_blink_off() {
        let off = applied(&[(DESKTOP_INTERFACE, "cursor-blink", Value::Bool(false))]);
        assert!(!off.caret_blink.enabled);
        let off = applied(&[(GLOBALS, "CursorBlinkRate", Value::Str("0".into()))]);
        assert!(!off.caret_blink.enabled);
        let faster = applied(&[(GLOBALS, "CursorBlinkRate", Value::Str("600".into()))]);
        assert_eq!(
            (faster.caret_blink.enabled, faster.caret_blink.cycle),
            (true, Duration::from_millis(600))
        );
    }

    #[test]
    fn unknown_or_odd_values_leave_the_defaults() {
        let settings = applied(&[
            (APPEARANCE, "color-scheme", Value::U32(0)),
            // 门户说「没设强调色」时给范围外的值。
            (APPEARANCE, "accent-color", Value::from((-1.0, -1.0, -1.0))),
            (APPEARANCE, "something-new", Value::U32(7)),
            (
                DESKTOP_INTERFACE,
                "text-scaling-factor",
                Value::Str("big".into()),
            ),
            (GLOBALS, "DoubleClickInterval", Value::Str("50000".into())),
        ]);
        assert_eq!(settings.dark, None);
        assert_eq!(settings.accent, None);
        assert_eq!(settings.text_scale, 1.0);
        assert_eq!(
            settings.double_click,
            Duration::from_millis(2000),
            "离谱的值夹在合理范围里"
        );
    }

    /// 在会话总线上假装设置门户（另一条连接、另一个线程）：`ReadAll` 给深色、少动画、字放大，0.3 秒后说换成
    /// 了浅色。
    fn fake_portal() {
        std::thread::spawn(|| {
            futures_lite::future::block_on(async {
                let connection = zbus::connection::Builder::session()
                    .unwrap()
                    .name(SERVICE)
                    .unwrap()
                    .build()
                    .await
                    .unwrap();
                let mut calls = zbus::MessageStream::from(&connection);
                while let Some(Ok(call)) = calls.next().await {
                    let header = call.header();
                    if header.member().map(|member| member.as_str()) != Some("ReadAll") {
                        continue;
                    }
                    let all = HashMap::from([
                        (
                            APPEARANCE,
                            HashMap::from([
                                ("color-scheme", Value::U32(1)),
                                ("reduced-motion", Value::U32(1)),
                            ]),
                        ),
                        (
                            DESKTOP_INTERFACE,
                            HashMap::from([("text-scaling-factor", Value::F64(1.25))]),
                        ),
                    ]);
                    let reply = zbus::message::Message::method_return(&header)
                        .unwrap()
                        .build(&(all,))
                        .unwrap();
                    connection.send(&reply).await.unwrap();
                    std::thread::sleep(Duration::from_millis(300));
                    let change = (APPEARANCE, "color-scheme", Value::U32(2));
                    connection
                        .emit_signal(None::<&str>, PATH, INTERFACE, "SettingChanged", &change)
                        .await
                        .unwrap();
                }
            });
        });
        // 等它在总线上占好名字。
        std::thread::sleep(Duration::from_millis(500));
    }

    /// 真的经 D-Bus 读、跟着变：读到一次，再收到一次变化，都在事件循环的线程上，D-Bus 不多开线程。要会话
    /// 总线，上面没有真的设置门户（沙盒里就是）：真的门户会抢不到名字。假装的门户跑到进程结束，和别的假装门户的
    /// 测试占同一个名字：一个测试一次（`--exact` 按全名跑）。
    #[test]
    #[ignore = "要会话总线，且上面没有真的设置门户"]
    fn the_portal_is_read_and_followed_on_the_event_loop() {
        fake_portal();
        let threads = || std::fs::read_dir("/proc/self/task").unwrap().count();
        let mut event_loop = calloop::EventLoop::<Vec<SystemSettings>>::try_new().unwrap();
        let _bus = crate::bus::start(&event_loop.handle(), |seen: &mut Vec<_>, message| {
            if let FromBus::Settings(settings) = message {
                seen.push(settings);
            }
        })
        .unwrap();
        let before = threads();
        let mut seen = Vec::new();
        let started = std::time::Instant::now();
        while seen.len() < 2 && started.elapsed() < Duration::from_secs(5) {
            event_loop
                .dispatch(Some(Duration::from_millis(50)), &mut seen)
                .unwrap();
        }
        assert_eq!(seen.len(), 2, "{seen:?}");
        assert_eq!((seen[0].dark, seen[0].reduced_motion), (Some(true), true));
        assert_eq!(seen[0].text_scale, 1.25);
        assert_eq!(seen[1].dark, Some(false), "跟着变");
        println!("线程：{before} → {}", threads());
    }

    #[test]
    fn values_wrapped_twice_by_old_portals_still_read() {
        let wrapped = Value::Value(Box::new(Value::U32(2)));
        assert_eq!(
            applied(&[(APPEARANCE, "color-scheme", wrapped)]).dark,
            Some(false)
        );
    }
}
