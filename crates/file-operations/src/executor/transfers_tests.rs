//! 复制、移动驱动：一项出错不拦其它项、移动成批报出、放不下先问。

use std::os::fd::AsRawFd;
use std::path::Path;
use std::time::Duration;

use super::*;
use crate::{FileOperationQueue, QueuedFileOperation};

/// 等事件最多这么久：没拦住时测试直接失败，不会一直挂着。
const EVENT_TIMEOUT: Duration = Duration::from_secs(30);

async fn run(
    transfers: Vec<QueuedTransfer>,
    mode: QueuedTransferMode,
) -> (FileOperationCompletion, Vec<FileOperationEvent>) {
    let mut queue = FileOperationQueue::new();
    let task_id = queue.enqueue(match mode {
        QueuedTransferMode::Copy => QueuedFileOperation::Copy {
            transfers: transfers.clone(),
        },
        QueuedTransferMode::Move => QueuedFileOperation::Move {
            transfers: transfers.clone(),
        },
    });
    let running = queue.poll_driver_launch().unwrap();
    let (output, mut received) = tokio::sync::mpsc::channel(64);
    let collect = tokio::spawn(async move {
        let mut events = Vec::new();
        while let Some(event) = received.recv().await {
            events.push(event);
        }
        events
    });
    let completion =
        run_queued_transfers(transfers, running.controls, task_id, &output, mode).await;
    drop(output);
    (completion, collect.await.unwrap())
}

