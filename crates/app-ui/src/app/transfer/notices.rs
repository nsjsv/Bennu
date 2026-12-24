//! 在后台时的传输通知：收到请求、收到文字、收完发完。点了、按了按钮回到这里；通知被划掉什么都不做。

use std::path::PathBuf;
use std::sync::Arc;

use desktop_linux::{
    ActionableNotification, NotificationAction, NotificationChoice, NotificationError,
};
use tokio_util::sync::{CancellationToken, DropGuard};

use super::super::FileBrowser;
use super::{
    DirectSendPhase, DirectSendState, IncomingStep, IncomingTransferConfirmation, SenderTrust,
    TransferMessage,
};
use crate::commands::publish_desktop_notification_command;
use crate::model::Message;
use crate::task::Task;
use bennu_localization::format_file_size;

/// 通知里放多少字：够认出是哪段，不把长文整段塞进通知。
const MESSAGE_PREVIEW_CHARS: usize = 100;

/// 发出去的一条通知；最后一份丢掉时收掉它。
#[derive(Debug, Clone)]
pub(crate) struct NotificationOnScreen(Arc<DropGuard>);

impl PartialEq for NotificationOnScreen {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for NotificationOnScreen {}

/// 通知说的是哪件事。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NoticeSubject {
    Request { session_id: String },
    Message,
}

fn post(
    subject: NoticeSubject,
    notification: ActionableNotification,
) -> (NotificationOnScreen, Task<Message>) {
    let withdraw = CancellationToken::new();
    let withdrawn = withdraw.clone().cancelled_owned();
    let command = Task::perform(
        async move {
            desktop_linux::show_actionable_notification(notification, withdrawn)
                .await
                .map_err(|error: NotificationError| error.to_string())
        },
        move |outcome| {
            Message::Transfer(TransferMessage::NotificationAnswered {
                subject: subject.clone(),
                outcome,
            })
        },
    );
    (
        NotificationOnScreen(Arc::new(withdraw.drop_guard())),
        command,
    )
}

/// 发完了怎么说（标题、正文）。取消的不说；文字一下就到，只说没发成的。
pub(super) fn send_notice(send: &DirectSendState, device: &str) -> Option<(String, String)> {
    let could_not_send = tr!("Could not send to %1", device);
    match &send.phase {
        DirectSendPhase::Finished { .. } if send.is_text() => None,
        DirectSendPhase::Finished {
            sent: 0, failed, ..
        } => Some((could_not_send, tr!("%1 file(s) failed", failed.len()))),
        DirectSendPhase::Finished { sent, failed, .. } => Some((
            tr!("Files sent"),
            if failed.is_empty() {
                tr!("Sent %1 file(s) to %2.", sent, device)
            } else {
                tr!(
                    "Sent %1 file(s) to %2, %3 failed.",
                    sent,
                    device,
                    failed.len()
                )
            },
        )),
        DirectSendPhase::Failed(failure) => Some((could_not_send, failure.message())),
        DirectSendPhase::Checking
        | DirectSendPhase::Sending
        | DirectSendPhase::NeedsPin { .. }
        | DirectSendPhase::Canceling
        | DirectSendPhase::Canceled => None,
    }
}

impl FileBrowser {
    /// 在后台时发一条：谁、几个文件、多大，能直接接受、拒绝、去验证。
    pub(super) fn notify_incoming_request(
        &self,
        incoming: &mut IncomingTransferConfirmation,
    ) -> Task<Message> {
        if self.application_has_focus() {
            return Task::none();
        }
        let bytes = incoming
            .files
            .iter()
            // 大小是对方自报的。
            .fold(0u64, |total, file| total.saturating_add(file.size));
        let mut body = format_file_size(bytes);
        if self.sender_trust(&incoming.device) == SenderTrust::FingerprintChanged {
            body.push('\n');
            body.push_str(&tr!("Fingerprint differs from the one you verified."));
        }
        let mut buttons = vec![
            (NotificationAction::Accept, tr!("Accept")),
            (NotificationAction::Reject, tr!("Decline")),
        ];
        if incoming.verification.is_some() {
            buttons.push((NotificationAction::Verify, tr!("Verify device")));
        }
        let (on_screen, command) = post(
            NoticeSubject::Request {
                session_id: incoming.session_id.clone(),
            },
            ActionableNotification {
                summary: tr!(
                    "%1 wants to send %2 item(s)",
                    self.transfer_device_name(&incoming.device),
                    incoming.files.len()
                ),
                body,
                buttons,
                expires_after: Some(local_send::CONFIRM_TIMEOUT),
            },
        );
        incoming.notification = Some(on_screen);
        command
    }

