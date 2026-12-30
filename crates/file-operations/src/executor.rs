use std::ffi::OsString;
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use file_core::{
    create_archive_with_controls_and_progress, create_directory_at_available_name,
    create_empty_file_at_available_name, create_symbolic_links, delete_path_permanently,
    extract_archive_with_controls_and_progress, rename_entry, ArchiveCreationRequest,
    ArchiveExtractionRequest, ArchiveProgress, FileError, FileOperationControls,
    SymbolicLinkRequest, TrashRestoreEntry, TrashVerificationBatch,
};

use crate::FileOperationProgressUpdate;
use crate::{
    file_error_text, new_directory_name, FileOperationEventSender, QueuedFileOperation,
    RunningFileOperation,
};
use crate::{FileOperationCompletion, FileOperationOutcome, RenameRejection};

use self::batch_rename::{rename_failure_text, run_queued_batch_rename};
use self::convert::run_queued_convert;
use self::entry_gathering::{
    run_queued_create_directories, run_queued_gather_selection_into_new_folder,
    run_queued_make_missing_directories, run_queued_ungather_new_folder,
};
use self::extract_members::run_queued_extract_archive_members;
use self::step_pacer::QueuedStepPacer;
use self::transfers::wait_for_space;

const BYTE_PROGRESS_UI_INTERVAL: Duration = file_core::PROGRESS_REPORT_INTERVAL;

fn progress_due(last_sent_at: Option<Instant>, now: Instant) -> bool {
    match last_sent_at {
        Some(last_sent_at) => now.duration_since(last_sent_at) >= BYTE_PROGRESS_UI_INTERVAL,
        None => true,
    }
}

