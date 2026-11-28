//! 任务同时跑：两个复制写同一个目标名。

use super::*;

/// 两个复制同时往同一个目标名写：只有一个做成，另一个报冲突；目标是完整的一份，不被覆盖成另一份。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_copies_to_one_target_never_overwrite_each_other() {
    let directory = tempfile::tempdir().unwrap();
    let first_source = directory.path().join("first.txt");
    let second_source = directory.path().join("second.txt");
    let target = directory.path().join("target.txt");
    tokio::fs::write(&first_source, vec![b'a'; 1 << 20])
        .await
        .unwrap();
    tokio::fs::write(&second_source, vec![b'b'; 1 << 20])
        .await
        .unwrap();
    let store = TaskQueueStore::new(directory.path().join("state.sqlite")).unwrap();
    let mut queue = FileOperationQueue::new();
    attach_store(&mut queue, store);
    for source in [&first_source, &second_source] {
        queue.enqueue(QueuedFileOperation::Copy {
            transfers: vec![QueuedTransfer::new(source.clone(), target.clone())],
        });
    }
    assert_persisted(&mut queue);
    let launches = std::iter::from_fn(|| queue.poll_driver_launch()).collect::<Vec<_>>();
    assert_eq!(launches.len(), 2);

    let runs = launches.into_iter().map(|launch| {
        let QueuedFileOperation::Copy { transfers } = launch.operation else {
            panic!("copy task");
        };
        tokio::spawn(async move {
            let (output, messages) = tokio::sync::mpsc::channel(64);
            let drain = tokio::spawn(drained_events(messages));
            let completion = run_queued_transfers(
                transfers,
                launch.controls,
                launch.stored_id.unwrap(),
                launch.id,
                &output,
                launch.store,
                QueuedTransferMode::Copy,
            )
            .await;
            drop(output);
            drain.await.unwrap();
            completion
        })
    });
    let mut completions = Vec::new();
    for run in runs.collect::<Vec<_>>() {
        completions.push(run.await.unwrap());
    }

    let succeeded = completions
        .iter()
        .filter(|completion| matches!(completion, FileOperationCompletion::Succeeded(_)))
        .count();
    assert_eq!(succeeded, 1, "{completions:?}");
    let written = tokio::fs::read(&target).await.unwrap();
    assert_eq!(written.len(), 1 << 20);
    assert!(written.iter().all(|byte| *byte == written[0]));
}
