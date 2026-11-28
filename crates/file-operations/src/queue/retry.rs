//! 失败的任务再试一次：只做没做成的部分，已经做成的不重做、不覆盖。

use std::collections::HashSet;
use std::path::Path;

use file_core::TransferConflictStrategy;

use super::{QueuedFileOperation, QueuedTransfer};
use crate::outcome::FileOperationOutcome;

impl QueuedFileOperation {
    /// `done` 是失败前已经做成的部分。做不到“只做剩下的”的操作（永久删除、清空回收站、
    /// 执行命令、压缩解压、以管理员身份的……）返回 `None`，不给重试。
    pub fn retry_after(&self, done: &FileOperationOutcome) -> Option<Self> {
        match self {
            Self::Copy { transfers } => {
                remaining_transfers(transfers, done).map(|transfers| Self::Copy { transfers })
            }
            Self::Duplicate { transfers } => {
                remaining_transfers(transfers, done).map(|transfers| Self::Duplicate { transfers })
            }
            Self::Move { transfers } => {
                remaining_transfers(transfers, done).map(|transfers| Self::Move { transfers })
            }
            Self::Trash { paths } => {
                let trashed = match done {
                    FileOperationOutcome::Trash { entries, .. } => entries
                        .iter()
                        .map(|entry| entry.original_path.as_path())
                        .collect(),
                    _ => HashSet::new(),
                };
                let paths = paths
                    .iter()
                    .filter(|path| !trashed.contains(path.as_path()))
                    .cloned()
                    .collect::<Vec<_>>();
                (!paths.is_empty()).then_some(Self::Trash { paths })
            }
            // 一步完成的操作：失败就是什么都没做成，照原样再做一次。
            Self::Rename { .. }
            | Self::CreateDirectory { .. }
            | Self::CreateEmptyFile { .. }
            | Self::Convert { .. } => Some(self.clone()),
            _ => None,
        }
    }
}

/// 没放好的项。原来按「撞名就报错」的改成合并：失败的那个文件夹可能已经放了一半，
/// 合并会补齐它，已经放好的文件撞名就跳过，什么都不覆盖。
fn remaining_transfers(
    transfers: &[QueuedTransfer],
    done: &FileOperationOutcome,
) -> Option<Vec<QueuedTransfer>> {
    let placed = match done {
        FileOperationOutcome::Copy { transfers, .. }
        | FileOperationOutcome::Move { transfers, .. } => transfers
            .iter()
            .map(|transfer| transfer.source.as_path())
            .collect::<HashSet<&Path>>(),
        _ => HashSet::new(),
    };
    let remaining = transfers
        .iter()
        .filter(|transfer| !placed.contains(transfer.source.as_path()))
        .map(|transfer| QueuedTransfer {
            conflict_strategy: match transfer.conflict_strategy {
                TransferConflictStrategy::Fail => TransferConflictStrategy::Merge,
                strategy => strategy,
            },
            ..transfer.clone()
        })
        .collect::<Vec<_>>();
    (!remaining.is_empty()).then_some(remaining)
}

#[cfg(test)]
#[path = "retry_tests.rs"]
mod tests;
