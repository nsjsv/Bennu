//! 一次接收的结果：每个文件怎样了（收下的落在哪、没收成的原因、被取消的），传输记录
//! 逐个文件记，任务面板与通知按它数。

use std::path::PathBuf;

use super::sessions::{FileSlot, SlotOutcome};
use crate::failure::{FileFailure, TransferFailure};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiveReport {
    pub files: Vec<ReceivedFile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceivedFile {
    /// 对方发来的名字（文件夹里的是 `文件夹名/相对路径`）。
    pub file_name: String,
    pub size: u64,
    pub outcome: ReceivedOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReceivedOutcome {
    /// 落盘位置（重名时改过的名字、同名文件夹改名后的目录）。
    Saved(PathBuf),
    Failed(TransferFailure),
    /// 会话被结束（对方取消或本机取消）时还没收完；半成品已删。
    Canceled,
}

impl ReceiveReport {
    pub(super) fn of<'a>(slots: impl Iterator<Item = &'a FileSlot>) -> Self {
        Self {
            files: slots.map(ReceivedFile::from_slot).collect(),
        }
    }

    pub fn saved_paths(&self) -> Vec<PathBuf> {
        self.files
            .iter()
            .filter_map(|file| match &file.outcome {
                ReceivedOutcome::Saved(path) => Some(path.clone()),
                _ => None,
            })
            .collect()
    }

    /// 没收成的；取消的不算。
    pub fn failures(&self) -> Vec<FileFailure> {
        self.files
            .iter()
            .filter_map(|file| match &file.outcome {
                ReceivedOutcome::Failed(reason) => Some(FileFailure {
                    file_name: file.file_name.clone(),
                    reason: reason.clone(),
                }),
                _ => None,
            })
            .collect()
    }

    pub fn canceled(&self) -> bool {
        self.files
            .iter()
            .any(|file| file.outcome == ReceivedOutcome::Canceled)
    }
}

impl ReceivedFile {
    /// 文件槽的终态；还没收完的就是被取消的。
    pub(super) fn from_slot(slot: &FileSlot) -> Self {
        let outcome = match &slot.outcome {
            SlotOutcome::Done(saved) => ReceivedOutcome::Saved(saved.clone()),
            SlotOutcome::Failed(reason) => ReceivedOutcome::Failed(reason.clone()),
            SlotOutcome::Pending | SlotOutcome::Receiving => ReceivedOutcome::Canceled,
        };
        Self {
            file_name: slot.meta.file_name.clone(),
            size: slot.meta.size,
            outcome,
        }
    }
}
