//! 系统深浅色偏好：读自桌面 portal 的 `org.freedesktop.appearance` `color-scheme`，
//! 并跟着系统设置实时变。主程序和文件选择对话框
//! 都从这里读，所以两个进程同时换色。图标主题也从 portal 读，同样跟着变。
//!
//! 系统强调色不读：默认配色是固定的黑白灰，出名配色用自己的强调色（2026-11-10 决定）。

use std::sync::Arc;

use futures_util::{stream, Stream, StreamExt};
use zbus::zvariant::{OwnedValue, Value};

use crate::icon_theme::IconTheme;

const APPEARANCE_NAMESPACE: &str = "org.freedesktop.appearance";
const COLOR_SCHEME_KEY: &str = "color-scheme";
/// portal 规范：`color-scheme` 0 = 没偏好、1 = 深色、2 = 浅色。
const PREFERS_DARK: u32 = 1;
/// 图标主题不在标准的外观命名空间里：GNOME 系的 portal（niri、Hyprland 等也多用它）转发
/// gsettings，KDE 的 portal 转发 kdeglobals，各自一个键。
const ICON_THEME_SETTINGS: [SettingKey; 2] = [
    ("org.gnome.desktop.interface", "icon-theme"),
    ("org.kde.kdeglobals.Icons", "Theme"),
];

#[zbus::proxy(
    interface = "org.freedesktop.portal.Settings",
    default_service = "org.freedesktop.portal.Desktop",
    default_path = "/org/freedesktop/portal/desktop"
)]
trait PortalSettings {
    fn read_one(&self, namespace: &str, key: &str) -> zbus::Result<OwnedValue>;

    /// 老 portal（没有 `ReadOne`）只有它，返回值多包一层 variant。
    fn read(&self, namespace: &str, key: &str) -> zbus::Result<OwnedValue>;

    #[zbus(signal)]
    fn setting_changed(&self, namespace: &str, key: &str, value: Value<'_>) -> zbus::Result<()>;
}

/// 系统是否偏好深色：第一项是当前值，之后系统每切换一次出一项。连不上 portal（没有
/// 会话总线、桌面没实现 Settings）时只出一项 `false`（浅色）就结束，不重连。
pub fn portal_prefers_dark_changes() -> impl Stream<Item = bool> + Send + 'static {
    setting_changes(&[(APPEARANCE_NAMESPACE, COLOR_SCHEME_KEY)], |values| {
        values
            .first()
            .is_some_and(|value| value_prefers_dark(value))
    })
}

/// 用户选的图标主题：第一项是现在的，之后每换一次出一项。连不上 portal、桌面没告诉的只有各主题共同的上级，
/// 结束和不重连同上。
pub fn icon_theme_changes() -> impl Stream<Item = Arc<IconTheme>> + Send + 'static {
    setting_changes(&ICON_THEME_SETTINGS, |values| {
        values.iter().find_map(|value| text_value(value))
    })
    .then(|name| async move { Arc::new(load_icon_theme(name).await) })
}

/// 用户现在选的图标主题，用一次的读它。
pub async fn icon_theme() -> IconTheme {
    let name = match connect().await {
        Some((proxy, _changes)) => read_settings(&proxy, &ICON_THEME_SETTINGS)
            .await
            .iter()
            .find_map(|value| text_value(value)),
        None => None,
    };
    load_icon_theme(name).await
}

async fn load_icon_theme(name: Option<String>) -> IconTheme {
    tokio::task::spawn_blocking(move || IconTheme::load(name.as_deref()))
        .await
        .expect("读主题不会 panic")
}

type SettingKey = (&'static str, &'static str);

/// `settings` 里桌面有的那些值合成的一样东西：先出现在的，之后变了才出。
fn setting_changes<T: Clone + PartialEq + Send + 'static>(
    settings: &'static [SettingKey],
    combined: fn(&[OwnedValue]) -> T,
) -> impl Stream<Item = T> + Send + 'static {
    stream::unfold(WatchState::Connecting, move |state| async move {
        match state {
            WatchState::Connecting => match connect().await {
                None => Some((combined(&[]), WatchState::Finished)),
                Some((proxy, changes)) => {
                    let current = combined(&read_settings(&proxy, settings).await);
                    let next = WatchState::Watching {
                        proxy,
                        changes: Box::new(changes),
                        last: current.clone(),
                    };
                    Some((current, next))
                }
            },
            WatchState::Watching {
                proxy,
                mut changes,
                last,
            } => loop {
                let signal = changes.next().await?;
                if !concerns(&signal, settings) {
                    continue;
                }
                let current = combined(&read_settings(&proxy, settings).await);
                if current != last {
                    let next = WatchState::Watching {
                        proxy,
                        changes,
                        last: current.clone(),
                    };
                    return Some((current, next));
                }
            },
            WatchState::Finished => None,
        }
    })
}

