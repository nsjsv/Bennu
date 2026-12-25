//! 正在收的会话和它们的事件。整个进程只有一份：服务改了设置重启、关掉接收都不换它，重启前开始的照常传完、
//! 报结果，也照样能取消。

use std::future::Future;
use std::sync::Arc;

use parking_lot::Mutex as SyncMutex;
use tokio::sync::mpsc;

use super::sessions::{ReceiveSessions, SessionEvents};
use crate::{ReceiveEvent, EVENT_CAPACITY};

#[derive(Clone)]
pub struct Inbox {
    pub(crate) sessions: Arc<ReceiveSessions>,
    pub(crate) events: mpsc::Sender<ReceiveEvent>,
    /// 接收端开在哪个端口；关着接收是 None。
    port: Arc<SyncMutex<Option<u16>>>,
}

impl Inbox {
    /// 收件和它的事件；事件只来一次，队列有界，入了队才算收下。
    pub fn new() -> (Self, mpsc::Receiver<ReceiveEvent>) {
        let (events, received) = mpsc::channel(EVENT_CAPACITY);
        let inbox = Self {
            sessions: Arc::new(ReceiveSessions::new(SessionEvents::Inbox(events.clone()))),
            events,
            port: Arc::default(),
        };
        (inbox, received)
    }

    /// 取消一次接收：收完的留着，收了一半的删掉，对方后面的文件发不进来；随后照常发
    /// `ReceiveFinished`。
    pub fn cancel(&self, session_id: String) -> impl Future<Output = ()> + Send + 'static {
        let sessions = Arc::clone(&self.sessions);
        async move {
            sessions.end_session(&session_id).await;
        }
    }

    /// 接收端换到这个端口。要在关旧接收端之前说：旧的关好了就按它决定那些会话还传不传得下去。
    pub(crate) fn listen_on(&self, port: Option<u16>) {
        *self.port.lock() = port;
    }

    /// 一个接收端关好了，手上的文件都传完了。同一个端口有新的接着收，会话剩下的文件还能来；没有就再也来不了，
    /// 会话到此为止。
    pub(crate) async fn port_closed(&self, port: u16) {
        if *self.port.lock() != Some(port) {
            self.sessions.end_opened_on(port).await;
        }
    }
}
