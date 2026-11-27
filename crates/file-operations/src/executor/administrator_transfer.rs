//! 一头或两头以管理员身份的复制、移动：经 GVfs 一项一项做（`desktop_linux::access_*`）。不走
//! 可恢复传输：那套按路径直接读写，以管理员身份的一头它读写不了；也不在下次启动时接着做，
//! 那会在用户什么都没做时弹授权框。
//!
//! 冲突在入队前问过用户，每项带着答案（同可恢复传输）。合并进已有的文件夹时，里面已有的同名
//! 文件跳过、同名文件夹接着往里合并（同可恢复传输的合并）。替换会先删掉目标（不进回收站）。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use desktop_linux::{
    access_copy_file, access_delete, access_entry_info, access_list_directory,
    access_make_directory, access_rename_to, AccessEntryInfo, AccessEntryKind, FileAccess,
    FileAccessError,
};
use file_core::{
    entry_name_candidates, EntryNameKind, FileOperationControls, TransferConflictItem,
    TransferConflictMetadata, TransferConflictStrategy,
};

use super::{send_file_operation_progress, should_send_byte_progress};
use crate::{
    AdministratorTransferKind, FileOperationEventSender, FileOperationOutcome,
    FileOperationProgressUpdate, QueuedTransfer, TransferAccess,
};

/// 一棵树里的一项：相对这一项的根的路径（根本身是空路径），父在子前。
#[derive(Debug, Clone)]
pub(super) struct TreeItem {
    relative: PathBuf,
    info: AccessEntryInfo,
}

pub(super) async fn run_administrator_transfer(
    kind: AdministratorTransferKind,
    transfers: Vec<QueuedTransfer>,
    access: TransferAccess,
    mut controls: FileOperationControls,
    task_id: u64,
    output: &FileOperationEventSender,
) -> Result<FileOperationOutcome, String> {
    let failed = |error: FileAccessError| error.to_string();
    let mut planned = Vec::with_capacity(transfers.len());
    for transfer in transfers {
        controls
            .wait_until_running()
            .await
            .map_err(|error| error.to_string())?;
        let tree = scan_tree(&transfer.source, access.sources)
            .await
            .map_err(failed)?;
        planned.push((transfer, tree));
    }
    let mut progress = TransferProgress::new(
        planned
            .iter()
            .flat_map(|(_, tree)| tree)
            .map(|item| item.info.size)
            .sum(),
        planned.iter().map(|(_, tree)| tree.len()).sum(),
    );
    progress.report(task_id, output, true).await;

    for (transfer, tree) in planned {
        controls
            .wait_until_running()
            .await
            .map_err(|error| error.to_string())?;
        let Some((target, merging)) = resolve_target(&transfer, &tree[0].info, access.targets)
            .await
            .map_err(failed)?
        else {
            progress.skip(&tree);
            continue;
        };
        if kind == AdministratorTransferKind::Move && access.sources == access.targets && !merging {
            match access_rename_to(transfer.source.clone(), target.clone(), access.targets).await {
                Ok(()) => {
                    progress.skip(&tree);
                    progress.report(task_id, output, true).await;
                    continue;
                }
                Err(FileAccessError::NotARename(_)) => {}
                Err(error) => return Err(failed(error)),
            }
        }
        let left_behind = copy_tree(
            &transfer.source,
            &target,
            &tree,
            access,
            merging,
            &mut controls,
            &mut progress,
            task_id,
            output,
        )
        .await?;
        if kind == AdministratorTransferKind::Move {
            // 合并时跳过的没搬过去，留在原处，装着它们的文件夹也留着。
            let moved = tree
                .iter()
                .filter(|item| {
                    !left_behind
                        .iter()
                        .any(|kept| kept.starts_with(&item.relative))
                })
                .cloned()
                .collect::<Vec<_>>();
            delete_tree(&transfer.source, &moved, access.sources)
                .await
                .map_err(failed)?;
        }
    }
    progress.report(task_id, output, true).await;
    Ok(FileOperationOutcome::NoHistory)
}