/// 跑完一个任务,进度类事件经 `events` 汇报,终态作为返回值交回。
/// `events` 在返回时随之关闭,接收方据此知道事件已发完。
pub async fn run_file_operation(
    task: RunningFileOperation,
    events: FileOperationEventSender,
) -> FileOperationCompletion {
    let RunningFileOperation {
        id: task_id,
        operation,
        controls,
    } = task;
    let output = &events;
    let result = match Arc::unwrap_or_clone(operation) {
        QueuedFileOperation::Rename { path, new_name } => {
            return run_queued_rename(path, new_name, controls, task_id, output).await;
        }
        QueuedFileOperation::AdministratorChange(change) => {
            return administrator_change::run_administrator_change(
                change, controls, task_id, output,
            )
            .await;
        }
        QueuedFileOperation::BatchRename { items } => {
            send_file_operation_progress(
                output,
                task_id,
                FileOperationProgressUpdate::Indeterminate,
            )
            .await;
            let total_items = items.len();
            match run_queued_batch_rename(items, controls).await {
                Ok(outcome) => {
                    send_file_operation_progress(
                        output,
                        task_id,
                        FileOperationProgressUpdate::IndeterminateItems {
                            completed: total_items,
                            total: total_items,
                        },
                    )
                    .await;
                    Ok(outcome)
                }
                Err(error) => Err(error),
            }
        }
        QueuedFileOperation::CreateDirectory { parent } => {
            run_queued_create_directory(parent, controls, task_id, output).await
        }
        QueuedFileOperation::CreateDirectories {
            parent,
            names,
            gather_sources,
        } => {
            run_queued_create_directories(parent, names, gather_sources, controls, task_id, output)
                .await
        }
        QueuedFileOperation::MakeMissingDirectories { directories } => {
            run_queued_make_missing_directories(directories, controls, task_id, output).await
        }
        QueuedFileOperation::CreateEmptyFile { parent, name } => {
            run_queued_create_empty_file(parent.join(name), controls, task_id, output).await
        }
        QueuedFileOperation::Trash { paths } => {
            return run_queued_trash(paths, controls, task_id, output).await;
        }
        QueuedFileOperation::Restore { entries } => {
            return run_queued_restore(entries, controls, task_id, output).await;
        }
        QueuedFileOperation::DeleteTrashEntries { entries } => {
            run_queued_delete_trash_entries(entries, controls, task_id, output).await
        }
        QueuedFileOperation::DeletePermanently { paths } => {
            run_queued_delete_permanently(paths, controls, task_id, output).await
        }
        QueuedFileOperation::EmptyTrash => run_queued_empty_trash(controls, task_id, output).await,
        // 副本走复制管线;完成后由 UI 按 duplicate_selection_targets 选中。
        QueuedFileOperation::Copy { transfers } | QueuedFileOperation::Duplicate { transfers } => {
            return run_queued_transfers(
                transfers,
                controls,
                task_id,
                output,
                QueuedTransferMode::Copy,
            )
            .await;
        }
        QueuedFileOperation::GatherSelectionIntoNewFolder { directory, sources } => {
            run_queued_gather_selection_into_new_folder(
                directory, sources, controls, task_id, output,
            )
            .await
        }
        QueuedFileOperation::UngatherNewFolder {
            directory,
            restore_targets,
            created_directories,
        } => {
            run_queued_ungather_new_folder(
                directory,
                restore_targets,
                created_directories,
                controls,
                task_id,
                output,
            )
            .await
        }
        QueuedFileOperation::CreateSymbolicLinks { links } => {
            run_queued_create_symbolic_links(links, controls, task_id, output).await
        }
        QueuedFileOperation::Move { transfers } => {
            return run_queued_transfers(
                transfers,
                controls,
                task_id,
                output,
                QueuedTransferMode::Move,
            )
            .await;
        }
        QueuedFileOperation::CreateArchive { request } => {
            run_queued_create_archive(request, controls, task_id, output).await
        }
        QueuedFileOperation::ExtractArchive { request } => {
            run_queued_extract_archive(request, controls, task_id, output).await
        }
        QueuedFileOperation::CheckArchive { request } => {
            run_archive_operation(task_id, output, |progress| {
                file_core::check_archive_with_controls_and_progress(request, controls, progress)
            })
            .await
            .map(|()| FileOperationOutcome::NoHistory)
            .map_err(|error| file_error_text(&error))
        }
        QueuedFileOperation::ExtractArchiveMembers {
            sources,
            destination,
            password,
        } => {
            run_queued_extract_archive_members(
                sources,
                destination,
                password,
                controls,
                task_id,
                output,
            )
            .await
        }
        QueuedFileOperation::Convert { requests } => {
            run_queued_convert(requests, controls, task_id, output).await
        }
        QueuedFileOperation::AdministratorTransfer {
            kind,
            transfers,
            access,
        } => {
            administrator_transfer::run_administrator_transfer(
                kind, transfers, access, controls, task_id, output,
            )
            .await
        }
        QueuedFileOperation::ChangeTags { paths, change } => {
            let change = Arc::new(change);
            let paths = paths.to_vec();
            return tags::run_tag_changes(paths, controls, task_id, output, move |path| {
                (file_core::change_file_tags(&path, &change), path)
            })
            .await;
        }
        QueuedFileOperation::ReplayTags { changes } => {
            return tags::run_tag_changes(changes, controls, task_id, output, |change| {
                (file_core::replay_file_tags(&change), change.path)
            })
            .await;
        }
        QueuedFileOperation::RunCommands { invocations } => {
            run_commands::run_queued_commands(invocations, controls, task_id, output).await
        }
    };

    FileOperationCompletion::from_result(result)
}

async fn run_queued_extract_archive(
    request: ArchiveExtractionRequest,
    controls: FileOperationControls,
    task_id: u64,
    output: &FileOperationEventSender,
) -> Result<FileOperationOutcome, String> {
    extract_where_it_fits(&controls, task_id, output, |progress| {
        extract_archive_with_controls_and_progress(request.clone(), controls.clone(), progress)
    })
    .await
    .map(|extracted| FileOperationOutcome::Extracted {
        placed: extracted.placed,
    })
    .map_err(|error| file_error_text(&error))
}

/// 整包解压、单独解成员共用：放不下时它们什么都没写就停下，问过用户、腾出地方了从头再来。
pub(crate) async fn extract_where_it_fits<Operation, Produced>(
    controls: &FileOperationControls,
    task_id: u64,
    output: &FileOperationEventSender,
    extract: impl Fn(Box<dyn FnMut(ArchiveProgress) + Send>) -> Operation,
) -> Result<Produced, FileError>
where
    Operation: Future<Output = Result<Produced, FileError>>,
{
    loop {
        match run_archive_operation(task_id, output, &extract).await {
            Err(FileError::NotEnoughSpace(shortage)) => {
                wait_for_space(shortage, controls, task_id, output).await?;
            }
            finished => return finished,
        }
    }
}

