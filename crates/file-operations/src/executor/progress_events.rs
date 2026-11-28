//! 发往界面的进度事件（不带占位条目的那几种操作共用）。

use file_core::ArchiveProgress;

use crate::{
    CurrentFileProgress, FileOperationEvent, FileOperationEventSender, FileOperationProgressUpdate,
};

pub(crate) async fn send_archive_progress(
    output: &FileOperationEventSender,
    task_id: u64,
    progress: ArchiveProgress,
) {
    send_file_operation_progress(output, task_id, archive_progress_update(progress)).await;
}

pub(crate) async fn send_file_operation_progress(
    output: &FileOperationEventSender,
    task_id: u64,
    progress: FileOperationProgressUpdate,
) {
    let _ = output
        .send(FileOperationEvent::Progressed {
            task_id,
            update: progress,
            entries: Vec::new(),
        })
        .await;
}

/// 度量由产出方选定：按条目算的发 `Transfer`（可带当前文件），按字节算的
/// 发 `Bytes`。分母为 0 时进度模型自己不出比例，这里不必再分支。
fn archive_progress_update(progress: ArchiveProgress) -> FileOperationProgressUpdate {
    match progress {
        ArchiveProgress::Entries {
            completed_entries,
            total_entries,
            bytes,
            current_entry,
        } => FileOperationProgressUpdate::Transfer {
            completed_items: completed_entries,
            total_items: total_entries,
            bytes,
            current_file: current_entry.map(|entry| CurrentFileProgress {
                name: entry.name,
                completed_bytes: entry.completed_bytes,
                total_bytes: entry.total_bytes,
            }),
        },
        ArchiveProgress::Bytes {
            completed_bytes,
            total_bytes,
            completed_entries,
            total_entries,
        } => FileOperationProgressUpdate::Bytes {
            completed_bytes,
            total_bytes,
            completed_items: completed_entries,
            total_items: total_entries,
        },
    }
}
