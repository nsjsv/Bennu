//! 目标盘放不下：任务停住、一个字节都不写；恢复运行就重新算；取消按取消收尾。
//!
//! 目标放在 1 GB 的 tmpfs（/dev/shm）上、源是真实盘上的稀疏文件：两边设备不同，一定要写数据；
//! 万一没拦住，最多写满那块内存盘，不碰真实磁盘。

use std::path::Path;
use std::time::Duration;

use super::*;

/// 等事件最多这么久：没拦住时测试直接失败，不会一直挂着。
const EVENT_TIMEOUT: Duration = Duration::from_secs(30);

fn oversized_sparse_source(source_directory: &Path, target_directory: &Path) -> Option<PathBuf> {
    let available = file_core::volume_usage(target_directory)
        .ok()?
        .available_bytes;
    let source = source_directory.join("huge.bin");
    std::fs::File::create(&source)
        .ok()?
        .set_len(available + (512 << 20))
        .ok()?;
    Some(source)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_that_does_not_fit_waits_and_writes_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let Ok(small_disk) = tempfile::tempdir_in("/dev/shm") else {
        eprintln!("no /dev/shm here; skipped");
        return;
    };
    let Some(source) = oversized_sparse_source(directory.path(), small_disk.path()) else {
        eprintln!("could not make a sparse source; skipped");
        return;
    };
    let target = small_disk.path().join("huge.bin");
    let transfers = vec![QueuedTransfer::new(source, target.clone())];
    let store = TaskQueueStore::new(directory.path().join("state.sqlite")).unwrap();
    let mut queue = FileOperationQueue::new();
    attach_store(&mut queue, store.clone());
    let FileOperationEnqueueOutcome::Queued { task_id } =
        queue.enqueue(QueuedFileOperation::Copy {
            transfers: transfers.clone(),
            verification: FileOperationVerification::BasicMetadata,
        })
    else {
        panic!("recoverable copy should enqueue");
    };
    assert_persisted(&mut queue);
    let running = queue.active_subscription().unwrap();
    let (output, mut events) = tokio::sync::mpsc::channel(32);
    let run = tokio::spawn(async move {
        run_queued_transfers(
            transfers,
            running.controls,
            running.stored_id.unwrap(),
            task_id,
            &output,
            running.store,
            QueuedTransferMode::Copy,
            FileOperationVerification::BasicMetadata,
        )
        .await
    });

    let shortage = next_shortage(&mut events, task_id).await;
    let Some(shortage) = shortage else {
        queue.cancel(task_id);
        panic!("no shortage reported: {:?}", run.await.unwrap());
    };
    assert_eq!(shortage.destination, small_disk.path());
    assert!(shortage.required_bytes > shortage.available_bytes);
    assert!(!target.exists(), "nothing is written while it waits");

    // 界面：停下问用户；用户点重试 → 恢复运行，任务重新算，还是放不下就再问一次。
    queue.pause(task_id);
    queue.resume(task_id);
    assert!(
        next_shortage(&mut events, task_id).await.is_some(),
        "retry checks again"
    );
    assert!(!run.is_finished(), "still waiting for an answer");

    queue.pause(task_id);
    queue.cancel(task_id);
    let completion = tokio::time::timeout(EVENT_TIMEOUT, run)
        .await
        .expect("cancel ends the task")
        .unwrap();
    assert!(
        matches!(completion, FileOperationCompletion::Canceled(_)),
        "{completion:?}"
    );
    assert!(!target.exists(), "a cancelled copy leaves nothing behind");
    assert_eq!(
        std::fs::read_dir(small_disk.path()).unwrap().count(),
        0,
        "no partial or staging files either"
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
