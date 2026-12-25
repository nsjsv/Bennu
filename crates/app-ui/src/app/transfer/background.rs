//! 主窗口关了以后的传输：正在传的传完、通知一声再退出。没有窗口能回答了，所以新来的不收；也没人看得见、能取消，
//! 所以不无限等。

use std::time::{Duration, Instant};

use local_send::ReceiveEvent;

use super::super::FileBrowser;
use super::direct_send::{DirectSendFailure, DirectSendOutcome, DirectSendPhase};
use super::link_receive::LinkReceiveMessage;
use super::TransferMessage;
use crate::commands::publish_desktop_notification_command;
use crate::model::Message;
use crate::task::Task;

/// 对方这么久一点动静都没有就不等了：等人点「接受」最多也就这么久。
const QUIET_LIMIT: Duration = local_send::CONFIRM_TIMEOUT;
/// 不等了以后，给取消留的时间：停下正在写的、删掉半截、告诉对方。
const WRAP_UP_TIME: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BackgroundWait {
    /// 看看是不是太久没动静了。
    Checked,
    /// 已经通知用户不等了：全部取消。
    GivenUp,
    /// 取消也没有回音：当它们没了，好退出。
    Abandoned,
}

fn after(delay: Duration, step: BackgroundWait) -> Task<Message> {
    Task::perform(async move { tokio::time::sleep(delay).await }, move |()| {
        Message::Transfer(TransferMessage::Background(step))
    })
}

impl FileBrowser {
    /// 主窗口关了：还没答的请求、停着等 PIN 的发送都没人能答了，算拒绝、取消。
    pub(in crate::app) fn leave_transfers_to_background(&mut self) -> Task<Message> {
        self.incoming_transfers.clear();
        if let Some(runtime) = &self.transfer_runtime {
            runtime.handle.refuse_new_requests();
        }
        let waiting_for_pin: Vec<u64> = self
            .transfer_tasks
            .sends_mut()
            .filter(|(_, send)| matches!(send.phase, DirectSendPhase::NeedsPin { .. }))
            .map(|(id, _)| id)
            .collect();
        let records: Vec<_> = waiting_for_pin
            .into_iter()
            .filter_map(|id| self.cancel_send(id))
            .collect();
        self.transfer_tasks.heard_at = Some(Instant::now());
        Task::batch(records)
    }

    pub(in crate::app) fn watch_background_transfers(&self) -> Task<Message> {
        if self.transfer_tasks.has_unfinished() {
            after(QUIET_LIMIT, BackgroundWait::Checked)
        } else {
            Task::none()
        }
    }

    /// 后台时又开了窗口。
    pub(in crate::app) fn take_new_transfers_again(&self) {
        if let Some(runtime) = &self.transfer_runtime {
            runtime.handle.take_new_requests();
        }
    }

    pub(in crate::app) fn accept_background_transfer(
        &mut self,
        message: TransferMessage,
    ) -> Task<Message> {
        let message = match message {
            TransferMessage::Background(step) => return self.accept_background_wait(step),
            // 没有窗口能输了。
            TransferMessage::DirectSendFinished {
                task,
                alias,
                outcome: DirectSendOutcome::PinRequired | DirectSendOutcome::WrongPin,
            } => TransferMessage::DirectSendFinished {
                task,
                alias,
                outcome: DirectSendOutcome::Failed(DirectSendFailure::PinUnanswered),
            },
            message @ (TransferMessage::DirectSendProgress { .. }
            | TransferMessage::DirectSendFinished { .. }
            | TransferMessage::BatchProgress { .. }
            | TransferMessage::BatchPrepared { .. }
            | TransferMessage::HistorySaved(_)
            | TransferMessage::LinkReceive(LinkReceiveMessage::Event { .. })
            | TransferMessage::ReceiveEvent(
                ReceiveEvent::RequestAccepted { .. }
                | ReceiveEvent::ReceiveProgress { .. }
                | ReceiveEvent::ReceiveFinished { .. },
            )) => message,
            // 界面发的、找设备的：窗口关了都不算数。
            _ => return Task::none(),
        };
        self.transfer_tasks.heard_at = Some(Instant::now());
        self.handle_transfer_message(message)
    }

    fn accept_background_wait(&mut self, step: BackgroundWait) -> Task<Message> {
        match step {
            BackgroundWait::Checked => {
                if !self.transfer_tasks.has_unfinished() {
                    return Task::none();
                }
                let quiet = self
                    .transfer_tasks
                    .heard_at
                    .expect("关窗口时就记下了")
                    .elapsed();
                match QUIET_LIMIT.checked_sub(quiet) {
                    Some(left) if !left.is_zero() => after(left, BackgroundWait::Checked),
                    _ => publish_desktop_notification_command(
                        tr!("Transfer stopped"),
                        tr!(
                            "The other device did not respond for %1 minutes.",
                            QUIET_LIMIT.as_secs() / 60
                        ),
                    )
                    .chain(Task::done(Message::Transfer(
                        TransferMessage::Background(BackgroundWait::GivenUp),
                    ))),
                }
            }
            BackgroundWait::GivenUp => {
                let mut endings: Vec<_> = self
                    .transfer_tasks
                    .unfinished()
                    .into_iter()
                    .map(|id| self.cancel_transfer_task(id))
                    .collect();
                endings.push(after(WRAP_UP_TIME, BackgroundWait::Abandoned));
                Task::batch(endings)
            }
            BackgroundWait::Abandoned => {
                self.transfer_tasks.forget_unfinished();
                Task::none()
            }
        }
    }
}

#[cfg(test)]
#[path = "background_tests.rs"]
mod tests;
