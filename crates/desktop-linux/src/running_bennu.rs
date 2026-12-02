//! 文件选择窗口和开着的 Bennu 打交道：问它主窗口里看得见哪些文件夹（侧栏一点就过去；主实例不为这个
//! 记一份，有人问才在界面线程里看一眼当时的窗格再答），听它收到了哪些文件（手机用 LocalSend 发给它的，
//! 选择窗口「从手机接收」开着时直接选中）。

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{Stream, StreamExt};
use tokio::sync::oneshot;
use zbus::proxy::MethodFlags;

use crate::file_manager_activation::{
    FILE_MANAGER_ACTIVATION_BUS_NAME, FILE_MANAGER_ACTIVATION_INTERFACE,
    FILE_MANAGER_ACTIVATION_OBJECT_PATH,
};

/// 最多等这么久：选择窗口的侧栏和它一起出来，主程序忙不过来就当它没开。
const SHOWN_FOLDERS_WAIT: Duration = Duration::from_millis(300);
/// 主实例每收完一批文件发的信号，带着存下的路径（按字节）。
pub(crate) const FILES_RECEIVED_SIGNAL: &str = "FilesReceived";

/// 主实例答一次「看得见哪些文件夹」的回信口。只答一次；没答就丢掉时，问的一方拿到空的。
#[derive(Debug, Clone)]
pub struct ShownFoldersReply(Arc<Mutex<Option<oneshot::Sender<Vec<PathBuf>>>>>);

impl ShownFoldersReply {
    /// 回信口和等回信的一头。
    pub fn channel() -> (Self, oneshot::Receiver<Vec<PathBuf>>) {
        let (sender, receiver) = oneshot::channel();
        (Self(Arc::new(Mutex::new(Some(sender)))), receiver)
    }

    pub fn send(&self, folders: Vec<PathBuf>) {
        let sender = self.0.lock().expect("shown folders reply lock").take();
        if let Some(sender) = sender {
            let _ = sender.send(folders);
        }
    }
}

/// 同一个回信口才相等（事件要能比较）。
impl PartialEq for ShownFoldersReply {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for ShownFoldersReply {}

/// 问开着的 Bennu 主窗口里看得见哪些文件夹，正在用的窗格在前。没开（不为这个去启动它）、没回话时
/// 是空的。
pub async fn shown_folders_of_running_bennu() -> Vec<PathBuf> {
    let ask = async {
        let connection = zbus::Connection::session().await.ok()?;
        let proxy = zbus::Proxy::new(
            &connection,
            FILE_MANAGER_ACTIVATION_BUS_NAME,
            FILE_MANAGER_ACTIVATION_OBJECT_PATH,
            FILE_MANAGER_ACTIVATION_INTERFACE,
        )
        .await
        .ok()?;
        let folders: Vec<Vec<u8>> = proxy
            .call_with_flags("ShownFolders", MethodFlags::NoAutoStart.into(), &())
            .await
            .ok()??;
        Some(
            folders
                .into_iter()
                .map(|bytes| PathBuf::from(OsString::from_vec(bytes)))
                .collect(),
        )
    };
    tokio::time::timeout(SHOWN_FOLDERS_WAIT, ask)
        .await
        .ok()
        .flatten()
        .unwrap_or_default()
}

/// Bennu 开着吗（主实例占着它的总线名）。连不上会话总线算没开。
pub async fn bennu_is_running() -> bool {
    let ask = async {
        let connection = zbus::Connection::session().await.ok()?;
        let bus = zbus::fdo::DBusProxy::new(&connection).await.ok()?;
        let name = FILE_MANAGER_ACTIVATION_BUS_NAME.try_into().ok()?;
        bus.name_has_owner(name).await.ok()
    };
    tokio::time::timeout(SHOWN_FOLDERS_WAIT, ask)
        .await
        .ok()
        .flatten()
        .unwrap_or(false)
}

/// 开着的 Bennu 每收完一批文件（手机用 LocalSend 发来的、扫它的码从网页发来的）来一次，是存下的那些
/// 路径。Bennu 后来才开的也听得到。连不上会话总线时是 None。
pub async fn files_received_by_running_bennu() -> Option<impl Stream<Item = Vec<PathBuf>> + Send> {
    let connection = zbus::Connection::session().await.ok()?;
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(FILE_MANAGER_ACTIVATION_BUS_NAME)
        .ok()?
        .interface(FILE_MANAGER_ACTIVATION_INTERFACE)
        .ok()?
        .member(FILES_RECEIVED_SIGNAL)
        .ok()?
        .build();
    let messages = zbus::MessageStream::for_match_rule(rule, &connection, Some(8))
        .await
        .ok()?;
    Some(messages.filter_map(|message| async move {
        let message = message.ok()?;
        let (files,): (Vec<Vec<u8>>,) = message.body().deserialize().ok()?;
        Some(
            files
                .into_iter()
                .map(|bytes| PathBuf::from(OsString::from_vec(bytes)))
                .collect(),
        )
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_is_delivered_once_and_a_dropped_one_answers_nothing() {
        let (reply, mut receiver) = ShownFoldersReply::channel();
        reply.clone().send(vec![PathBuf::from("/srv")]);
        reply.send(vec![PathBuf::from("/tmp")]);
        assert_eq!(receiver.try_recv().unwrap(), [PathBuf::from("/srv")]);

        let (reply, mut receiver) = ShownFoldersReply::channel();
        drop(reply);
        assert!(receiver.try_recv().is_err());
    }
}
