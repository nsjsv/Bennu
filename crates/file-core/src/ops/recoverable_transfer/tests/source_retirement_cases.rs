use tempfile::TempDir;
use tokio::sync::watch;

use super::*;
use crate::FileOperationRunState;

/// Source and target on different filesystems, or `None` where the test
/// machine has no second one.
fn cross_filesystem_directories() -> Option<(TempDir, TempDir)> {
    use std::os::unix::fs::MetadataExt;

    let source_directory = tempdir().unwrap();
    let target_directory = tempfile::tempdir_in("/dev/shm").ok()?;
    (std::fs::metadata(source_directory.path()).unwrap().dev()
        != std::fs::metadata(target_directory.path()).unwrap().dev())
    .then_some((source_directory, target_directory))
}

async fn write_tree(root: &Path, files: usize) {
    fs::create_dir(root).await.unwrap();
    fs::create_dir(root.join("nested")).await.unwrap();
    for index in 0..files {
        fs::write(root.join(format!("nested/file-{index}")), b"original")
            .await
            .unwrap();
    }
}

async fn advance_until(
    record: &mut TransferJournalRecord,
    journal: &MemoryJournal,
    reached: impl Fn(&TransferCheckpoint) -> bool,
) {
    while !reached(&record.checkpoint) {
        assert_eq!(
            advance_recoverable_transfer(record, journal, &running_transfer_options())
                .await
                .unwrap(),
            TransferAdvance::Continue
        );
    }
}

fn retired_payload(record: &TransferJournalRecord) -> PathBuf {
    let TransferCheckpoint::SourceRetired(retired) = &record.checkpoint else {
        panic!("expected a retired source");
    };
    retired.artifact.plan.payload_path()
}

fn move_request(source: &Path, target: &Path) -> RecoverableTransferRequest {
    transfer_request(
        source.to_path_buf(),
        target.to_path_buf(),
        RecoverableTransferOperation::Move,
        TransferConflictStrategy::Fail,
    )
}

/// 删源是一步删完整棵树:日志提交次数与文件数无关。
#[tokio::test]
async fn cross_filesystem_move_commits_the_same_rounds_for_any_tree_size() {
    let Some((source_directory, target_directory)) = cross_filesystem_directories() else {
        return;
    };
    let mut commits = Vec::new();
    for (task_id, files) in [(710, 1), (711, 100)] {
        let source = source_directory.path().join(format!("source-{files}"));
        let target = target_directory.path().join(format!("target-{files}"));
        write_tree(&source, files).await;
        let journal = MemoryJournal::new(task_id, TransferWorkKey::top_level(0), None);
        run_recoverable_transfer(
            journal.record(move_request(&source, &target)),
            &journal,
            running_transfer_options(),
        )
        .await
        .unwrap();
        assert!(!source.exists());
        assert_eq!(
            fs::read(target.join(format!("nested/file-{}", files - 1)))
                .await
                .unwrap(),
            b"original"
        );
        commits.push(journal.attempt_count());
    }
    assert_eq!(commits[0], commits[1]);
    assert_no_transfer_artifacts(source_directory.path());
}

#[tokio::test]
async fn source_changed_after_the_copy_is_not_retired() {
    let Some((source_directory, target_directory)) = cross_filesystem_directories() else {
        return;
    };
    let source = source_directory.path().join("source");
    let target = target_directory.path().join("target");
    write_tree(&source, 2).await;
    let journal = MemoryJournal::new(712, TransferWorkKey::top_level(0), None);
    let mut record = journal.record(move_request(&source, &target));
    advance_until(&mut record, &journal, |checkpoint| {
        matches!(checkpoint, TransferCheckpoint::TargetCommitted(_))
    })
    .await;
    fs::write(source.join("nested/file-0"), b"edited")
        .await
        .unwrap();

    assert!(matches!(
        run_recoverable_transfer(record, &journal, running_transfer_options()).await,
        Err(RecoverableTransferError::RecoveryBlocked { .. })
    ));
    assert_eq!(
        fs::read(source.join("nested/file-0")).await.unwrap(),
        b"edited"
    );
    assert_eq!(
        fs::read(source.join("nested/file-1")).await.unwrap(),
        b"original"
    );
    assert_eq!(
        fs::read(target.join("nested/file-0")).await.unwrap(),
        b"original"
    );
}