/// 入队前的冲突检查：目标已有的每一项，带上两头的样子给对话框。只问还没定策略（`Fail`）
/// 的：带着 `KeepBoth` 入场的（同一批里重名的后来者）已经定了。
pub async fn check_administrator_transfer_conflicts(
    transfers: &[QueuedTransfer],
    access: TransferAccess,
) -> Result<Vec<TransferConflictItem>, String> {
    let mut conflicts = Vec::new();
    for transfer in transfers
        .iter()
        .filter(|transfer| transfer.conflict_strategy == TransferConflictStrategy::Fail)
    {
        let Some(target) = access_entry_info(transfer.target.clone(), access.targets)
            .await
            .map_err(|error| error.to_string())?
        else {
            continue;
        };
        // 源不在了没有冲突要问：做的时候会报。
        let Some(source) = access_entry_info(transfer.source.clone(), access.sources)
            .await
            .map_err(|error| error.to_string())?
        else {
            continue;
        };
        conflicts.push(TransferConflictItem {
            source: transfer.source.clone(),
            target: transfer.target.clone(),
            source_metadata: conflict_metadata(source),
            target_metadata: conflict_metadata(target),
        });
    }
    Ok(conflicts)
}

fn conflict_metadata(info: AccessEntryInfo) -> TransferConflictMetadata {
    TransferConflictMetadata {
        is_directory: info.kind == AccessEntryKind::Directory,
        len: info.size,
        modified: info.modified,
    }
}

/// 整棵树，父在子前。链接按链接本身（拷成链接，不进去）。
pub(super) async fn scan_tree(
    root: &Path,
    access: FileAccess,
) -> Result<Vec<TreeItem>, FileAccessError> {
    let info = access_entry_info(root.to_path_buf(), access)
        .await?
        .ok_or_else(|| FileAccessError::Failed(format!("{} does not exist", root.display())))?;
    let mut items = vec![TreeItem {
        relative: PathBuf::new(),
        info,
    }];
    let mut index = 0;
    while index < items.len() {
        if items[index].info.kind == AccessEntryKind::Directory {
            let relative = items[index].relative.clone();
            for (name, info) in access_list_directory(root.join(&relative), access).await? {
                items.push(TreeItem {
                    relative: relative.join(name),
                    info,
                });
            }
        }
        index += 1;
    }
    Ok(items)
}

/// 目标已有时按用户的答案：落到哪儿（合并时是已有的文件夹），跳过时是 `None`。
async fn resolve_target(
    transfer: &QueuedTransfer,
    source: &AccessEntryInfo,
    access: FileAccess,
) -> Result<Option<(PathBuf, bool)>, FileAccessError> {
    let Some(existing) = access_entry_info(transfer.target.clone(), access).await? else {
        return Ok(Some((transfer.target.clone(), false)));
    };
    let both_folders =
        source.kind == AccessEntryKind::Directory && existing.kind == AccessEntryKind::Directory;
    match transfer.conflict_strategy {
        TransferConflictStrategy::Fail => Err(FileAccessError::Exists(
            transfer.target.display().to_string(),
        )),
        TransferConflictStrategy::Skip => Ok(None),
        TransferConflictStrategy::Merge => {
            Ok(both_folders.then(|| (transfer.target.clone(), true)))
        }
        TransferConflictStrategy::Replace => {
            if transfer.target.starts_with(&transfer.source)
                || transfer.source.starts_with(&transfer.target)
            {
                return Err(FileAccessError::Failed(format!(
                    "cannot replace {} with something inside it",
                    transfer.target.display()
                )));
            }
            let doomed = scan_tree(&transfer.target, access).await?;
            delete_tree(&transfer.target, &doomed, access).await?;
            Ok(Some((transfer.target.clone(), false)))
        }
        TransferConflictStrategy::KeepBoth => {
            let (Some(parent), Some(name)) =
                (transfer.target.parent(), transfer.target.file_name())
            else {
                return Err(FileAccessError::Failed(format!(
                    "{} has no name",
                    transfer.target.display()
                )));
            };
            let kind = if source.kind == AccessEntryKind::Directory {
                EntryNameKind::Directory
            } else {
                EntryNameKind::File
            };
            for candidate in entry_name_candidates(name, kind) {
                let path = parent.join(candidate);
                if access_entry_info(path.clone(), access).await?.is_none() {
                    return Ok(Some((path, false)));
                }
            }
            Err(FileAccessError::Exists(
                transfer.target.display().to_string(),
            ))
        }
    }
}