async fn run_queued_create_archive(
    request: ArchiveCreationRequest,
    controls: FileOperationControls,
    task_id: u64,
    output: &FileOperationEventSender,
) -> Result<FileOperationOutcome, String> {
    run_archive_operation(task_id, output, |progress| {
        create_archive_with_controls_and_progress(request, controls, progress)
    })
    .await
    .map(|archive| FileOperationOutcome::CreatedArchive { archive })
    .map_err(|error| file_error_text(&error))
}

/// 压缩、解压、包内成员提取同一套转发：产出方随时写最新进度，这里按界面
/// 间隔取最新的发出去；结束前补发最后一份，进度不会停在上一次节流点。
pub(crate) async fn run_archive_operation<Operation, Produced>(
    task_id: u64,
    output: &FileOperationEventSender,
    start: impl FnOnce(Box<dyn FnMut(ArchiveProgress) + Send>) -> Operation,
) -> Result<Produced, FileError>
where
    Operation: Future<Output = Result<Produced, FileError>>,
{
    send_file_operation_progress(output, task_id, FileOperationProgressUpdate::Indeterminate).await;
    let (progress_sender, mut progress_receiver) = tokio::sync::watch::channel(None);
    let mut operation = Box::pin(start(Box::new(move |progress| {
        progress_sender.send_replace(Some(progress));
    })));
    let mut progress_open = true;
    let mut last_progress_sent = None;
    let mut last_progress_sent_at = None;

    loop {
        tokio::select! {
            changed = progress_receiver.changed(), if progress_open => {
                match changed {
                    Ok(()) => {
                        let now = Instant::now();
                        if progress_due(last_progress_sent_at, now) {
                            let progress = progress_receiver.borrow_and_update().clone();
                            if let Some(progress) = progress {
                                send_archive_progress(output, task_id, progress.clone()).await;
                                last_progress_sent = Some(progress);
                                last_progress_sent_at = Some(now);
                            }
                        }
                    }
                    Err(_) => progress_open = false,
                }
            }
            outcome = &mut operation => {
                let latest_progress = progress_receiver.borrow_and_update().clone();
                if let Some(progress) = latest_progress.filter(|progress| Some(progress) != last_progress_sent.as_ref()) {
                    send_archive_progress(output, task_id, progress).await;
                }
                return outcome;
            }
        }
    }
}

/// 名字被占用、不合法或文件系统不能安全改名时结果是"被拒"而不是失败：
/// 界面据此让用户换个名字。
async fn run_queued_rename(
    path: PathBuf,
    new_name: OsString,
    mut controls: FileOperationControls,
    task_id: u64,
    output: &FileOperationEventSender,
) -> FileOperationCompletion {
    send_file_operation_progress(output, task_id, FileOperationProgressUpdate::Indeterminate).await;
    if let Err(error) = controls.wait_until_running().await {
        return FileOperationCompletion::from_result(Err(file_error_text(&error)));
    }
    let target = match rename_entry(path.clone(), new_name.clone()).await {
        Ok(target) => target,
        Err(error) => {
            return match RenameRejection::from_error(&error) {
                Some(reason) => FileOperationCompletion::RenameRejected {
                    path,
                    attempted_name: new_name,
                    reason,
                },
                None => FileOperationCompletion::from_result(Err(rename_failure_text(
                    &error,
                    bennu_localization::current_language(),
                ))),
            };
        }
    };
    send_file_operation_progress(
        output,
        task_id,
        FileOperationProgressUpdate::IndeterminateItems {
            completed: 1,
            total: 1,
        },
    )
    .await;
    FileOperationCompletion::Succeeded(FileOperationOutcome::Rename {
        from: path,
        to: target,
    })
}

