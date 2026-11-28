use std::sync::atomic::AtomicUsize;

use file_core::{FileOperationControls, TransferOperation, TransferRequest};
use tokio_util::sync::CancellationToken;

use super::*;

fn copy_progress(path: &Path, bytes_done: u64, bytes_total: u64) -> CopyProgress {
    CopyProgress {
        from: path.to_path_buf(),
        to: path.with_extension("part"),
        bytes_done,
        bytes_total,
    }
}

async fn progress_for(transfers: &[QueuedTransfer]) -> TransferProgress {
    let requests = transfers
        .iter()
        .map(|transfer| TransferRequest {
            source: transfer.source.clone(),
            target: transfer.target.clone(),
            operation: TransferOperation::Copy,
            conflict_strategy: transfer.conflict_strategy,
        })
        .collect::<Vec<_>>();
    let survey = TransferSurvey::scan(
        &requests,
        &FileOperationControls::running(CancellationToken::new()),
        &AtomicUsize::new(0),
    )
    .await
    .unwrap();
    let mut progress = TransferProgress::new(transfers, QueuedTransferMode::Copy);
    progress.count(&survey);
    progress
}

fn items(update: FileOperationProgressUpdate) -> (usize, usize, Option<(u64, u64)>) {
    let FileOperationProgressUpdate::Transfer {
        completed_items,
        total_items,
        bytes,
        ..
    } = update
    else {
        panic!("transfer progress");
    };
    (completed_items, total_items, bytes)
}

/// 进度条按文件数走：一个目录里两个文件，写完一个就是 1/3（还有一个单独的文件）。
#[tokio::test]
async fn files_drive_the_bar_and_bytes_follow_the_writes() {
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("a"), vec![0; 100]).unwrap();
    std::fs::write(folder.join("b"), vec![0; 50]).unwrap();
    let single = directory.path().join("single");
    std::fs::write(&single, vec![0; 10]).unwrap();
    let transfers = vec![
        QueuedTransfer::new(folder.clone(), directory.path().join("copy")),
        QueuedTransfer::new(single.clone(), directory.path().join("copy-single")),
    ];
    let mut progress = progress_for(&transfers).await;
    progress.start(0);

    progress.observe(&copy_progress(&folder.join("a"), 0, 100));
    progress.observe(&copy_progress(&folder.join("a"), 60, 100));
    assert_eq!(items(progress.update()), (0, 3, Some((60, 160))));
    progress.observe(&copy_progress(&folder.join("a"), 100, 100));
    // 迟到的完成事件不重复计数。
    progress.observe(&copy_progress(&folder.join("a"), 100, 100));
    assert_eq!(items(progress.update()), (1, 3, Some((100, 160))));

    progress.settle(0);
    assert_eq!(items(progress.update()), (2, 3, Some((150, 160))));
}

/// 复制开头先报全部（排队中），之后只发变了的项。
#[tokio::test]
async fn only_changed_items_are_sent() {
    let directory = tempfile::tempdir().unwrap();
    let transfers = (0..3)
        .map(|index| {
            let source = directory.path().join(format!("s-{index}"));
            std::fs::write(&source, b"x").unwrap();
            QueuedTransfer::new(source, directory.path().join(format!("t-{index}")))
        })
        .collect::<Vec<_>>();
    let mut progress = progress_for(&transfers).await;
    let announced = progress.take_changes();
    assert_eq!(announced.len(), 3);
    assert!(announced
        .iter()
        .all(|change| change.snapshot.state == TransferEntrySnapshotState::Queued));

    progress.start(1);
    let changes = progress.take_changes();
    assert_eq!(
        changes
            .iter()
            .map(|change| change.index)
            .collect::<Vec<_>>(),
        [1]
    );
    assert_eq!(
        changes[0].snapshot.state,
        TransferEntrySnapshotState::Active
    );
    assert!(progress.take_changes().is_empty());

    progress.settle(1);
    progress.settle(2);
    let changes = progress.take_changes();
    assert_eq!(
        changes
            .iter()
            .map(|change| change.index)
            .collect::<Vec<_>>(),
        [1, 2]
    );
    assert!(changes
        .iter()
        .all(|change| change.snapshot.state == TransferEntrySnapshotState::Completed));
}
