use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::*;
use crate::{TransferEntrySnapshot, TransferEntrySnapshotState};

fn sample_operation() -> QueuedFileOperation {
    QueuedFileOperation::CreateDirectory {
        parent: PathBuf::from("/tmp"),
    }
}

fn sample_transfer_operation() -> QueuedFileOperation {
    QueuedFileOperation::Copy {
        transfers: vec![QueuedTransfer::new(
            PathBuf::from("/tmp/source"),
            PathBuf::from("/tmp/target"),
        )],
    }
}

fn status(queue: &FileOperationQueue, id: u64) -> FileOperationStatus {
    queue
        .tasks()
        .iter()
        .find(|task| task.id == id)
        .expect("task")
        .status
}

/// 任务一入队就开始：一个复制在跑时，后来的改名、新建、回收站、第二个复制都不排队，每个都有自己的驱动。
#[test]
fn every_task_starts_as_soon_as_it_is_queued() {
    let mut queue = FileOperationQueue::new();
    let ids = [
        sample_transfer_operation(),
        sample_operation(),
        QueuedFileOperation::Rename {
            path: PathBuf::from("/tmp/a"),
            new_name: "b".into(),
        },
        QueuedFileOperation::Trash {
            paths: vec![PathBuf::from("/tmp/c")],
        },
        sample_transfer_operation(),
    ]
    .map(|operation| queue.enqueue(operation));

    assert!(ids
        .iter()
        .all(|id| status(&queue, *id) == FileOperationStatus::Running));
    let launched = std::iter::from_fn(|| queue.poll_driver_launch())
        .map(|launch| launch.id)
        .collect::<Vec<_>>();
    assert_eq!(launched, ids);
    assert!(queue.poll_driver_launch().is_none(), "one driver per task");
}

fn incoming(target: &str, state: TransferEntrySnapshotState) -> TransferEntrySnapshot {
    TransferEntrySnapshot {
        target: Arc::from(Path::new(target)),
        is_directory: false,
        completed_bytes: None,
        total_bytes: None,
        state,
    }
}

fn incoming_targets(queue: &FileOperationQueue, directory: &str) -> Vec<PathBuf> {
    queue
        .incoming(Path::new(directory))
        .map(|incoming| {
            let members = incoming.members().list();
            members
                .iter()
                .map(|member| member.target.to_path_buf())
                .collect()
        })
        .unwrap_or_default()
}

/// 传入条目按目标目录分好。来了新的只接在后面，进度变了哪几项还是那几项（排好的占位不用重排）；任务结束
/// 它的条目就没了，别的任务的还在。
#[test]
fn incoming_entries_stay_put_while_their_progress_moves_and_go_with_their_task() {
    use TransferEntrySnapshotState::{Active, Completed, Queued};
    let mut queue = FileOperationQueue::new();
    let first = queue.enqueue(sample_transfer_operation());
    let second = queue.enqueue(sample_transfer_operation());
    queue.update_incoming(second, vec![incoming("/in/c", Queued)]);
    let epoch = |queue: &FileOperationQueue| queue.incoming(Path::new("/in")).unwrap().epoch();
    let before = epoch(&queue);
    queue.update_incoming(
        first,
        vec![
            incoming("/in/a", Queued),
            incoming("/other/d", Queued),
            incoming("/in/b", Queued),
        ],
    );
    let everything = ["/in/c", "/in/a", "/in/b"].map(PathBuf::from);
    assert_eq!(incoming_targets(&queue, "/in"), everything);
    assert_eq!(epoch(&queue), before);

    let halfway = TransferEntrySnapshot {
        completed_bytes: Some(1),
        ..incoming("/in/b", Active)
    };
    queue.update_incoming(first, vec![halfway]);
    assert_eq!(incoming_targets(&queue, "/in"), everything);
    assert_eq!(epoch(&queue), before);
    let progress = |queue: &FileOperationQueue, target: &str| {
        let directory = queue.incoming(Path::new("/in")).unwrap();
        directory.entry(Path::new(target)).unwrap().1
    };
    assert_eq!(progress(&queue, "/in/b").completed_bytes, Some(1));
    assert_eq!(progress(&queue, "/in/a").state, Queued);

    queue.finish(first, FileOperationFinish::Succeeded(Landing::Nowhere));
    assert_eq!(incoming_targets(&queue, "/in"), [PathBuf::from("/in/c")]);
    assert_ne!(epoch(&queue), before);
    assert_eq!(progress(&queue, "/in/c").state, Queued);
    assert!(queue.incoming(Path::new("/other")).is_none());
    // 结束了的任务迟到的变化不再收。
    queue.update_incoming(first, vec![incoming("/in/a", Completed)]);
    assert_eq!(incoming_targets(&queue, "/in"), [PathBuf::from("/in/c")]);
}