enum WatchState<T> {
    Connecting,
    Watching {
        proxy: PortalSettingsProxy<'static>,
        /// 装箱：信号流比另外两种状态大几百字节。
        changes: Box<SettingChangedStream>,
        last: T,
    },
    Finished,
}

/// 别的设置、读不懂的信号不算。
fn concerns(signal: &SettingChanged, settings: &[SettingKey]) -> bool {
    signal
        .args()
        .is_ok_and(|args| settings.contains(&(args.namespace, args.key)))
}

async fn connect() -> Option<(PortalSettingsProxy<'static>, SettingChangedStream)> {
    let connection = zbus::Connection::session()
        .await
        .inspect_err(|error| tracing::info!(%error, "no session bus; using the default look"))
        .ok()?;
    let proxy = PortalSettingsProxy::new(&connection).await.ok()?;
    // 先订阅再读，读和订阅之间的改动不会丢。
    let changes = proxy
        .receive_setting_changed()
        .await
        .inspect_err(|error| tracing::info!(%error, "settings portal is unavailable"))
        .ok()?;
    Some((proxy, changes))
}

/// 桌面没有的那几个跳过。
async fn read_settings(
    proxy: &PortalSettingsProxy<'_>,
    settings: &[SettingKey],
) -> Vec<OwnedValue> {
    let mut values = Vec::new();
    for (namespace, key) in settings {
        values.extend(read_setting(proxy, namespace, key).await);
    }
    values
}

/// 没设置、portal 不认识这个键：`None`。
async fn read_setting(
    proxy: &PortalSettingsProxy<'_>,
    namespace: &str,
    key: &str,
) -> Option<OwnedValue> {
    match proxy.read_one(namespace, key).await {
        Ok(value) => Some(value),
        Err(zbus::Error::MethodError(name, _, _))
            if name.as_str() == "org.freedesktop.DBus.Error.UnknownMethod" =>
        {
            proxy.read(namespace, key).await.ok()
        }
        Err(_) => None,
    }
}

/// `Read` 的返回值多包了一层 variant。
fn unwrapped<'a>(value: &'a Value<'a>) -> &'a Value<'a> {
    match value {
        Value::Value(inner) => inner,
        value => value,
    }
}

fn value_prefers_dark(value: &Value<'_>) -> bool {
    u32::try_from(unwrapped(value)).is_ok_and(|scheme| scheme == PREFERS_DARK)
}

/// 非空的字符串值。
fn text_value(value: &Value<'_>) -> Option<String> {
    let text = <&str>::try_from(unwrapped(value)).ok()?;
    (!text.is_empty()).then(|| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_explicit_dark_preference_means_dark() {
        assert!(value_prefers_dark(&Value::U32(1)));
        assert!(!value_prefers_dark(&Value::U32(0)));
        assert!(!value_prefers_dark(&Value::U32(2)));
        assert!(!value_prefers_dark(&Value::Str("dark".into())));
    }

    #[test]
    fn icon_theme_names_are_non_empty_strings_from_either_read_method() {
        assert_eq!(
            text_value(&Value::Str("Papirus".into())).as_deref(),
            Some("Papirus")
        );
        assert_eq!(
            text_value(&Value::Value(Box::new(Value::Str("breeze".into())))).as_deref(),
            Some("breeze")
        );
        assert_eq!(text_value(&Value::Str("".into())), None);
        assert_eq!(text_value(&Value::U32(1)), None);
    }

    #[test]
    fn values_from_the_old_read_method_are_unwrapped_once() {
        assert!(value_prefers_dark(&Value::Value(Box::new(Value::U32(1)))));
        assert!(!value_prefers_dark(&Value::Value(Box::new(Value::U32(2)))));
    }
}