/// 一棵树拷过去；合并时返回没拷的（目标里已有同名文件、或同名的不是文件夹）。
#[allow(clippy::too_many_arguments)]
async fn copy_tree(
    source_root: &Path,
    target_root: &Path,
    tree: &[TreeItem],
    access: TransferAccess,
    merging: bool,
    controls: &mut FileOperationControls,
    progress: &mut TransferProgress,
    task_id: u64,
    output: &FileOperationEventSender,
) -> Result<Vec<PathBuf>, String> {
    let failed = |error: FileAccessError| error.to_string();
    let mut left_behind: Vec<PathBuf> = Vec::new();
    for item in tree {
        controls
            .wait_until_running()
            .await
            .map_err(|error| error.to_string())?;
        if left_behind
            .iter()
            .any(|kept| item.relative.starts_with(kept))
        {
            progress.skip(std::slice::from_ref(item));
            continue;
        }
        let source = source_root.join(&item.relative);
        let target = target_root.join(&item.relative);
        if merging {
            if let Some(existing) = access_entry_info(target.clone(), access.targets)
                .await
                .map_err(failed)?
            {
                let merges = item.info.kind == AccessEntryKind::Directory
                    && existing.kind == AccessEntryKind::Directory;
                if !merges {
                    left_behind.push(item.relative.clone());
                    progress.skip(std::slice::from_ref(item));
                    continue;
                }
                progress.finish_item(0);
                continue;
            }
        }
        if item.info.kind == AccessEntryKind::Directory {
            access_make_directory(target, access.targets)
                .await
                .map_err(failed)?;
            progress.finish_item(0);
            continue;
        }
        let copied = Arc::new(AtomicU64::new(0));
        let reported = copied.clone();
        let copying = access_copy_file(
            (source, access.sources),
            (target, access.targets),
            move |bytes| reported.store(bytes, Ordering::Relaxed),
            controls.cancellation_token(),
        );
        tokio::pin!(copying);
        let mut ticker = tokio::time::interval(file_core::PROGRESS_REPORT_INTERVAL);
        loop {
            tokio::select! {
                finished = &mut copying => {
                    finished.map_err(failed)?;
                    break;
                }
                _ = ticker.tick() => {
                    progress.current_file_bytes = copied.load(Ordering::Relaxed);
                    progress.report(task_id, output, false).await;
                }
            }
        }
        progress.finish_item(item.info.size);
    }
    Ok(left_behind)
}

/// 删掉整棵树，子在父前。
pub(super) async fn delete_tree(
    root: &Path,
    tree: &[TreeItem],
    access: FileAccess,
) -> Result<(), FileAccessError> {
    for item in tree.iter().rev() {
        access_delete(root.join(&item.relative), access).await?;
    }
    Ok(())
}

struct TransferProgress {
    total_bytes: u64,
    total_items: usize,
    finished_bytes: u64,
    finished_items: usize,
    current_file_bytes: u64,
    last_sent_at: Option<Instant>,
}

impl TransferProgress {
    fn new(total_bytes: u64, total_items: usize) -> Self {
        Self {
            total_bytes,
            total_items,
            finished_bytes: 0,
            finished_items: 0,
            current_file_bytes: 0,
            last_sent_at: None,
        }
    }

    fn finish_item(&mut self, bytes: u64) {
        self.finished_bytes += bytes;
        self.finished_items += 1;
        self.current_file_bytes = 0;
    }

    /// 跳过的、一次改名就搬完的：算作做完，进度条照样走到头。
    fn skip(&mut self, items: &[TreeItem]) {
        for item in items {
            self.finish_item(item.info.size);
        }
    }

    async fn report(&mut self, task_id: u64, output: &FileOperationEventSender, always: bool) {
        let now = Instant::now();
        if !always && !should_send_byte_progress(self.last_sent_at, now) {
            return;
        }
        self.last_sent_at = Some(now);
        send_file_operation_progress(
            output,
            task_id,
            FileOperationProgressUpdate::Bytes {
                completed_bytes: (self.finished_bytes + self.current_file_bytes)
                    .min(self.total_bytes),
                total_bytes: self.total_bytes,
                completed_items: self.finished_items,
                total_items: Some(self.total_items),
            },
        )
        .await;
    }
}

#[cfg(test)]
#[path = "administrator_transfer_tests.rs"]
mod tests;