#[test]
fn clearing_removes_only_finished_tasks() {
    let mut queue = FileOperationQueue::new();
    let finished = queue.enqueue(sample_operation());
    let running = queue.enqueue(sample_operation());
    queue.finish(finished, FileOperationFinish::Succeeded(Landing::Nowhere));

    queue.clear_terminal_task(running);
    assert_eq!(queue.task_count(), 2);
    queue.clear_terminal_tasks();

    assert_eq!(
        queue.tasks().iter().map(|task| task.id).collect::<Vec<_>>(),
        [running]
    );
    assert_eq!(queue.active_task_ids(), [running].into());
}

#[test]
fn finished_and_unknown_tasks_reject_completion_messages() {
    let mut queue = FileOperationQueue::new();
    let id = queue.enqueue(sample_operation());

    assert_eq!(
        queue.finish(id + 100, FileOperationFinish::Succeeded(Landing::Nowhere)),
        None
    );
    assert_eq!(
        queue.finish(id, FileOperationFinish::Succeeded(Landing::Nowhere)),
        Some(FileOperationTerminalStatus::Completed)
    );
    assert_eq!(
        queue.finish(
            id,
            FileOperationFinish::Failed("late".to_owned(), &FileOperationOutcome::NoHistory)
        ),
        None
    );
    assert_eq!(status(&queue, id), FileOperationStatus::Completed);
    assert_eq!(queue.tasks()[0].progress.fraction(), Some(1.0));
}

/// 取消中收到的失败算取消（底层常把取消包成自己的错误）；暂停的任务取消时先放开暂停。
#[test]
fn cancel_converges_through_the_driver() {
    let mut queue = FileOperationQueue::new();
    let paused = queue.enqueue(sample_operation());
    let controls = queue.poll_driver_launch().unwrap().controls;
    queue.pause(paused);

    queue.cancel(paused);
    assert_eq!(status(&queue, paused), FileOperationStatus::Canceling);
    assert!(controls.checkpoint_now().is_err());
    assert_eq!(
        queue.finish(
            paused,
            FileOperationFinish::Failed("Cancelled".to_owned(), &FileOperationOutcome::NoHistory)
        ),
        Some(FileOperationTerminalStatus::Canceled)
    );
    assert_eq!(queue.tasks()[0].error, None);
    queue.cancel(paused);
    assert_eq!(status(&queue, paused), FileOperationStatus::Canceled);
}

/// 「目标盘放不下」时界面只停运行中的任务、只恢复停着的：用户自己已经暂停的不会被这一下
/// 反过来恢复。
#[test]
fn pause_and_resume_only_move_in_their_own_direction() {
    let mut queue = FileOperationQueue::new();
    let task_id = queue.enqueue(sample_transfer_operation());

    queue.resume(task_id);
    assert_eq!(status(&queue, task_id), FileOperationStatus::Running);
    queue.pause(task_id);
    assert_eq!(status(&queue, task_id), FileOperationStatus::Paused);
    queue.pause(task_id);
    assert_eq!(
        status(&queue, task_id),
        FileOperationStatus::Paused,
        "pausing a paused task leaves it paused"
    );
    queue.toggle_pause(task_id);
    assert_eq!(status(&queue, task_id), FileOperationStatus::Running);
}

/// 面板开着时入队的任务直接算已读；打开面板把所有任务标成已读。
#[test]
fn opening_the_panel_reads_every_task() {
    let mut queue = FileOperationQueue::new();
    let failed = queue.enqueue(sample_operation());
    queue.finish(
        failed,
        FileOperationFinish::Failed("broken".to_owned(), &FileOperationOutcome::NoHistory),
    );
    assert_eq!(queue.unread_count(), 1);
    assert!(queue.has_unread_failed_task());

    queue.open_panel();
    assert_eq!(queue.unread_count(), 0);
    queue.enqueue(sample_operation());
    assert_eq!(queue.unread_count(), 0);
}

