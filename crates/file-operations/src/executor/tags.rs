//! 改标签：一批文件逐个读、改、写。一个改不了的不拦别的，没改成的按原因说各有几个。

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use file_core::{AttributeAccessError, FileOperationControls, FileTagChange};

use super::{progress_due, send_file_operation_progress};
use crate::{
    FileOperationCompletion, FileOperationEventSender, FileOperationOutcome,
    FileOperationProgressUpdate,
};

/// 一趟交给阻塞线程这么多个：一个文件只有几微秒，逐个来回倒比改它还慢；取消、暂停要等这一趟做完。
const CHANGED_TOGETHER: usize = 256;

type TagChangeResult = Result<Option<FileTagChange>, AttributeAccessError>;

pub(super) async fn run_tag_changes<Item: Send + 'static>(
    items: Vec<Item>,
    mut controls: FileOperationControls,
    task_id: u64,
    output: &FileOperationEventSender,
    change_file: impl Fn(Item) -> (TagChangeResult, PathBuf) + Send + Sync + 'static,
) -> FileOperationCompletion {
    let total = items.len();
    let change_file = Arc::new(change_file);
    let mut last_sent_at = Instant::now();
    let mut changes = Vec::new();
    let mut failures = FailureReasons::default();
    let mut finished = 0;
    let mut items = items.into_iter();
    loop {
        let together: Vec<Item> = items.by_ref().take(CHANGED_TOGETHER).collect();
        if together.is_empty() {
            break;
        }
        if controls.wait_until_running().await.is_err() {
            return FileOperationCompletion::Canceled(FileOperationOutcome::TagsChanged {
                changes,
            });
        }
        finished += together.len();
        let change_file = Arc::clone(&change_file);
        let results = tokio::task::spawn_blocking(move || {
            together
                .into_iter()
                .map(|item| change_file(item))
                .collect::<Vec<_>>()
        })
        .await
        .expect("改标签的线程不会崩");
        for (result, path) in results {
            match result {
                Ok(change) => changes.extend(change),
                Err(error) => {
                    tracing::warn!(
                        target: "app_ui::file_operations",
                        event = "tags_not_changed",
                        path = %path.display(),
                        reason = ?error,
                        "the tags of a file could not be changed"
                    );
                    failures.add(&error);
                }
            }
        }
        // 多半几毫秒就做完，任务列表里不闪一下（`FileOperationTask::is_listed`）：做了一会儿才报进度。
        let now = Instant::now();
        if progress_due(Some(last_sent_at), now) {
            last_sent_at = now;
            let update = FileOperationProgressUpdate::IndeterminateItems {
                completed: finished,
                total,
            };
            send_file_operation_progress(output, task_id, update).await;
        }
    }
    let outcome = FileOperationOutcome::TagsChanged { changes };
    match failures.text() {
        None => FileOperationCompletion::Succeeded(outcome),
        Some(reasons) => FileOperationCompletion::Failed {
            error: tr!("Tags were not changed on some items. %1", reasons),
            partial_outcome: outcome,
        },
    }
}

/// 没改成的原因，各有几个，按第一次碰到的先后。
#[derive(Default)]
struct FailureReasons(Vec<(String, usize)>);

impl FailureReasons {
    fn add(&mut self, error: &AttributeAccessError) {
        let reason = tag_access_error_text(error);
        match self.0.iter_mut().find(|(known, _)| *known == reason) {
            Some((_, count)) => *count += 1,
            None => self.0.push((reason, 1)),
        }
    }

    fn text(&self) -> Option<String> {
        let reasons: Vec<String> = self
            .0
            .iter()
            .map(|(reason, count)| tr!("%1 items: %2", count, reason))
            .collect();
        (!reasons.is_empty()).then(|| reasons.join(&tr!("; ")))
    }
}

pub fn tag_access_error_text(error: &AttributeAccessError) -> String {
    match error {
        AttributeAccessError::Unsupported => tr!("This location can't store tags"),
        AttributeAccessError::PermissionDenied => tr!("No permission to change the tags"),
        AttributeAccessError::TooLarge => tr!("Too many tags for this file system"),
        AttributeAccessError::Missing => tr!("The item no longer exists"),
        AttributeAccessError::Other(detail) => detail.clone(),
    }
}

#[cfg(test)]
#[path = "tags_tests.rs"]
mod tests;
