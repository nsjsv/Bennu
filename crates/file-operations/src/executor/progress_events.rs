//! 发往界面的进度事件（复制、移动以外的操作共用：它们没有传入目标目录的占位条目）。

use std::time::Instant;

use file_core::ArchiveProgress;

use super::progress_due;
use crate::{
    CurrentFileProgress, FileOperationEvent, FileOperationEventSender, FileOperationProgressUpdate,
};

/// 一项一项做的任务（放进回收站、恢复、永久删除、建链接、一个个跑的命令……）做完了几项。一项可能
/// 只要几微秒：每项都发，10 万项就是 10 万条消息，界面一小批一小批地收、每批重建一次界面，卡住
/// 几十秒。和字节进度同样的间隔发；最后一项总是发，完成数不会停在上一次发的地方。
pub(crate) struct ItemCountReporter<'a> {
    output: &'a FileOperationEventSender,
    task_id: u64,
    last_sent_at: Option<Instant>,
}

impl<'a> ItemCountReporter<'a> {
    pub(crate) fn new(output: &'a FileOperationEventSender, task_id: u64) -> Self {
        Self {
            output,
            task_id,
            last_sent_at: None,
        }
    }

    pub(crate) async fn finished(&mut self, completed: usize, total: usize) {
        let now = Instant::now();
        if completed < total && !progress_due(self.last_sent_at, now) {
            return;
        }
        self.last_sent_at = Some(now);
        send_file_operation_progress(
            self.output,
            self.task_id,
            FileOperationProgressUpdate::IndeterminateItems { completed, total },
        )
        .await;
    }
}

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