async fn run_queued_create_directory(
    parent: PathBuf,
    mut controls: FileOperationControls,
    task_id: u64,
    output: &FileOperationEventSender,
) -> Result<FileOperationOutcome, String> {
    controls
        .wait_until_running()
        .await
        .map_err(|error| file_error_text(&error))?;
    // 被占用时 file-core 原子创建并续编号（基名 2、基名 3…）。
    let path = create_directory_at_available_name(parent.join(new_directory_name()))
        .await
        .map_err(|error| file_error_text(&error))?;
    send_file_operation_progress(
        output,
        task_id,
        FileOperationProgressUpdate::IndeterminateItems {
            completed: 1,
            total: 1,
        },
    )
    .await;
    Ok(FileOperationOutcome::CreateDirectory { path })
}

async fn run_queued_create_empty_file(
    preferred: PathBuf,
    mut controls: FileOperationControls,
    task_id: u64,
    output: &FileOperationEventSender,
) -> Result<FileOperationOutcome, String> {
    controls
        .wait_until_running()
        .await
        .map_err(|error| file_error_text(&error))?;
    let path = create_empty_file_at_available_name(preferred)
        .await
        .map_err(|error| file_error_text(&error))?;
    send_file_operation_progress(
        output,
        task_id,
        FileOperationProgressUpdate::IndeterminateItems {
            completed: 1,
            total: 1,
        },
    )
    .await;
    Ok(FileOperationOutcome::CreateEmptyFile { path })
}

async fn run_queued_create_symbolic_links(
    links: Vec<crate::SymbolicLinkCreation>,
    mut controls: FileOperationControls,
    task_id: u64,
    output: &FileOperationEventSender,
) -> Result<FileOperationOutcome, String> {
    let requests = links
        .into_iter()
        .map(|link| SymbolicLinkRequest {
            preferred_link: link.link_path,
            target: link.target_path,
            name_kind: link.name_kind,
        })
        .collect();
    let mut pacer = QueuedStepPacer::new(&mut controls, output, task_id);
    // 建成的链接不进撤销历史、也不选中，实际路径（可能已续编号）由目录刷新呈现。
    create_symbolic_links(requests, &mut pacer)
        .await
        .map_err(|error| file_error_text(&error))?;
    Ok(FileOperationOutcome::NoHistory)
}

/// 能做的都做了：有没做成的就按失败收尾，做成的那部分照样报出去（能撤销、能接着做剩下的）。
fn settled(outcome: FileOperationOutcome, error: Option<FileError>) -> FileOperationCompletion {
    match error {
        None => FileOperationCompletion::Succeeded(outcome),
        Some(FileError::Cancelled | FileError::ApplicationStopping) => {
            FileOperationCompletion::Canceled(outcome)
        }
        Some(error) => FileOperationCompletion::Failed {
            error: file_error_text(&error),
            partial_outcome: outcome,
        },
    }
}

/// 一项一项做，返回做成的和第一个错误：一项出错不拦其它项，不然每次重来都停在同一项上，后面的永远轮不到。
/// 取消、程序退出时停下。
async fn each_item<Item, Done, Step>(
    items: Vec<Item>,
    mut controls: FileOperationControls,
    task_id: u64,
    output: &FileOperationEventSender,
    mut step: impl FnMut(Item) -> Step,
) -> (Vec<Done>, Option<FileError>)
where
    Step: Future<Output = Result<Done, FileError>>,
{
    let total = items.len();
    let mut done = Vec::with_capacity(total);
    let mut first_error = None;
    let mut progress = ItemCountReporter::new(output, task_id);
    for (index, item) in items.into_iter().enumerate() {
        if let Err(interrupted) = controls.wait_until_running().await {
            return (done, Some(interrupted));
        }
        match step(item).await {
            Ok(item) => done.push(item),
            Err(error) => {
                first_error.get_or_insert(error);
            }
        }
        progress.finished(index + 1, total).await;
    }
    (done, first_error)
}

/// 一起放回收站的个数：再多也快不了多少，取消、暂停却要等这一批放完。
const TRASHED_TOGETHER: usize = 64;

