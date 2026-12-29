//! 接收确认：排队、回答，以及里面的清单。
//!
//! 清单：别人发来的文件夹合成一行（名字 · 几个文件 · 多大），单独的文件
//! 一行一个。fileName 带相对路径时首段就是文件夹名（同官方发文件夹的写法）。

use std::collections::BTreeMap;
use std::sync::Arc;

use local_send::{DeviceInfo, FileMetadata, Verification};

use super::super::FileBrowser;
use super::NotificationOnScreen;
use crate::model::Message;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum IncomingEntry {
    Folder {
        name: String,
        files: usize,
        bytes: u64,
    },
    File {
        name: String,
        bytes: u64,
    },
}

/// 按名字排好（请求里的文件是无序的）。
fn incoming_entries(files: &[FileMetadata]) -> Vec<IncomingEntry> {
    let mut folders: BTreeMap<&str, (usize, u64)> = BTreeMap::new();
    let mut singles = Vec::new();
    for file in files {
        let name = file.file_name.trim_start_matches(['/', '\\']);
        match name.split_once(['/', '\\']) {
            Some((folder, _)) => {
                let entry = folders.entry(folder).or_default();
                entry.0 += 1;
                entry.1 = entry.1.saturating_add(file.size);
            }
            None => singles.push(IncomingEntry::File {
                name: name.to_owned(),
                bytes: file.size,
            }),
        }
    }
    singles.sort_by(|a, b| entry_name(a).cmp(entry_name(b)));
    folders
        .into_iter()
        .map(|(name, (files, bytes))| IncomingEntry::Folder {
            name: name.to_owned(),
            files,
            bytes,
        })
        .chain(singles)
        .collect()
}

fn entry_name(entry: &IncomingEntry) -> &str {
    match entry {
        IncomingEntry::Folder { name, .. } | IncomingEntry::File { name, .. } => name,
    }
}

/// 接收确认 Modal 状态：不是收藏的设备发来文件。每个请求各一份，按到达顺序排队弹。
#[derive(Debug, Clone)]
pub(crate) struct IncomingTransferConfirmation {
    pub(crate) device: DeviceInfo,
    pub(crate) session_id: String,
    /// 弹窗里的清单，建的时候合好：文件可能有十万个，不能每画一帧合一遍。
    pub(crate) entries: Arc<[IncomingEntry]>,
    pub(crate) file_count: usize,
    pub(crate) bytes: u64,
    pub(crate) add_to_favorites: bool,
    pub(crate) step: IncomingStep,
    /// 和对方对照的图标和字；对方没开加密（无法验证）时没有。
    pub(crate) verification: Option<Verification>,
    /// 在后台发的通知：这个请求没了（答过、对方撤回、超时、服务换代）它跟着收掉。
    pub(in crate::app) notification: Option<NotificationOnScreen>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum IncomingStep {
    /// 谁要发什么。
    Request,
    /// 对照两边的图标或字。
    Verify,
}

impl IncomingTransferConfirmation {
    pub(crate) fn new(
        device: DeviceInfo,
        session_id: String,
        files: Vec<FileMetadata>,
        verification: Option<Verification>,
    ) -> Self {
        Self {
            device,
            session_id,
            entries: incoming_entries(&files).into(),
            file_count: files.len(),
            // 大小是对方自报的。
            bytes: files
                .iter()
                .fold(0, |total, file| total.saturating_add(file.size)),
            add_to_favorites: false,
            step: IncomingStep::Request,
            verification,
            notification: None,
        }
    }
}

impl FileBrowser {
    /// 不是收藏的设备发来文件：清理主窗口同层输入状态后弹出确认 Modal；在后台时另发通知。
    pub(super) fn begin_incoming_transfer_confirmation(
        &mut self,
        device: DeviceInfo,
        session_id: String,
        files: Vec<FileMetadata>,
    ) -> crate::task::Task<Message> {
        let rename_command = self.prepare_transfer_modal();
        let verification = self
            .transfer_runtime
            .as_ref()
            .and_then(|runtime| runtime.handle.verification(&device));
        let mut incoming =
            IncomingTransferConfirmation::new(device, session_id, files, verification);
        let notification = self.notify_incoming_request(&mut incoming);
        self.incoming_transfers.push_back(incoming);
        crate::task::Task::batch([rename_command, notification])
    }

    /// 接收确认回写：要加入收藏时先换掉服务的收藏快照，再放行这次请求。界面、通知都从
    /// 这里答，按会话号认：已经答过、撤回了的什么都不做。
    pub(super) fn confirm_incoming_transfer(
        &mut self,
        session_id: &str,
        accept: bool,
    ) -> crate::task::Task<Message> {
        let Some(at) = self.incoming_transfer_at(session_id) else {
            return crate::task::Task::none();
        };
        let incoming = self.incoming_transfers.remove(at).expect("刚找到它");
        let persist = if accept && incoming.add_to_favorites {
            self.favor_device(&incoming.device, None)
        } else {
            crate::task::Task::none()
        };
        let Some(runtime) = self.transfer_runtime.as_ref() else {
            return persist;
        };
        if accept {
            runtime.handle.accept_session(&incoming.session_id);
        } else {
            runtime.handle.reject_session(&incoming.session_id);
        }
        persist
    }

    pub(super) fn incoming_transfer_at(&self, session_id: &str) -> Option<usize> {
        self.incoming_transfers
            .iter()
            .position(|incoming| incoming.session_id == session_id)
    }

    /// Escape/外部点击：对照那一步退回上一步，否则按拒绝收敛（dismiss_floating 调用）。
    pub(in crate::app) fn dismiss_incoming_transfer(&mut self) -> crate::task::Task<Message> {
        let Some(incoming) = self.incoming_transfers.front_mut() else {
            return crate::task::Task::none();
        };
        match incoming.step {
            IncomingStep::Verify => {
                incoming.step = IncomingStep::Request;
                crate::task::Task::none()
            }
            IncomingStep::Request => {
                let session_id = incoming.session_id.clone();
                self.confirm_incoming_transfer(&session_id, false)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, size: u64) -> FileMetadata {
        FileMetadata {
            id: name.to_owned(),
            file_name: name.to_owned(),
            size,
            file_type: None,
            sha256: None,
            preview: None,
        }
    }

    #[test]
    fn folders_collapse_into_one_line_and_single_files_stay_apart() {
        let entries = incoming_entries(&[
            file("说明.txt", 3),
            file("照片/2024/a.jpg", 10),
            file("照片/b.jpg", 20),
            file("a.txt", 1),
        ]);

        assert_eq!(
            entries,
            [
                IncomingEntry::Folder {
                    name: "照片".to_owned(),
                    files: 2,
                    bytes: 30
                },
                IncomingEntry::File {
                    name: "a.txt".to_owned(),
                    bytes: 1
                },
                IncomingEntry::File {
                    name: "说明.txt".to_owned(),
                    bytes: 3
                },
            ]
        );
    }
}
