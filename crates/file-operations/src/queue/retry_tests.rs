use std::path::PathBuf;

use file_core::{MetadataLossSummary, TransferConflictStrategy};

use super::*;
use crate::outcome::{CompletedTransfer, FileOperationHistoryEligibility};

fn transfer(name: &str, strategy: TransferConflictStrategy) -> QueuedTransfer {
    QueuedTransfer {
        conflict_strategy: strategy,
        ..QueuedTransfer::new(
            PathBuf::from("/from").join(name),
            PathBuf::from("/to").join(name),
        )
    }
}

fn copied(names: &[&str]) -> FileOperationOutcome {
    FileOperationOutcome::Copy {
        transfers: names
            .iter()
            .map(|name| CompletedTransfer {
                source: PathBuf::from("/from").join(name),
                target: PathBuf::from("/to").join(name),
            })
            .collect(),
        left_behind: Vec::new(),
        history_eligibility: FileOperationHistoryEligibility::Replayable,
        metadata_loss: MetadataLossSummary::default(),
    }
}

/// 复制了一半失败：重试只做没放好的项；原来撞名就报错的改成合并（补齐放了一半的文件夹，
/// 什么都不覆盖），别的冲突答案照旧。
#[test]
fn a_failed_copy_is_retried_for_what_was_not_placed() {
    let copy = QueuedFileOperation::Copy {
        transfers: vec![
            transfer("a", TransferConflictStrategy::Fail),
            transfer("b", TransferConflictStrategy::Fail),
            transfer("c", TransferConflictStrategy::Replace),
        ],
    };

    let retry = copy.retry_after(&copied(&["a"])).unwrap();

    assert_eq!(
        retry,
        QueuedFileOperation::Copy {
            transfers: vec![
                transfer("b", TransferConflictStrategy::Merge),
                transfer("c", TransferConflictStrategy::Replace),
            ],
        }
    );
    assert_eq!(copy.retry_after(&copied(&["a", "b", "c"])), None);
}

#[test]
fn single_step_operations_are_done_again_and_others_are_not_retried() {
    let rename = QueuedFileOperation::Rename {
        path: PathBuf::from("/to/a"),
        new_name: "b".into(),
    };
    assert_eq!(
        rename.retry_after(&FileOperationOutcome::NoHistory),
        Some(rename.clone())
    );
    for operation in [
        QueuedFileOperation::EmptyTrash,
        QueuedFileOperation::DeletePermanently {
            paths: vec![PathBuf::from("/to/a")],
        },
    ] {
        assert_eq!(
            operation.retry_after(&FileOperationOutcome::NoHistory),
            None
        );
    }
}

#[test]
fn a_failed_trash_is_retried_for_what_is_still_there() {
    let trash = QueuedFileOperation::Trash {
        paths: vec![PathBuf::from("/to/a"), PathBuf::from("/to/b")],
    };
    let done = FileOperationOutcome::Trash {
        entries: vec![file_core::TrashRestoreEntry::from_historical_paths(
            PathBuf::from("/trash/files/a"),
            PathBuf::from("/trash/info/a.trashinfo"),
            PathBuf::from("/to/a"),
        )],
        untrashable: Vec::new(),
    };

    assert_eq!(
        trash.retry_after(&done),
        Some(QueuedFileOperation::Trash {
            paths: vec![PathBuf::from("/to/b")],
        })
    );
}
