//! 带按钮、能收回、点了有回应的桌面通知：直接走 `org.freedesktop.Notifications`（`notify-send`
//! 收不回通知，也拿不到激活令牌）。

use std::collections::HashMap;
use std::future::Future;
use std::time::Duration;

use futures_util::StreamExt;
use thiserror::Error;
use zbus::zvariant::Value;

use crate::desktop_notifications::{
    escape_xdg_markup, NOTIFICATION_APP_NAME, NOTIFICATION_ICON_NAME,
};

const NOTIFICATIONS_BUS_NAME: &str = "org.freedesktop.Notifications";
const NOTIFICATIONS_OBJECT_PATH: &str = "/org/freedesktop/Notifications";
const NOTIFICATIONS_INTERFACE: &str = "org.freedesktop.Notifications";

/// 点通知本身的动作名（规范规定的），它的按钮文字不显示。
const DEFAULT_ACTION_KEY: &str = "default";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotificationAction {
    /// 点了通知本身。
    Open,
    Accept,
    Reject,
    Verify,
}

impl NotificationAction {
    const ALL: [Self; 4] = [Self::Open, Self::Accept, Self::Reject, Self::Verify];

    fn key(self) -> &'static str {
        match self {
            Self::Open => DEFAULT_ACTION_KEY,
            Self::Accept => "accept",
            Self::Reject => "reject",
            Self::Verify => "verify",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionableNotification {
    pub summary: String,
    pub body: String,
    /// 除了点通知本身以外的按钮和上面的字。通知服务不支持按钮时发没有按钮的。
    pub buttons: Vec<(NotificationAction, String)>,
    /// 过这么久通知服务自己收掉；`None` = 按它的默认。
    pub expires_after: Option<Duration>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationChoice {
    pub action: NotificationAction,
    /// 通知服务给的激活令牌：凭它把窗口提到前面。
    pub activation_token: Option<String>,
}

#[derive(Debug, Error)]
pub enum NotificationError {
    #[error("desktop notification service: {0}")]
    Bus(#[from] zbus::Error),
    #[error("the desktop notification service connection closed")]
    Disconnected,
}

/// 发一条通知，等到用户点了它（`Some`）、或者它没了（`None`：划掉、过期、`withdrawn`
/// 完成后这边收掉）。划掉不算任何回答。
pub async fn show_actionable_notification(
    notification: ActionableNotification,
    withdrawn: impl Future<Output = ()> + Send,
) -> Result<Option<NotificationChoice>, NotificationError> {
    let connection = zbus::Connection::session().await?;
    show_on(&connection, notification, withdrawn).await
}

async fn show_on(
    connection: &zbus::Connection,
    notification: ActionableNotification,
    withdrawn: impl Future<Output = ()> + Send,
) -> Result<Option<NotificationChoice>, NotificationError> {
    let service = zbus::Proxy::new(
        connection,
        NOTIFICATIONS_BUS_NAME,
        NOTIFICATIONS_OBJECT_PATH,
        NOTIFICATIONS_INTERFACE,
    )
    .await?;
    // 发之前就订上：点得再快也漏不掉。几种信号走同一条流，先后不乱（令牌在动作之前到）。
    let mut signals = service.receive_all_signals().await?;
    let capabilities: Vec<String> = service.call("GetCapabilities", &()).await?;
    let supports = |wanted: &str| capabilities.iter().any(|name| name == wanted);

    let mut actions: Vec<&str> = Vec::new();
    if supports("actions") {
        actions.extend([DEFAULT_ACTION_KEY, ""]);
        for (action, label) in &notification.buttons {
            actions.extend([action.key(), label.as_str()]);
        }
    }
    let body = if supports("body-markup") {
        escape_xdg_markup(&notification.body)
    } else {
        notification.body.clone()
    };
    let hints = HashMap::from([("desktop-entry", Value::from(NOTIFICATION_ICON_NAME))]);
    // -1 是规范里的「按服务的默认」。
    let expire_timeout: i32 = notification.expires_after.map_or(-1, |after| {
        i32::try_from(after.as_millis()).expect("通知时限远小于 i32 毫秒")
    });
    let id: u32 = service
        .call(
            "Notify",
            &(
                NOTIFICATION_APP_NAME,
                0u32,
                NOTIFICATION_ICON_NAME,
                notification.summary.as_str(),
                body.as_str(),
                actions,
                hints,
                expire_timeout,
            ),
        )
        .await?;

    let mut activation_token = None;
    let mut withdrawn = std::pin::pin!(withdrawn);
    loop {
        let signal = tokio::select! {
            () = &mut withdrawn => {
                service.call::<_, _, ()>("CloseNotification", &id).await?;
                return Ok(None);
            }
            signal = signals.next() => signal.ok_or(NotificationError::Disconnected)?,
        };
        let header = signal.header();
        match header.member().map(|member| member.as_str()) {
            Some("ActivationToken") => {
                let (signaled, token): (u32, String) = signal.body().deserialize()?;
                if signaled == id {
                    activation_token = Some(token);
                }
            }
            Some("ActionInvoked") => {
                let (signaled, key): (u32, String) = signal.body().deserialize()?;
                let action = NotificationAction::ALL
                    .into_iter()
                    .find(|action| action.key() == key);
                // 别的通知的、不认得的动作名（通知服务自己加的）都不算回答。
                if let Some(action) = action.filter(|_| signaled == id) {
                    return Ok(Some(NotificationChoice {
                        action,
                        activation_token,
                    }));
                }
            }
            Some("NotificationClosed") => {
                let (signaled, _reason): (u32, u32) = signal.body().deserialize()?;
                if signaled == id {
                    return Ok(None);
                }
            }
            // 同一接口上以后加的别的信号和这条通知无关。
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
