//! 同一台电脑同一个用户只能有一个 Bennu 进程开 LocalSend 接收（见 [`crate::sole_process`]）。拿到锁的进程
//! 收；其它进程只发不收、不露面，收的那个退出时接手。
//!
//! 不用"端口被占了就当别人在收"：被别的程序占了要照样报错。

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::sole_process::{sole_process_subscription, SoleProcessLock};
use crate::subscription::Subscription;
use crate::task::Task;

use super::super::FileBrowser;
use super::TransferMessage;
use crate::model::Message;

const RECEIVER_LOCK_FILE_NAME: &str = "localsend-receiver.lock";
/// 接手时最多等前一个进程关掉接收端口多久：它退出时锁和端口先后放掉，正常只差几毫秒。
const PORT_RELEASE_WAIT: Duration = Duration::from_secs(2);
const PORT_RELEASE_POLL: Duration = Duration::from_millis(50);

/// 这个进程在 LocalSend 接收上的角色。
#[derive(Debug)]
pub(crate) enum ReceiverRole {
    /// 还没争过（服务还没启动过）。
    Unclaimed,
    /// 这个进程负责接收：拿着锁直到进程退出。锁文件打不开时没有锁，照旧自己收（同时开两个
    /// 进程会报端口被占用）。
    Receiving { _lock: Option<Arc<SoleProcessLock>> },
    /// 别的 Bennu 进程在收：只发不收、不露面，等那个进程退出后接手。
    Standby,
}

impl ReceiverRole {
    /// 不等：锁在别人手里就先只发不收，由 `receiver_lock_subscription` 接着等。
    fn claim() -> Self {
        match SoleProcessLock::try_take(RECEIVER_LOCK_FILE_NAME) {
            Ok(Some(lock)) => Self::Receiving {
                _lock: Some(Arc::new(lock)),
            },
            Ok(None) => Self::Standby,
            Err(error) => {
                tracing::warn!(
                    target: "app_ui::transfer",
                    event = "localsend_receiver_lock_unavailable",
                    %error,
                    "could not use the LocalSend receiver lock; receiving without it"
                );
                Self::Receiving { _lock: None }
            }
        }
    }

    pub(crate) fn is_receiving(&self) -> bool {
        matches!(self, Self::Receiving { .. })
    }
}

async fn port_released(port: u16) {
    let deadline = Instant::now() + PORT_RELEASE_WAIT;
    while tokio::net::TcpListener::bind(("0.0.0.0", port))
        .await
        .is_err()
        && Instant::now() < deadline
    {
        tokio::time::sleep(PORT_RELEASE_POLL).await;
    }
}

impl FileBrowser {
    /// 服务第一次启动前定下这个进程收不收。
    pub(super) fn claim_receiver_role(&mut self) {
        if matches!(self.transfer_receiver_role, ReceiverRole::Unclaimed) {
            self.transfer_receiver_role = ReceiverRole::claim();
        }
    }

    /// 等到了锁：这个进程接手接收。前一个进程退出时先放锁、后关端口（谁先谁后由不得
    /// 它），等端口能绑了再按新角色重启服务；端口被别的程序占着就照常重启，由接收端报错。
    pub(super) fn accept_receiver_lock(
        &mut self,
        lock: Result<Arc<SoleProcessLock>, String>,
    ) -> Task<Message> {
        let lock = match lock {
            Ok(lock) => lock,
            Err(error) => {
                tracing::warn!(
                    target: "app_ui::transfer",
                    event = "localsend_receiver_lock_wait_failed",
                    %error,
                    "stopped waiting for the LocalSend receiver lock; this window keeps only sending"
                );
                return Task::none();
            }
        };
        self.transfer_receiver_role = ReceiverRole::Receiving { _lock: Some(lock) };
        Task::perform(port_released(self.user_config.transfer_port), |()| {
            Message::Transfer(TransferMessage::ReceiverPortReleased)
        })
    }

    pub(crate) fn waits_for_receiver_lock(&self) -> bool {
        matches!(self.transfer_receiver_role, ReceiverRole::Standby)
    }
}

/// 只发不收时挂着：等到锁就发 `ReceiverLockTaken`。
pub(crate) fn receiver_lock_subscription() -> Subscription<Message> {
    sole_process_subscription(RECEIVER_LOCK_FILE_NAME, |lock| {
        Message::Transfer(TransferMessage::ReceiverLockTaken(lock))
    })
}
