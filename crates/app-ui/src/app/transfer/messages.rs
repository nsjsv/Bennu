//! 文字弹窗：收到的文字，以及从传输记录里再打开的（收到的或发出的）。排队，
//! 一次弹一条（官方的接收页也是一次一条）。
//!
//! 服务入队后回 204，这里只管显示：复制、链接用浏览器打开、关掉看下一条。

use std::sync::Arc;

use crate::task::{launching, Task, UiTask};
use bennu_tondo::launch_errors::url_open_error_text;
use local_send::{DeviceInfo, TextLease};

use super::super::FileBrowser;
use super::history::{Direction, HistoryItem, HistoryResult, NewRecord};
use super::{NotificationOnScreen, TransferMessage};
use crate::model::Message;
use crate::ui_request::ClipboardTarget;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IncomingMessage {
    pub(crate) title: MessageTitle,
    pub(crate) text: Arc<str>,
    pub(super) lease: Option<TextLease>,
    /// 复制过：按钮变"已复制"。
    pub(crate) copied: bool,
    /// 在后台收到时发的通知：这条看完关掉时跟着收掉。
    pub(in crate::app) notification: Option<NotificationOnScreen>,
}

/// 弹窗标题：对方的名字（收藏里起过名的用收藏名）与收发方向。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MessageTitle {
    Received(String),
    Sent(String),
}

impl FileBrowser {
    /// 文字弹窗的唯一入口：排进队列；队列原来是空的就先清掉主窗口同层的输入状态。
    pub(super) fn show_message(&mut self, message: IncomingMessage) -> Task<Message> {
        let modal = if self.incoming_messages.is_empty() {
            self.prepare_transfer_modal()
        } else {
            Task::none()
        };
        self.incoming_messages.push_back(message);
        modal
    }

    pub(super) fn accept_incoming_message(
        &mut self,
        device: DeviceInfo,
        text: String,
        lease: TextLease,
    ) -> Task<Message> {
        let alias = self.transfer_device_name(&device);
        let history = self.record_history(vec![NewRecord {
            direction: Direction::Received,
            device: alias.clone(),
            item: HistoryItem::Text(text.clone()),
            result: HistoryResult::Done,
        }]);
        let (on_screen, notification) = self.notify_incoming_message(&alias, &text);
        let modal = self.show_message(IncomingMessage {
            title: MessageTitle::Received(alias),
            text: text.into(),
            lease: Some(lease),
            copied: false,
            notification: on_screen,
        });
        Task::batch([modal, notification, history])
    }

    pub(super) fn copy_incoming_message(&mut self) -> Task<Message> {
        let Some(message) = self.incoming_messages.front_mut() else {
            return Task::none();
        };
        message.copied = true;
        Task::write_clipboard(ClipboardTarget::Standard, message.text.to_string())
    }

    pub(super) fn open_incoming_message_link(&mut self) -> Task<Message> {
        let Some(link) = self
            .incoming_messages
            .front()
            .and_then(|message| message_link(&message.text))
        else {
            return Task::none();
        };
        let link = link.to_owned();
        launching(
            async move |token| {
                desktop_linux::open_url(&link, token.as_deref())
                    .await
                    .map_err(|error| url_open_error_text(&error))
            },
            |outcome| Message::Transfer(TransferMessage::IncomingMessageLinkFailed(outcome.err())),
        )
    }

    pub(in crate::app) fn close_incoming_message(&mut self) {
        self.incoming_messages.pop_front();
    }
}

/// 整段（去掉首尾空白）就是一个 http/https 链接才给"打开链接"（官方：没有空白、是
/// 绝对 URI）。只认 http/https：别人发来的 `file:`、`smb:` 之类不该一点就打开。
pub(crate) fn message_link(text: &str) -> Option<&str> {
    let candidate = text.trim();
    if candidate.contains(char::is_whitespace) {
        return None;
    }
    let url = url::Url::parse(candidate).ok()?;
    matches!(url.scheme(), "http" | "https").then_some(candidate)
}

#[cfg(test)]
mod tests;
