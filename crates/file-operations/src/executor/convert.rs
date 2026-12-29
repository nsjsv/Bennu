use file_core::{convert_file_with_controls, ConversionRequest, FileError, FileOperationControls};

use super::ItemCountReporter;
use crate::{file_error_text, FileOperationEventSender, FileOperationOutcome};

pub(super) async fn run_queued_convert(
    requests: Vec<ConversionRequest>,
    mut controls: FileOperationControls,
    task_id: u64,
    output: &FileOperationEventSender,
) -> Result<FileOperationOutcome, String> {
    controls
        .wait_until_running()
        .await
        .map_err(|error| file_error_text(&error))?;

    let total_items = requests.len();
    let mut progress = ItemCountReporter::new(output, task_id);
    let mut failures = Vec::new();
    let mut outputs = Vec::new();
    for (index, request) in requests.into_iter().enumerate() {
        match convert_file_with_controls(request, &controls).await {
            Ok(converted) => outputs.push(converted.output),
            // 取消/停机让整个任务终止,由队列按取消语义收敛。
            Err(error @ (FileError::Cancelled | FileError::ApplicationStopping)) => {
                return Err(file_error_text(&error));
            }
            Err(other) => failures.push(file_error_text(&other)),
        }
        progress.finished(index + 1, total_items).await;
    }

    // 一个都没成功按失败处理;部分失败保持成功 + warning 清单。
    if total_items > 0 && failures.len() == total_items {
        return Err(failures.join("; "));
    }
    Ok(FileOperationOutcome::Convert { failures, outputs })
}
