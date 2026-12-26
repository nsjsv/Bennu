//! 一批里有一项做不成：别的照样做完，做成的那部分报得出来（撤销、重试接着做剩下的靠它）。

use std::path::{Path, PathBuf};

use file_operations::{
    run_file_operation, FileOperationCompletion, FileOperationOutcome, FileOperationQueue,
    QueuedFileOperation,
};

async fn carry_out(operation: QueuedFileOperation) -> FileOperationCompletion {
    let mut queue = FileOperationQueue::new();
    queue.enqueue(operation);
    let running = queue.poll_driver_launch().unwrap();
    let (events, mut received) = tokio::sync::mpsc::channel(64);
    let drain = tokio::spawn(async move { while received.recv().await.is_some() {} });
    let completion = run_file_operation(running, events).await;
    drain.await.unwrap();
    completion
}

fn files(folder: &Path, count: usize) -> Vec<PathBuf> {
    let paths = (0..count).map(|index| folder.join(format!("{index:03}.txt")));
    let paths: Vec<_> = paths.collect();
    for path in &paths {
        std::fs::write(path, path.as_os_str().as_encoded_bytes()).unwrap();
    }
    paths
}

/// 回收站在 `XDG_DATA_HOME` 里，整个进程共用，所以放进去、拿回来在一个测试里走完。
#[tokio::test]
async fn the_rest_of_the_batch_goes_on_and_is_reported() {
    let folder = tempfile::tempdir().unwrap();
    std::env::set_var("XDG_DATA_HOME", folder.path().join("data"));

    // 放进回收站：头一个已经不在了，后面的（不止一批）照样放。
    let paths = files(folder.path(), 100);
    std::fs::remove_file(&paths[0]).unwrap();
    let trash = QueuedFileOperation::Trash {
        paths: paths.clone(),
    };
    let FileOperationCompletion::Failed {
        partial_outcome: FileOperationOutcome::Trash { entries, .. },
        ..
    } = carry_out(trash).await
    else {
        panic!("头一个放不进去");
    };
    assert_eq!(entries.len(), 99);
    assert!(paths.iter().all(|path| !path.exists()));

    // 拿回来：有一个在回收站里被别人删了，别的照样回原处。
    std::fs::remove_file(&entries[0].trash_path).unwrap();
    let restore = QueuedFileOperation::Restore {
        entries: entries.clone(),
    };
    let FileOperationCompletion::Failed {
        partial_outcome:
            FileOperationOutcome::Restore {
                entries: restored,
                restored_paths,
            },
        ..
    } = carry_out(restore).await
    else {
        panic!("被删了的那个拿不回来");
    };
    assert_eq!(restored, entries[1..]);
    assert_eq!(restored_paths, paths[2..]);
    assert!(paths[2..].iter().all(|path| path.exists()));

    // 永久删除：头两个已经不在了，后面的照样删。
    let delete = QueuedFileOperation::DeletePermanently {
        paths: paths.clone(),
    };
    let completion = carry_out(delete).await;
    assert!(matches!(completion, FileOperationCompletion::Failed { .. }));
    assert!(paths.iter().all(|path| !path.exists()));
}