#[test]
fn only_completed_failed_and_canceled_statuses_are_terminal() {
    for (status, expected) in [
        (FileOperationStatus::Running, false),
        (FileOperationStatus::Paused, false),
        (FileOperationStatus::Canceling, false),
        (FileOperationStatus::Failed, true),
        (FileOperationStatus::Completed, true),
        (FileOperationStatus::Canceled, true),
    ] {
        assert_eq!(status.is_terminal(), expected, "{status:?}");
    }
}

#[test]
fn completed_warning_keeps_completed_status_and_marks_the_task_for_attention() {
    let mut queue = FileOperationQueue::new();
    queue.enqueue(sample_operation());
    let task_id = queue.tasks()[0].id;

    let terminal_status = queue.finish(
        task_id,
        FileOperationFinish::SucceededWithWarning(
            "undo tracking failed".to_owned(),
            Landing::Nowhere,
        ),
    );

    assert_eq!(
        terminal_status,
        Some(FileOperationTerminalStatus::Completed)
    );
    assert_eq!(queue.tasks()[0].status, FileOperationStatus::Completed);
    assert_eq!(
        queue.tasks()[0].completion_warning.as_deref(),
        Some("undo tracking failed")
    );
    assert!(queue.has_unread_warning_task());
}

#[test]
fn late_cancel_request_keeps_successful_completion_semantics() {
    let mut queue = FileOperationQueue::new();
    queue.enqueue(sample_operation());
    let task_id = queue.tasks()[0].id;
    queue.cancel(task_id);

    assert_eq!(
        queue.finish(task_id, FileOperationFinish::Succeeded(Landing::Nowhere)),
        Some(FileOperationTerminalStatus::Completed)
    );
    assert_eq!(queue.tasks()[0].status, FileOperationStatus::Completed);
}

/// 压缩、解压的暂停现在真的能停住（7z 子进程 SIGSTOP、Rust 实现在读数据处等），
/// 任务行要给暂停按钮；格式转换的外部进程不受监督，不给。
#[test]
fn archive_tasks_offer_pause_but_format_conversion_does_not() {
    let extract = QueuedFileOperation::ExtractArchive {
        request: file_core::ArchiveExtractionRequest::new(
            "/tmp/a.7z",
            file_core::ArchiveExtractionPlacement::Smart,
        )
        .unwrap(),
    };
    let create = QueuedFileOperation::CreateArchive {
        request: file_core::ArchiveCreationRequest {
            sources: [PathBuf::from("/tmp/a")].into(),
            target: PathBuf::from("/tmp/a.zip"),
            format: file_core::ArchiveFormat::Zip,
            compression_level: file_core::ArchiveCompressionLevel::Store,
            password: None,
            volume_size: None,
        },
    };

    assert!(extract.supports_pause());
    assert!(create.supports_pause());
    assert!(!QueuedFileOperation::Convert {
        requests: Vec::new()
    }
    .supports_pause());
}

/// 圆钮看的是全部在做的任务：进度取有比例的平均，全都停着才算暂停。
#[test]
fn the_indicator_sums_up_every_active_task() {
    let mut queue = FileOperationQueue::new();
    let first = queue.enqueue(sample_operation());
    let second = queue.enqueue(sample_operation());
    let third = queue.enqueue(sample_operation());
    let bytes = |completed_bytes| FileOperationProgressUpdate::Bytes {
        completed_bytes,
        total_bytes: 100,
        completed_items: 0,
        total_items: None,
    };
    queue.update_progress(first, bytes(20));
    queue.update_progress(second, bytes(60));
    assert_eq!(queue.indicator_progress(), Some(0.4));

    for task in [first, second] {
        queue.pause(task);
    }
    assert!(!queue.active_work_is_paused(), "the third one still runs");
    queue.pause(third);
    assert!(queue.active_work_is_paused());
}