    pub(super) fn notify_incoming_message(
        &self,
        sender: &str,
        text: &str,
    ) -> (Option<NotificationOnScreen>, Task<Message>) {
        if self.application_has_focus() {
            return (None, Task::none());
        }
        let (on_screen, command) = post(
            NoticeSubject::Message,
            ActionableNotification {
                summary: tr!("%1 sent a message", sender),
                body: text.chars().take(MESSAGE_PREVIEW_CHARS).collect(),
                buttons: Vec::new(),
                expires_after: None,
            },
        );
        (Some(on_screen), command)
    }

    /// 接收完成桌面通知：仅在应用整体后台时发布（与文件任务通知同一门控）。
    pub(super) fn notify_transfer_receive_finished(
        &self,
        saved_paths: Vec<PathBuf>,
        failed: Vec<(String, String)>,
    ) -> Task<Message> {
        // 前台不通知；空会话（无成功也无失败）同样静默。
        if self.application_has_focus() || (saved_paths.is_empty() && failed.is_empty()) {
            return Task::none();
        }
        let summary = tr!("Files received");
        let body = if failed.is_empty() {
            tr!("Received %1 file(s).", saved_paths.len())
        } else {
            tr!(
                "Received %1 file(s), %2 failed.",
                saved_paths.len(),
                failed.len()
            )
        };
        publish_desktop_notification_command(summary, body)
    }

    /// 发送完成的桌面通知，和接收的同一个门槛。
    pub(super) fn notify_send_finished(&self, id: u64) -> Task<Message> {
        if self.application_has_focus() {
            return Task::none();
        }
        let notice = self
            .transfer_tasks
            .send(id)
            .and_then(|send| send_notice(send, &self.transfer_device_name(&send.target)));
        match notice {
            Some((summary, body)) => publish_desktop_notification_command(summary, body),
            None => Task::none(),
        }
    }

    pub(super) fn accept_notification_answer(
        &mut self,
        subject: NoticeSubject,
        outcome: Result<Option<NotificationChoice>, String>,
    ) -> Task<Message> {
        let choice = match outcome {
            Ok(Some(choice)) => choice,
            Ok(None) => return Task::none(),
            Err(error) => return self.accept_desktop_notification_published(Err(error)),
        };
        let session_id = match subject {
            NoticeSubject::Request { session_id } => session_id,
            NoticeSubject::Message => return self.raise_main_window(choice.activation_token),
        };
        match choice.action {
            NotificationAction::Accept => self.confirm_incoming_transfer(&session_id, true),
            NotificationAction::Reject => self.confirm_incoming_transfer(&session_id, false),
            NotificationAction::Open | NotificationAction::Verify => {
                self.bring_up_verification(&session_id);
                self.raise_main_window(choice.activation_token)
            }
        }
    }

    /// 通知指的那个请求排到最前面、停在对照那一步（没法验证的停在请求本身）。
    fn bring_up_verification(&mut self, session_id: &str) {
        let Some(at) = self.incoming_transfer_at(session_id) else {
            return;
        };
        let mut incoming = self.incoming_transfers.remove(at).expect("刚找到它");
        if incoming.verification.is_some() {
            incoming.step = IncomingStep::Verify;
        }
        self.incoming_transfers.push_front(incoming);
    }
}

#[cfg(test)]
mod tests;