/// 一项读不了，其它项照常做完；任务按出错的那个失败，部分结果里是做成的那些。
#[tokio::test]
async fn one_failing_item_does_not_stop_the_others() {
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::tempdir().unwrap();
    let sources = directory.path().join("sources");
    let targets = directory.path().join("targets");
    std::fs::create_dir_all(sources.join("locked/inner")).unwrap();
    std::fs::create_dir(&targets).unwrap();
    std::fs::set_permissions(
        sources.join("locked/inner"),
        std::fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    let mut transfers = vec![QueuedTransfer::new(
        sources.join("locked"),
        targets.join("locked"),
    )];
    for index in 0..20 {
        let name = format!("file-{index:02}");
        std::fs::write(sources.join(&name), name.as_bytes()).unwrap();
        transfers.push(QueuedTransfer::new(
            sources.join(&name),
            targets.join(&name),
        ));
    }

    let (completion, events) = run(transfers.clone(), QueuedTransferMode::Copy).await;
    std::fs::set_permissions(
        sources.join("locked/inner"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();

    let FileOperationCompletion::Failed {
        partial_outcome:
            FileOperationOutcome::Copy {
                transfers: done,
                left_behind,
                ..
            },
        ..
    } = completion
    else {
        panic!("the unreadable item fails the task: {completion:?}");
    };
    assert_eq!(done.len(), 20);
    // 放了一半的那个文件夹另外报出去，撤销收得走。
    assert_eq!(left_behind, [targets.join("locked")]);
    for transfer in &transfers[1..] {
        assert_eq!(
            std::fs::read(&transfer.target).unwrap(),
            std::fs::read(&transfer.source).unwrap()
        );
    }
    // 最后一条进度：文件全部算进去了。
    let last = events.iter().rev().find_map(|event| match event {
        FileOperationEvent::Progressed {
            update:
                crate::FileOperationProgressUpdate::Transfer {
                    completed_items,
                    total_items,
                    ..
                },
            ..
        } => Some((*completed_items, *total_items)),
        _ => None,
    });
    assert_eq!(last, Some((21, 21)));
}

/// 移动好的项随进度成批报出（界面据此立刻迁移路径），一批不大过界面一帧收得下的；同盘改名没有占位变化。
#[tokio::test]
async fn moves_are_reported_in_batches_and_renames_show_no_placeholders() {
    let directory = tempfile::tempdir().unwrap();
    let transfers = (0..ITEMS_PER_EVENT + 1)
        .map(|index| {
            let source = directory.path().join(format!("a-{index}"));
            std::fs::write(&source, b"x").unwrap();
            QueuedTransfer::new(source, directory.path().join(format!("b-{index}")))
        })
        .collect::<Vec<_>>();

    let (completion, events) = run(transfers.clone(), QueuedTransferMode::Move).await;

    assert!(
        matches!(completion, FileOperationCompletion::Succeeded(_)),
        "{completion:?}"
    );
    let batches = events.iter().filter_map(|event| match event {
        FileOperationEvent::MovesRenamed { moves, .. } => Some(moves),
        _ => None,
    });
    assert!(batches.clone().all(|moves| moves.len() <= ITEMS_PER_EVENT));
    let mut moved = batches
        .flatten()
        .map(|transfer| transfer.target.clone())
        .collect::<Vec<_>>();
    moved.sort();
    let mut expected = transfers
        .iter()
        .map(|transfer| transfer.target.clone())
        .collect::<Vec<_>>();
    expected.sort();
    assert_eq!(moved, expected);
    assert!(events
        .iter()
        .all(|event| !matches!(event, FileOperationEvent::IncomingChanged { .. })));
}

#[tokio::test]
async fn a_canceled_transfer_ends_canceled_with_what_was_done() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("a");
    std::fs::write(&source, b"a").unwrap();
    let transfers = vec![QueuedTransfer::new(source, directory.path().join("b"))];
    let mut queue = FileOperationQueue::new();
    let task_id = queue.enqueue(QueuedFileOperation::Copy {
        transfers: transfers.clone(),
    });
    let running = queue.poll_driver_launch().unwrap();
    queue.cancel(task_id);
    let (output, _received) = tokio::sync::mpsc::channel(64);

    let completion = run_queued_transfers(
        transfers,
        running.controls,
        task_id,
        &output,
        QueuedTransferMode::Copy,
    )
    .await;

    assert!(
        matches!(&completion, FileOperationCompletion::Canceled(FileOperationOutcome::Copy { transfers, .. }) if transfers.is_empty()),
        "{completion:?}"
    );
}

/// 比目标盘剩下的还大的文件：地方占着，字没写过，不费盘。
fn oversized_source(source_directory: &Path, target_directory: &Path) -> Option<PathBuf> {
    let available = file_core::volume_usage(target_directory)
        .ok()?
        .available_bytes;
    let source = source_directory.join("huge.bin");
    let file = std::fs::File::create(&source).ok()?;
    let length = libc::off_t::try_from(available + (512 << 20)).ok()?;
    // SAFETY: 描述符在 `file` 手里开着。
    let reserved = unsafe { libc::fallocate(file.as_raw_fd(), 0, 0, length) };
    (reserved == 0).then_some(source)
}

/// 往一块放不下的盘上复制的任务，正在跑。目标放在 tmpfs（/dev/shm）上、源在真实盘上：万一没拦住，
/// 最多写满那块内存盘。
struct OversizedCopy {
    _source: tempfile::TempDir,
    small_disk: tempfile::TempDir,
    queue: FileOperationQueue,
    task_id: u64,
    events: tokio::sync::mpsc::Receiver<FileOperationEvent>,
    run: tokio::task::JoinHandle<FileOperationCompletion>,
}

impl OversizedCopy {
    /// 这台机器上造不出来时是 `None`。
    fn start() -> Option<Self> {
        let directory = tempfile::tempdir().unwrap();
        let small_disk = tempfile::tempdir_in("/dev/shm").ok()?;
        let source = oversized_source(directory.path(), small_disk.path())?;
        let transfers = vec![QueuedTransfer::new(
            source,
            small_disk.path().join("huge.bin"),
        )];
        let mut queue = FileOperationQueue::new();
        let task_id = queue.enqueue(QueuedFileOperation::Copy {
            transfers: transfers.clone(),
        });
        let running = queue.poll_driver_launch().unwrap();
        let (output, events) = tokio::sync::mpsc::channel(32);
        let run = tokio::spawn(async move {
            run_queued_transfers(
                transfers,
                running.controls,
                task_id,
                &output,
                QueuedTransferMode::Copy,
            )
            .await
        });
        Some(Self {
            _source: directory,
            small_disk,
            queue,
            task_id,
            events,
            run,
        })
    }

    async fn shortage(&mut self) -> file_core::SpaceShortage {
        match next_shortage(&mut self.events, self.task_id).await {
            Some(shortage) => shortage,
            None => {
                self.queue.cancel(self.task_id);
                panic!("no shortage reported: {:?}", (&mut self.run).await.unwrap());
            }
        }
    }

    /// 任务结束，盘上什么都没写。
    async fn completion(self) -> FileOperationCompletion {
        let completion = tokio::time::timeout(EVENT_TIMEOUT, self.run)
            .await
            .expect("the answer ends the task")
            .unwrap();
        assert_eq!(
            std::fs::read_dir(self.small_disk.path()).unwrap().count(),
            0,
            "nothing was written"
        );
        completion
    }
}

/// 目标盘放不下：任务停住、一个字节都不写；恢复运行就重新算；取消按取消收尾。
#[tokio::test(flavor = "multi_thread")]
async fn a_copy_that_does_not_fit_waits_and_writes_nothing() {
    let Some(mut copy) = OversizedCopy::start() else {
        eprintln!("no small disk here; skipped");
        return;
    };

    let shortage = copy.shortage().await;
    assert_eq!(shortage.destination, copy.small_disk.path());
    assert!(shortage.required_bytes > shortage.available_bytes);
    assert!(
        !copy.small_disk.path().join("huge.bin").exists(),
        "nothing is written while it waits"
    );

    // 界面：停下问用户；用户点重试 → 恢复运行，任务重新算，还是放不下就再问一次。
    copy.queue.pause(copy.task_id);
    copy.queue.resume(copy.task_id);
    copy.shortage().await;
    assert!(!copy.run.is_finished(), "still waiting for an answer");

    copy.queue.pause(copy.task_id);
    copy.queue.cancel(copy.task_id);
    let completion = copy.completion().await;
    assert!(
        matches!(completion, FileOperationCompletion::Canceled(_)),
        "{completion:?}"
    );
}

/// 窗口关了、没人能答：放不下就是失败，原因说清往哪儿写、差多少，不悄悄算成取消。
#[tokio::test(flavor = "multi_thread")]
async fn a_shortage_nobody_can_answer_is_why_the_copy_failed() {
    let Some(mut copy) = OversizedCopy::start() else {
        eprintln!("no small disk here; skipped");
        return;
    };

    let shortage = copy.shortage().await;
    copy.queue.fail_unanswered(copy.task_id);

    let completion = copy.completion().await;
    assert!(
        matches!(&completion, FileOperationCompletion::Failed { error, .. }
            if *error == space_shortage_reason(&shortage)),
        "{completion:?}"
    );
}

async fn next_shortage(
    events: &mut tokio::sync::mpsc::Receiver<FileOperationEvent>,
    task_id: u64,
) -> Option<file_core::SpaceShortage> {
    let wait = async {
        loop {
            if let FileOperationEvent::SpaceShortage {
                task_id: id,
                shortage,
            } = events.recv().await?
            {
                assert_eq!(id, task_id);
                return Some(shortage);
            }
        }
    };
    tokio::time::timeout(EVENT_TIMEOUT, wait)
        .await
        .ok()
        .flatten()
}

/// 同时放的几项想要同一个名字：「保留两者」的名字开头就按顺序定好，「撞名就报错」的那项
/// 不会因为别的项先改了名而白白失败；占位行一开始就是最后的名字，不挂在已有的同名文件上。
#[tokio::test]
async fn keep_both_names_are_settled_before_items_run_side_by_side() {
    let directory = tempfile::tempdir().unwrap();
    let target = directory.path().join("target");
    for folder in ["one", "two", "target"] {
        std::fs::create_dir(directory.path().join(folder)).unwrap();
    }
    for (folder, name) in [
        ("one", "a.txt"),
        ("two", "a.txt"),
        ("one", "b.txt"),
        ("two", "b.txt"),
    ] {
        std::fs::write(directory.path().join(folder).join(name), folder).unwrap();
    }
    std::fs::write(target.join("a.txt"), b"already here").unwrap();
    let transfer = |folder: &str, name: &str, strategy| QueuedTransfer {
        conflict_strategy: strategy,
        ..QueuedTransfer::new(directory.path().join(folder).join(name), target.join(name))
    };
    let transfers = vec![
        transfer("one", "a.txt", TransferConflictStrategy::KeepBoth),
        transfer("two", "a.txt", TransferConflictStrategy::KeepBoth),
        transfer("one", "b.txt", TransferConflictStrategy::Fail),
        transfer("two", "b.txt", TransferConflictStrategy::KeepBoth),
    ];

    let (completion, events) = run(transfers, QueuedTransferMode::Copy).await;

    assert!(
        matches!(completion, FileOperationCompletion::Succeeded(_)),
        "{completion:?}"
    );
    let announced = events
        .iter()
        .find_map(|event| match event {
            FileOperationEvent::IncomingChanged { changes, .. } => Some(
                changes
                    .iter()
                    .map(|change| change.target.to_path_buf())
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        .unwrap();
    let expected = ["a 2.txt", "a 3.txt", "b.txt", "b 2.txt"].map(|name| target.join(name));
    assert_eq!(announced, expected);
    assert_eq!(
        std::fs::read(target.join("a.txt")).unwrap(),
        b"already here"
    );
    assert_eq!(std::fs::read(target.join("a 3.txt")).unwrap(), b"two");
    assert_eq!(std::fs::read(target.join("b.txt")).unwrap(), b"one");
    assert_eq!(std::fs::read(target.join("b 2.txt")).unwrap(), b"two");
}

/// 从别的文件系统移到临时目录里的一个文件夹（里面 20 个文件，外加一个删不掉东西的子文件夹），替换掉已有的。
/// 沙盒里找不到第二个文件系统时没有，用到它的测试跳过。
struct ReplacingMove {
    _source_disk: tempfile::TempDir,
    target_disk: tempfile::TempDir,
    transfer: QueuedTransfer,
}

impl ReplacingMove {
    fn new() -> Option<Self> {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let source_disk = tempfile::tempdir_in("/dev/shm").ok()?;
        let target_disk = tempfile::tempdir().unwrap();
        let device = |path: &Path| std::fs::metadata(path).unwrap().dev();
        if device(source_disk.path()) == device(target_disk.path()) {
            return None;
        }
        let source = source_disk.path().join("album");
        std::fs::create_dir_all(source.join("locked")).unwrap();
        for index in 0..20 {
            std::fs::write(source.join(format!("photo{index}")), b"photo").unwrap();
        }
        std::fs::write(source.join("locked/x"), b"x").unwrap();
        let read_only = std::fs::Permissions::from_mode(0o555);
        std::fs::set_permissions(source.join("locked"), read_only).unwrap();
        let target = target_disk.path().join("album");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("old"), b"old").unwrap();
        let transfer = QueuedTransfer {
            conflict_strategy: TransferConflictStrategy::Replace,
            ..QueuedTransfer::new(source, target)
        };
        Some(Self {
            _source_disk: source_disk,
            target_disk,
            transfer,
        })
    }

    fn photos_in(&self, folder: &Path) -> usize {
        std::fs::read_dir(folder)
            .unwrap()
            .filter(|entry| {
                let name = entry.as_ref().unwrap().file_name();
                name.to_string_lossy().starts_with("photo")
            })
            .count()
    }
}

impl Drop for ReplacingMove {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        for folder in [&self.transfer.source, &self.transfer.target] {
            let writable = std::fs::Permissions::from_mode(0o755);
            // 两边的 `locked` 不一定都还在。
            let _ = std::fs::set_permissions(folder.join("locked"), writable);
        }
    }
}

/// 新内容换上去了、源里有一个删不掉：任务报错，但这一项算做成了，没有可重试的。重做会拿源里剩下的那点东西
/// 换掉已经完整的目标。
#[tokio::test]
async fn a_replacing_move_that_cannot_remove_a_source_is_not_done_again() {
    let Some(replacing) = ReplacingMove::new() else {
        return;
    };
    let transfers = vec![replacing.transfer.clone()];

    let (completion, _) = run(transfers.clone(), QueuedTransferMode::Move).await;

    let FileOperationCompletion::Failed {
        partial_outcome, ..
    } = completion
    else {
        panic!("a source that stays behind is reported: {completion:?}");
    };
    assert!(QueuedFileOperation::Move { transfers }
        .retry_after(&partial_outcome)
        .is_none());
    assert_eq!(replacing.photos_in(&replacing.transfer.target), 20);
    assert_eq!(
        std::fs::read_dir(replacing.target_disk.path())
            .unwrap()
            .count(),
        1,
        "the replaced folder and the part folder are gone"
    );
}

/// 都拷完了、在等目标盘写完时取消：源一个不删，也不算移动过。
#[tokio::test]
async fn canceling_while_the_disk_is_written_keeps_every_source() {
    for conflict_strategy in [
        TransferConflictStrategy::Replace,
        TransferConflictStrategy::Fail,
    ] {
        let Some(mut replacing) = ReplacingMove::new() else {
            return;
        };
        let replaces = conflict_strategy == TransferConflictStrategy::Replace;
        if !replaces {
            std::fs::remove_dir_all(&replacing.transfer.target).unwrap();
        }
        replacing.transfer.conflict_strategy = conflict_strategy;
        let transfers = vec![replacing.transfer.clone()];
        let mut queue = FileOperationQueue::new();
        let task_id = queue.enqueue(QueuedFileOperation::Move {
            transfers: transfers.clone(),
        });
        let running = queue.poll_driver_launch().unwrap();
        let cancel = running.controls.cancellation_token();
        // 一次只装一个事件：看到「在写盘」并取消之前，执行器停在下一个事件上，走不到删源那一步。
        let (output, mut received) = tokio::sync::mpsc::channel(1);
        let cancel_when_flushing = async {
            while let Some(event) = received.recv().await {
                if matches!(event, FileOperationEvent::Flushing { .. }) {
                    cancel.cancel();
                }
            }
        };
        let transfer = async {
            let completion = run_queued_transfers(
                transfers,
                running.controls.clone(),
                task_id,
                &output,
                QueuedTransferMode::Move,
            )
            .await;
            drop(output);
            completion
        };
        let (completion, ()) = tokio::join!(transfer, cancel_when_flushing);

        let FileOperationCompletion::Canceled(FileOperationOutcome::Move {
            transfers: done,
            left_behind,
            ..
        }) = completion
        else {
            panic!("{completion:?}");
        };
        assert_eq!(done, []);
        assert_eq!(
            left_behind.is_empty(),
            replaces,
            "换掉了原来那份的不是多出来的，撤销不能收走：{left_behind:?}"
        );
        assert_eq!(replacing.photos_in(&replacing.transfer.source), 20);
        assert_eq!(replacing.photos_in(&replacing.transfer.target), 20);
    }
}
