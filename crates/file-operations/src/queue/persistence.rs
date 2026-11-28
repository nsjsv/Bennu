use bennu_state::{
    StoredOperation, StoredPath, StoredTransfer, StoredTransferConflictStrategy,
    TRANSFER_JOURNAL_VERSION,
};
use file_core::TransferConflictStrategy;

use super::{QueuedFileOperation, QueuedTransfer};

/// 只有可恢复的复制、移动要写库：重启后要靠这份记录接着做。复制副本记成复制。
pub(super) fn recovery_record(operation: &QueuedFileOperation) -> Option<StoredOperation> {
    match operation {
        QueuedFileOperation::Copy { transfers } | QueuedFileOperation::Duplicate { transfers } => {
            Some(StoredOperation::Copy {
                transfers: stored_transfers(transfers),
                recovery_version: Some(TRANSFER_JOURNAL_VERSION),
            })
        }
        QueuedFileOperation::Move { transfers } => Some(StoredOperation::Move {
            transfers: stored_transfers(transfers),
            recovery_version: Some(TRANSFER_JOURNAL_VERSION),
        }),
        _ => None,
    }
}

/// 与 [`queued_operation_from_stored`] 认的是同一类（带当前日志版本的复制/移动），
/// 但只看不拿：重新扫描任务库时不必为了判断而复制整份传输清单。
pub(super) fn stored_operation_is_resumable(operation: &StoredOperation) -> bool {
    matches!(
        operation,
        StoredOperation::Copy {
            recovery_version: Some(TRANSFER_JOURNAL_VERSION),
            ..
        } | StoredOperation::Move {
            recovery_version: Some(TRANSFER_JOURNAL_VERSION),
            ..
        }
    )
}

pub(super) fn queued_operation_from_stored(
    operation: StoredOperation,
) -> Option<QueuedFileOperation> {
    match operation {
        StoredOperation::Copy {
            transfers,
            recovery_version: Some(TRANSFER_JOURNAL_VERSION),
        } => Some(QueuedFileOperation::Copy {
            transfers: queued_transfers(transfers),
        }),
        StoredOperation::Move {
            transfers,
            recovery_version: Some(TRANSFER_JOURNAL_VERSION),
        } => Some(QueuedFileOperation::Move {
            transfers: queued_transfers(transfers),
        }),
        _ => None,
    }
}

fn queued_transfers(transfers: Vec<StoredTransfer>) -> Vec<QueuedTransfer> {
    transfers
        .into_iter()
        .map(|transfer| QueuedTransfer {
            source: transfer.source.to_path_buf(),
            target: transfer.target.to_path_buf(),
            conflict_strategy: queued_conflict_strategy(transfer.conflict_strategy),
        })
        .collect()
}

fn queued_conflict_strategy(
    conflict_strategy: StoredTransferConflictStrategy,
) -> TransferConflictStrategy {
    match conflict_strategy {
        StoredTransferConflictStrategy::Fail => TransferConflictStrategy::Fail,
        StoredTransferConflictStrategy::Replace => TransferConflictStrategy::Replace,
        StoredTransferConflictStrategy::Skip => TransferConflictStrategy::Skip,
        StoredTransferConflictStrategy::KeepBoth => TransferConflictStrategy::KeepBoth,
        StoredTransferConflictStrategy::Merge => TransferConflictStrategy::Merge,
    }
}

fn stored_transfers(transfers: &[QueuedTransfer]) -> Vec<StoredTransfer> {
    transfers
        .iter()
        .map(|transfer| StoredTransfer {
            source: StoredPath::from_path(&transfer.source),
            target: StoredPath::from_path(&transfer.target),
            conflict_strategy: stored_conflict_strategy(transfer.conflict_strategy),
        })
        .collect()
}

fn stored_conflict_strategy(
    conflict_strategy: file_core::TransferConflictStrategy,
) -> StoredTransferConflictStrategy {
    match conflict_strategy {
        file_core::TransferConflictStrategy::Fail => StoredTransferConflictStrategy::Fail,
        file_core::TransferConflictStrategy::Replace => StoredTransferConflictStrategy::Replace,
        file_core::TransferConflictStrategy::Skip => StoredTransferConflictStrategy::Skip,
        file_core::TransferConflictStrategy::KeepBoth => StoredTransferConflictStrategy::KeepBoth,
        file_core::TransferConflictStrategy::Merge => StoredTransferConflictStrategy::Merge,
    }
}