#[tokio::test]
async fn retired_entries_changed_or_added_inside_the_artifact_stay() {
    for (task_id, changed) in [(713, false), (714, true)] {
        let Some((source_directory, target_directory)) = cross_filesystem_directories() else {
            return;
        };
        let source = source_directory.path().join("source");
        let target = target_directory.path().join("target");
        write_tree(&source, 2).await;
        let journal = MemoryJournal::new(task_id, TransferWorkKey::top_level(0), None);
        let mut record = journal.record(move_request(&source, &target));
        advance_until(&mut record, &journal, |checkpoint| {
            matches!(checkpoint, TransferCheckpoint::SourceRetired(_))
        })
        .await;
        let payload = retired_payload(&record);
        let kept = if changed {
            let path = payload.join("nested/file-0");
            fs::write(&path, b"edited-later").await.unwrap();
            path
        } else {
            let path = payload.join("nested/foreign");
            fs::write(&path, b"edited-later").await.unwrap();
            path
        };

        assert!(matches!(
            run_recoverable_transfer(record, &journal, running_transfer_options()).await,
            Err(RecoverableTransferError::RecoveryBlocked { .. })
        ));
        assert_eq!(fs::read(&kept).await.unwrap(), b"edited-later");
        assert_eq!(
            fs::read(target.join("nested/file-0")).await.unwrap(),
            b"original"
        );
    }
}

/// 上一次运行删到一半就停了(没写进日志):接着删完,删过的不再找。
#[tokio::test]
async fn retirement_resumes_a_partial_deletion() {
    let Some((source_directory, target_directory)) = cross_filesystem_directories() else {
        return;
    };
    let source = source_directory.path().join("source");
    let target = target_directory.path().join("target");
    write_tree(&source, 3).await;
    let journal = MemoryJournal::new(715, TransferWorkKey::top_level(0), None);
    let mut record = journal.record(move_request(&source, &target));
    advance_until(&mut record, &journal, |checkpoint| {
        matches!(checkpoint, TransferCheckpoint::SourceRetired(_))
    })
    .await;
    let payload = retired_payload(&record);
    fs::remove_file(payload.join("nested/file-2"))
        .await
        .unwrap();
    fs::remove_file(payload.join("nested/file-1"))
        .await
        .unwrap();

    run_recoverable_transfer(record, &journal, running_transfer_options())
        .await
        .unwrap();
    assert!(!source.exists());
    assert_eq!(
        fs::read(target.join("nested/file-2")).await.unwrap(),
        b"original"
    );
    assert_no_transfer_artifacts(source_directory.path());
}

/// 删掉一个硬链接会改同 inode 另一个链接的 ctime,不能因此认成被改过。
#[tokio::test]
async fn retirement_deletes_hard_linked_entries() {
    let Some((source_directory, target_directory)) = cross_filesystem_directories() else {
        return;
    };
    let source = source_directory.path().join("source");
    let target = target_directory.path().join("target");
    fs::create_dir(&source).await.unwrap();
    fs::write(source.join("a"), b"linked").await.unwrap();
    std::fs::hard_link(source.join("a"), source.join("b")).unwrap();
    let journal = MemoryJournal::new(716, TransferWorkKey::top_level(0), None);

    run_recoverable_transfer(
        journal.record(move_request(&source, &target)),
        &journal,
        running_transfer_options(),
    )
    .await
    .unwrap();
    assert!(!source.exists());
    assert_eq!(fs::read(target.join("a")).await.unwrap(), b"linked");
    assert_eq!(fs::read(target.join("b")).await.unwrap(), b"linked");
    assert_no_transfer_artifacts(source_directory.path());
}

