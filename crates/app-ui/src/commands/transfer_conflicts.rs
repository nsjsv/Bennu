//! 复制、移动之前看哪些撞名；对话框里选了「合并」的展开成里面的一项一项再看。

use bennu_localization::io_error_text;
use file_operations::file_error_text;
use std::collections::HashSet;
use std::path::PathBuf;

use file_core::{
    check_transfer_conflicts, TransferConflictCheck, TransferConflictItem, TransferConflictStrategy,
};
use file_operations::{QueuedTransfer, TransferAccess};

use crate::model::{Message, TransferConflictMode};
use crate::task::Task;

/// 这一批里撞名的。两头都是自己的按路径查，有一头以管理员身份的经 GVfs 查。
pub(crate) async fn transfers_in_conflict(
    transfers: &[QueuedTransfer],
    access: TransferAccess,
) -> Result<Vec<TransferConflictItem>, String> {
    if access.is_own() {
        own_conflicts(transfers).await
    } else {
        file_operations::check_administrator_transfer_conflicts(transfers, access).await
    }
}

/// 只有还没定策略（`Fail`）的传输需要问用户；带着 `KeepBoth` 等策略入场的
/// （如原位副本）冲突时怎么办已经定了。
async fn own_conflicts(transfers: &[QueuedTransfer]) -> Result<Vec<TransferConflictItem>, String> {
    let undecided = transfers
        .iter()
        .filter(|transfer| transfer.conflict_strategy == TransferConflictStrategy::Fail)
        .map(|transfer| {
            TransferConflictCheck::new(transfer.source.clone(), transfer.target.clone())
        })
        .collect();
    check_transfer_conflicts(undecided)
        .await
        .map_err(|error| file_error_text(&error))
}

pub(crate) fn expand_transfer_conflict_merges_command(
    mode: TransferConflictMode,
    merge_pairs: Vec<(PathBuf, PathBuf)>,
    remaining_transfers: Vec<QueuedTransfer>,
    remaining_conflicts: Vec<TransferConflictItem>,
) -> Task<Message> {
    Task::perform(
        expand_transfer_conflict_merges(merge_pairs, remaining_transfers, remaining_conflicts),
        move |expansion| Message::TransferConflictMergesExpanded { mode, expansion },
    )
}

/// 把每个合并对(source 目录 → target 目录)展开成「子项 → target/子项」传输,
/// 只对新子项做冲突检查:剩余传输的冲突状态已在对话框里逐项敲定,不能重查。
/// 子项按名字顺序问(目录读出来的顺序随文件系统,tmpfs 正好倒着);子项的冲突接着
/// 被合并的文件夹问,再问 `conflicts` 里剩下的。
async fn expand_transfer_conflict_merges(
    merge_pairs: Vec<(PathBuf, PathBuf)>,
    mut transfers: Vec<QueuedTransfer>,
    conflicts: Vec<TransferConflictItem>,
) -> Result<(Vec<QueuedTransfer>, Vec<TransferConflictItem>), String> {
    let mut reserved_targets: HashSet<PathBuf> = transfers
        .iter()
        .map(|transfer| transfer.target.clone())
        .collect();
    let mut child_transfers = Vec::new();
    for (source_directory, target_directory) in merge_pairs {
        let mut entries = tokio::fs::read_dir(&source_directory)
            .await
            .map_err(|error| io_error_text(&error))?;
        let mut names = Vec::new();
        while let Some(entry) = entries
            .next_entry()
            .await
            .map_err(|error| io_error_text(&error))?
        {
            names.push(entry.file_name());
        }
        names.sort_by(|left, right| file_core::compare_names(left, right));
        for name in names {
            let child_source = source_directory.join(&name);
            let child_target = target_directory.join(&name);
            let child_transfer = QueuedTransfer::new(child_source, child_target.clone());
            // 批内已有同名目标的后来者:目标不变,由引擎提交时续编号。
            child_transfers.push(if reserved_targets.insert(child_target) {
                child_transfer
            } else {
                QueuedTransfer {
                    conflict_strategy: TransferConflictStrategy::KeepBoth,
                    ..child_transfer
                }
            });
        }
    }

    let mut child_conflicts = own_conflicts(&child_transfers).await?;
    transfers.extend(child_transfers);
    child_conflicts.extend(conflicts);
    Ok((transfers, child_conflicts))
}

#[cfg(test)]
#[path = "transfer_conflicts_tests.rs"]
mod tests;
