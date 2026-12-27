//! 解压放不下：和复制一样先问，一个字节都不写。

use std::path::Path;
use std::time::Duration;

use file_core::{
    ArchiveExtractionPlacement, ArchiveExtractionRequest, ExternalTool, SpaceShortage,
};
use tokio::sync::mpsc::Receiver;

use super::*;
use crate::{FileOperationEvent, FileOperationQueue, FILE_OPERATION_EVENT_CAPACITY};

/// 3000 个文件，每个都说自己解开有 4 GB。
fn write_archive_claiming_terabytes(directory: &Path) -> PathBuf {
    let files = directory.join("bomb");
    std::fs::create_dir(&files).unwrap();
    for index in 0..3000 {
        std::fs::write(files.join(index.to_string()), "0").unwrap();
    }
    let archive = directory.join("bomb.zip");
    let packed = std::process::Command::new(ExternalTool::SevenZip.locate().unwrap())
        .args(["a", "-tzip", "-bso0", "-bsp0"])
        .args([&archive, &files])
        .status();
    assert!(packed.unwrap().success());
    std::fs::remove_dir_all(files).unwrap();
    let mut bytes = std::fs::read(&archive).unwrap();
    // 大小在本地文件头和中央目录里各写了一遍。
    for (signature, method, size) in [(b"PK\x03\x04", 8, 22), (b"PK\x01\x02", 10, 24)] {
        let records = (0..bytes.len() - 4)
            .filter(|at| bytes[*at..*at + 4] == *signature)
            .collect::<Vec<_>>();
        for at in records {
            bytes[at + method] = 8;
            bytes[at + size..at + size + 4].copy_from_slice(&(u32::MAX - 1).to_le_bytes());
        }
    }
    std::fs::write(&archive, bytes).unwrap();
    archive
}

async fn asked_for_space(events: &mut Receiver<FileOperationEvent>) -> SpaceShortage {
    let asked = async {
        loop {
            let event = events.recv().await.expect("还没问就结束了");
            if let FileOperationEvent::SpaceShortage { shortage, .. } = event {
                return shortage;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(30), asked)
        .await
        .expect("一直没问")
}

#[tokio::test(flavor = "multi_thread")]
async fn an_extraction_that_does_not_fit_asks_and_writes_nothing() {
    if ExternalTool::SevenZip.locate().is_none() {
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    let archive = write_archive_claiming_terabytes(directory.path());
    let taken_out = directory.path().join("out");
    std::fs::create_dir(&taken_out).unwrap();
    let whole = ArchiveExtractionRequest::new(&archive, ArchiveExtractionPlacement::Smart).unwrap();
    let operations = [
        QueuedFileOperation::ExtractArchive { request: whole },
        QueuedFileOperation::ExtractArchiveMembers {
            sources: vec![archive.join("bomb")],
            destination: taken_out.clone(),
            password: None,
        },
    ];

    for operation in operations {
        let mut queue = FileOperationQueue::new();
        let task_id = queue.enqueue(operation);
        let running = queue.poll_driver_launch().unwrap();
        let (output, mut events) = tokio::sync::mpsc::channel(FILE_OPERATION_EVENT_CAPACITY);
        let run = tokio::spawn(run_file_operation(running, output));

        let shortage = asked_for_space(&mut events).await;
        assert!(shortage.required_bytes > shortage.available_bytes);
        // 点了重试：重新算，还放不下就再问。
        queue.pause(task_id);
        queue.resume(task_id);
        asked_for_space(&mut events).await;
        queue.pause(task_id);
        queue.cancel(task_id);
        drop(events);

        let completion = run.await.unwrap();
        assert!(
            matches!(completion, FileOperationCompletion::Failed { .. })
                || matches!(completion, FileOperationCompletion::Canceled(_)),
            "{completion:?}"
        );
        let left = std::fs::read_dir(directory.path()).unwrap().count();
        assert_eq!(left, 2, "只有包和空的 out");
        assert_eq!(std::fs::read_dir(&taken_out).unwrap().count(), 0);
    }
}