fn count_file_operation_failure_logs(action: impl FnOnce()) -> usize {
    use std::cell::Cell;
    use std::sync::Once;
    use tracing_subscriber::layer::{Context, SubscriberExt};

    thread_local! {
        static FAILURE_LOGS: Cell<usize> = const { Cell::new(0) };
    }
    static INSTALL_COUNTER: Once = Once::new();

    struct EventName(Option<String>);
    impl tracing::field::Visit for EventName {
        fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
            if field.name() == "event" {
                self.0 = Some(value.to_owned());
            }
        }
        fn record_debug(&mut self, _: &tracing::field::Field, _: &dyn std::fmt::Debug) {}
    }

    struct FailureLogCounter;
    impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for FailureLogCounter {
        fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
            if event.metadata().target() != "app_ui::file_operations" {
                return;
            }
            let mut name = EventName(None);
            event.record(&mut name);
            if name.0.as_deref() == Some("file_operation_failed") {
                FAILURE_LOGS.with(|count| count.set(count.get() + 1));
            }
        }
    }

    INSTALL_COUNTER.call_once(|| {
        tracing::subscriber::set_global_default(
            tracing_subscriber::registry().with(FailureLogCounter),
        )
        .expect("no other test installs a global tracing subscriber");
    });
    FAILURE_LOGS.with(|count| count.set(0));
    action();
    FAILURE_LOGS.with(Cell::get)
}

#[test]
fn failed_operation_records_once_but_cancel_completion_does_not() {
    let mut failed_queue = FileOperationQueue::new();
    failed_queue.enqueue(sample_operation());
    let failed_task_id = failed_queue.tasks()[0].id;
    let mut canceled_queue = FileOperationQueue::new();
    canceled_queue.enqueue(sample_operation());
    let canceled_task_id = canceled_queue.tasks()[0].id;
    canceled_queue.cancel(canceled_task_id);

    let failure_logs = count_file_operation_failure_logs(|| {
        assert_eq!(
            failed_queue.finish(
                failed_task_id,
                FileOperationFinish::Failed(
                    "create failed".to_owned(),
                    &FileOperationOutcome::NoHistory
                ),
            ),
            Some(FileOperationTerminalStatus::Failed)
        );
        assert_eq!(
            failed_queue.finish(
                failed_task_id,
                FileOperationFinish::Failed(
                    "duplicate failure".to_owned(),
                    &FileOperationOutcome::NoHistory
                ),
            ),
            None
        );
        assert_eq!(
            canceled_queue.finish(
                canceled_task_id,
                FileOperationFinish::Failed(
                    "cancelled".to_owned(),
                    &FileOperationOutcome::NoHistory
                ),
            ),
            Some(FileOperationTerminalStatus::Canceled)
        );
    });

    assert_eq!(failure_logs, 1);
    assert_eq!(failed_queue.tasks()[0].status, FileOperationStatus::Failed);
    assert_eq!(
        failed_queue.tasks()[0].error.as_deref(),
        Some("create failed")
    );
    assert_eq!(
        canceled_queue.tasks()[0].status,
        FileOperationStatus::Canceled
    );
    assert_eq!(canceled_queue.tasks()[0].error, None);
}

/// 同一个文件上连着改两次：前一次做完了才轮到后一次；别的操作不用等。做得快的不在任务列表里露面。
#[test]
fn tag_changes_run_one_after_another_and_quick_ones_are_not_listed() {
    let mut queue = FileOperationQueue::new();
    let change = |queue: &mut FileOperationQueue| {
        queue.enqueue(QueuedFileOperation::ChangeTags {
            paths: [PathBuf::from("/a")].into(),
            change: file_core::TagChange::Edits(Vec::new()),
        })
    };
    let (first, second) = (change(&mut queue), change(&mut queue));
    let other = queue.enqueue(sample_operation());
    let launched = |queue: &mut FileOperationQueue| -> Vec<u64> {
        std::iter::from_fn(|| queue.poll_driver_launch())
            .map(|task| task.id)
            .collect()
    };
    assert_eq!(launched(&mut queue), [first, other]);
    assert_eq!(queue.task_count(), 1);

    queue.finish(first, FileOperationFinish::Succeeded(Landing::Nowhere));
    queue.clear_terminal_task(first);
    assert_eq!(launched(&mut queue), [second]);
    queue.update_progress(
        second,
        FileOperationProgressUpdate::IndeterminateItems {
            completed: 1,
            total: 2,
        },
    );
    assert_eq!(queue.task_count(), 2);
}
