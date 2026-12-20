//! 从手机接收的服务（会话逻辑见 `picker_session::phone_receive`）：主程序「通过链接接收」同一个服务。
//! 收到的放主程序 LocalSend 的接收目录、网页上写主程序 LocalSend 的设备名，两边收到的在一处。
//! 手机用 LocalSend 应用发的照旧发给主程序（接收只有主程序一处，确认、PIN、收藏按它的设置），
//! 主程序收完广播一声，这里听到就当这一批收到了。
//! 停下（关掉面板、收完、关窗）后不再接新的，手机上正在发的照样收完。

use std::path::{Path, PathBuf};

use crate::task::Task;
use bennu_state::{StoredPath, UserSettingsStore};
use bennu_ui_types::window;
use futures::{SinkExt, StreamExt};
use local_send::{LinkEvent, LinkReceiveConfig, LinkReceiveServer, ReceivedOutcome};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

use crate::picker_session::phone_receive::{PhoneReceiveMessage, PhoneReceiveUpdate};
use crate::picker_session::SessionMessage;
use crate::Message;

/// 设置文档里 LocalSend 接收用到的键（主程序设置页里改）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct TransferSettings {
    #[serde(default)]
    transfer_download_dir: Option<StoredPath>,
    #[serde(default)]
    transfer_device_alias: Option<String>,
}

pub(crate) fn phone_receive_task(window: window::Id, stop: CancellationToken) -> Task<Message> {
    let stream = bennu_ui_types::stream::channel(32, async move |mut output| {
        let report = |update| {
            Message::Session(
                window,
                SessionMessage::PhoneReceive(PhoneReceiveMessage::Updated(update)),
            )
        };
        let config = tokio::task::spawn_blocking(|| {
            receive_config(
                &crate::theme::state_database_path(),
                &file_core::app_dirs::home_dir(),
            )
        })
        .await;
        let Ok(config) = config else {
            return;
        };
        let computer_name = config.computer_name.clone();
        let started = tokio::select! {
            () = stop.cancelled() => return,
            started = LinkReceiveServer::start(config) => started,
        };
        let handle = match started {
            Ok(handle) => handle,
            Err(error) => {
                let _ = output
                    .send(report(PhoneReceiveUpdate::Failed(error.to_string())))
                    .await;
                return;
            }
        };
        let control = handle.control();
        let mut events = handle.events();
        let urls = handle.urls().to_vec();
        let mut from_bennu = desktop_linux::files_received_by_running_bennu()
            .await
            .map(Box::pin);
        let local_send_name = desktop_linux::bennu_is_running()
            .await
            .then_some(computer_name);
        let _ = output
            .send(report(PhoneReceiveUpdate::Started {
                urls,
                local_send_name,
            }))
            .await;
        let mut stopping = false;
        loop {
            let event = tokio::select! {
                () = stop.cancelled(), if !stopping => {
                    stopping = true;
                    control.stop();
                    continue;
                }
                received = async {
                    match from_bennu.as_mut() {
                        Some(received) => received.next().await,
                        None => std::future::pending().await,
                    }
                }, if !stopping => {
                    match received {
                        Some(saved) => {
                            let update = PhoneReceiveUpdate::Finished { saved, missing: 0 };
                            let _ = output.send(report(update)).await;
                        }
                        None => from_bennu = None,
                    }
                    continue;
                }
                event = events.recv() => event,
            };
            let update = match event {
                Ok(LinkEvent::Accepted { files, .. }) => PhoneReceiveUpdate::Sending {
                    files: files.into_iter().map(|file| (file.id, file.size)).collect(),
                },
                Ok(LinkEvent::Progress {
                    file_id, received, ..
                }) => PhoneReceiveUpdate::Progress { file_id, received },
                Ok(LinkEvent::Finished {
                    report: received, ..
                }) => {
                    let mut saved = Vec::new();
                    let mut missing = 0;
                    for file in received.files {
                        match file.outcome {
                            ReceivedOutcome::Saved(path) => saved.push(path),
                            ReceivedOutcome::Failed(_) | ReceivedOutcome::Canceled => missing += 1,
                        }
                    }
                    PhoneReceiveUpdate::Finished { saved, missing }
                }
                Ok(LinkEvent::TimedOut) => PhoneReceiveUpdate::TimedOut,
                Ok(LinkEvent::Closed) | Err(broadcast::error::RecvError::Closed) => return,
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
            };
            let ended = matches!(update, PhoneReceiveUpdate::TimedOut);
            let _ = output.send(report(update)).await;
            if ended {
                return;
            }
        }
    });
    Task::run(stream, |message| message)
}

/// 主程序 LocalSend 的接收目录（没设就是家目录下的 Downloads，不存在先建）和设备名（没设就是主机名）。
/// 设置读不了按没设算。阻塞。
fn receive_config(state_database: &Path, home: &Path) -> LinkReceiveConfig {
    let settings = UserSettingsStore::new(state_database)
        .and_then(|store| store.read_user_preferences(&TransferSettings::default()))
        .ok()
        .flatten()
        .map(|read| read.preferences)
        .unwrap_or_default();
    let download_dir: PathBuf = settings
        .transfer_download_dir
        .map(|stored| stored.to_path_buf())
        .unwrap_or_else(|| local_send::default_download_dir(home));
    // 建不成就让每个文件写入时报错。
    let _ = std::fs::create_dir_all(&download_dir);
    LinkReceiveConfig {
        computer_name: settings
            .transfer_device_alias
            .filter(|alias| !alias.trim().is_empty())
            .unwrap_or_else(local_send::default_device_alias),
        download_dir,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn received_files_go_where_the_main_program_puts_them() {
        let folder = tempfile::tempdir().unwrap();
        let database = folder.path().join("state.sqlite");
        let home = folder.path().join("home");

        let config = receive_config(&database, &home);
        assert_eq!(config.download_dir, home.join("Downloads"));
        assert!(config.download_dir.is_dir());

        let chosen = folder.path().join("phone");
        let saved = TransferSettings {
            transfer_download_dir: Some(StoredPath::from_path(&chosen)),
            transfer_device_alias: Some("书房电脑".to_owned()),
        };
        UserSettingsStore::new(&database)
            .unwrap()
            .save_user_preferences(&bennu_state::PreferencesChange {
                seen: saved.clone(),
                current: saved,
            })
            .unwrap();
        let config = receive_config(&database, &home);
        assert_eq!(config.download_dir, chosen);
        assert_eq!(config.computer_name, "书房电脑");
    }
}