async fn run_queued_trash(
    paths: Vec<PathBuf>,
    mut controls: FileOperationControls,
    task_id: u64,
    output: &FileOperationEventSender,
) -> FileOperationCompletion {
    let total = paths.len();
    let mut entries = Vec::new();
    let mut progress = ItemCountReporter::new(output, task_id);
    let mut untrashable = Vec::new();
    let mut first_error = None;
    let mut interrupted = None;
    for (index, together) in paths.chunks(TRASHED_TOGETHER).enumerate() {
        if interrupted.is_none() {
            interrupted = controls.wait_until_running().await.err();
        }
        if interrupted.is_some() {
            break;
        }
        let trashed = file_core::trash_paths(together, &controls.cancellation_token()).await;
        for (path, trashed) in together.iter().zip(trashed) {
            match trashed {
                Ok(entry) => entries.push(entry),
                Err(FileError::TrashUnavailable { reason, .. }) => {
                    tracing::warn!(
                        target: "app_ui::file_operations",
                        event = "trash_unavailable",
                        path = %path.display(),
                        %reason,
                        "item cannot be moved to Trash; asking to delete it permanently"
                    );
                    untrashable.push(path.clone());
                }
                Err(error @ FileError::Cancelled) => {
                    interrupted.get_or_insert(error);
                }
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            }
        }
        let looked_at = index * TRASHED_TOGETHER + together.len();
        progress.finished(looked_at, total).await;
    }
    let outcome = FileOperationOutcome::Trash {
        entries,
        untrashable,
    };
    settled(outcome, interrupted.or(first_error))
}

async fn run_queued_restore(
    entries: Vec<TrashRestoreEntry>,
    controls: FileOperationControls,
    task_id: u64,
    output: &FileOperationEventSender,
) -> FileOperationCompletion {
    let batch = TrashVerificationBatch::new();
    let restore = |entry: TrashRestoreEntry| {
        let batch = batch.clone();
        async move {
            let restored_path = batch.restore_entry(entry.clone()).await?;
            Ok((entry, restored_path))
        }
    };
    let (restored, error) = each_item(entries, controls, task_id, output, restore).await;
    let (entries, restored_paths) = restored.into_iter().unzip();
    let outcome = FileOperationOutcome::Restore {
        entries,
        restored_paths,
    };
    settled(outcome, error)
}

async fn run_queued_delete_trash_entries(
    entries: Vec<TrashRestoreEntry>,
    controls: FileOperationControls,
    task_id: u64,
    output: &FileOperationEventSender,
) -> Result<FileOperationOutcome, String> {
    let batch = TrashVerificationBatch::new();
    let delete = |entry| {
        let batch = batch.clone();
        async move { batch.delete_entry(entry).await }
    };
    match each_item(entries, controls, task_id, output, delete).await {
        (_, None) => Ok(FileOperationOutcome::NoHistory),
        (_, Some(error)) => Err(file_error_text(&error)),
    }
}

async fn run_queued_delete_permanently(
    paths: Vec<PathBuf>,
    controls: FileOperationControls,
    task_id: u64,
    output: &FileOperationEventSender,
) -> Result<FileOperationOutcome, String> {
    match each_item(paths, controls, task_id, output, delete_path_permanently).await {
        (_, None) => Ok(FileOperationOutcome::NoHistory),
        (_, Some(error)) => Err(file_error_text(&error)),
    }
}

async fn run_queued_empty_trash(
    mut controls: FileOperationControls,
    task_id: u64,
    output: &FileOperationEventSender,
) -> Result<FileOperationOutcome, String> {
    send_file_operation_progress(output, task_id, FileOperationProgressUpdate::Indeterminate).await;
    controls
        .wait_until_running()
        .await
        .map_err(|error| file_error_text(&error))?;
    file_core::empty_trash_with_cancellation(controls.cancellation_token())
        .await
        .map_err(|error| file_error_text(&error))?;
    Ok(FileOperationOutcome::NoHistory)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QueuedTransferMode {
    Copy,
    Move,
}

mod administrator_change;
mod administrator_transfer;
pub use administrator_transfer::check_administrator_transfer_conflicts;
pub use run_commands::program_exit_reason;
pub use tags::tag_access_error_text;
mod batch_rename;
mod convert;
mod entry_gathering;
mod extract_members;
mod progress_events;
mod run_commands;
mod step_pacer;
mod tags;
mod transfers;

#[cfg(test)]
mod archive_progress_tests;
#[cfg(test)]
mod extraction_tests;
#[cfg(test)]
mod item_count_tests;

use progress_events::{send_archive_progress, send_file_operation_progress, ItemCountReporter};
use transfers::run_queued_transfers;