/// 删树只能前进,但应用要退出时得停下:检查点不动,下次启动接着删。
#[tokio::test]
async fn application_stop_interrupts_the_tree_deletion() {
    let Some((source_directory, target_directory)) = cross_filesystem_directories() else {
        return;
    };
    let source = source_directory.path().join("source");
    let target = target_directory.path().join("target");
    write_tree(&source, 2).await;
    let request = move_request(&source, &target);
    let journal = MemoryJournal::new(717, TransferWorkKey::top_level(0), None);
    let mut record = journal.record(request.clone());
    advance_until(&mut record, &journal, |checkpoint| {
        matches!(checkpoint, TransferCheckpoint::SourceRetired(_))
    })
    .await;
    let payload = retired_payload(&record);
    let (_run_state, stopping) = watch::channel(FileOperationRunState::ApplicationStopping);
    let stopping = FileTransferOptions::new(FileOperationControls::new(
        tokio_util::sync::CancellationToken::new(),
        stopping,
    ));

    assert!(matches!(
        advance_recoverable_transfer(&mut record, &journal, &stopping).await,
        Err(RecoverableTransferError::FileOperation(
            crate::FileError::ApplicationStopping
        ))
    ));
    assert!(matches!(
        journal.record(request.clone()).checkpoint,
        TransferCheckpoint::SourceRetired(_)
    ));
    assert_eq!(
        fs::read(payload.join("nested/file-1")).await.unwrap(),
        b"original"
    );

    run_recoverable_transfer(
        journal.record(request),
        &journal,
        running_transfer_options(),
    )
    .await
    .unwrap();
    assert_no_transfer_artifacts(source_directory.path());
}

#[tokio::test]
async fn source_retirement_rejects_replaced_identified_artifact_root() {
    let Some((source_directory, target_directory)) = cross_filesystem_directories() else {
        return;
    };
    let source = source_directory.path().join("source");
    let target = target_directory.path().join("target");
    fs::write(&source, b"original").await.unwrap();
    let journal = MemoryJournal::new(718, TransferWorkKey::top_level(0), None);
    let mut record = journal.record(move_request(&source, &target));
    advance_until(&mut record, &journal, |checkpoint| {
        matches!(
            checkpoint,
            TransferCheckpoint::SourceRetirementIntent(retirement)
                if retirement.artifact.is_some()
        )
    })
    .await;
    let TransferCheckpoint::SourceRetirementIntent(retirement) = &record.checkpoint else {
        unreachable!();
    };
    let identified_artifact = retirement.artifact.clone().unwrap();
    let marker_bytes = fs::read(identified_artifact.plan.owner_path())
        .await
        .unwrap();
    fs::remove_file(identified_artifact.plan.owner_path())
        .await
        .unwrap();
    fs::remove_dir(&identified_artifact.plan.root)
        .await
        .unwrap();
    fs::create_dir(&identified_artifact.plan.root)
        .await
        .unwrap();
    fs::write(identified_artifact.plan.owner_path(), marker_bytes)
        .await
        .unwrap();

    assert!(matches!(
        run_recoverable_transfer(record, &journal, running_transfer_options()).await,
        Err(RecoverableTransferError::RecoveryBlocked { .. })
    ));
    assert_eq!(fs::read(&source).await.unwrap(), b"original");
    assert_eq!(fs::read(&target).await.unwrap(), b"original");
}

/// 跨盘移动复制到一半崩溃,重启后取消:暂存区里是半份副本(不是改名进去的源),
/// 删掉它,源原样留着。
#[tokio::test]
async fn canceling_a_cross_filesystem_move_drops_its_partial_copy() {
    let Some((source_directory, target_directory)) = cross_filesystem_directories() else {
        return;
    };
    let source = source_directory.path().join("source");
    let target = target_directory.path().join("target");
    write_tree(&source, 2).await;
    let request = move_request(&source, &target);
    let journal = MemoryJournal::new(719, TransferWorkKey::top_level(0), None);
    let mut record = journal.record(request.clone());
    advance_until(&mut record, &journal, |checkpoint| {
        matches!(checkpoint, TransferCheckpoint::Staging(_))
    })
    .await;
    let TransferCheckpoint::Staging(staging) = &record.checkpoint else {
        unreachable!();
    };
    let payload = staging.artifact.plan.payload_path();
    fs::create_dir(&payload).await.unwrap();
    fs::write(payload.join("half-copied"), b"orig")
        .await
        .unwrap();

    assert!(matches!(
        run_recoverable_transfer(record, &journal, canceled_transfer_options()).await,
        Err(RecoverableTransferError::FileOperation(
            crate::FileError::Cancelled
        ))
    ));
    assert!(matches!(
        journal.record(request).checkpoint,
        TransferCheckpoint::Canceled { .. }
    ));
    assert_eq!(
        fs::read(source.join("nested/file-0")).await.unwrap(),
        b"original"
    );
    assert!(!target.exists());
    assert_no_transfer_artifacts(target_directory.path());
}
