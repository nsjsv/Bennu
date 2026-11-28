use super::*;

#[tokio::test]
async fn basic_replace_does_not_adopt_a_modified_backup_after_creation_crash() {
    let directory = tempdir().unwrap();
    let source = directory.path().join("source");
    let target = directory.path().join("target");
    fs::write(&source, b"replacement").await.unwrap();
    fs::write(&target, b"previous-target").await.unwrap();
    let request = transfer_request(
        source,
        target.clone(),
        RecoverableTransferOperation::Copy,
        TransferConflictStrategy::Replace,
    );
    let journal = MemoryJournal::new(86, TransferWorkKey::top_level(0), None);
    let mut record = journal.record(request.clone());
    while !matches!(
        record.checkpoint,
        TransferCheckpoint::BackupCreationIntent(_)
    ) {
        advance_recoverable_transfer(&mut record, &journal, &running_transfer_options())
            .await
            .unwrap();
    }
    let TransferCheckpoint::BackupCreationIntent(backup) = &record.checkpoint else {
        unreachable!();
    };
    let CommitPayload::Artifact { artifact, .. } = &backup.payload;
    let backup_path = artifact.plan.backup_path();
    fs::rename(&target, &backup_path).await.unwrap();
    fs::write(&backup_path, b"externally-modified")
        .await
        .unwrap();

    assert!(matches!(
        run_recoverable_transfer(record, &journal, running_transfer_options()).await,
        Err(RecoverableTransferError::RecoveryBlocked { .. })
    ));
    assert_eq!(
        fs::read(&backup_path).await.unwrap(),
        b"externally-modified"
    );
    assert!(!target.exists());
    assert!(matches!(
        journal.record(request).checkpoint,
        TransferCheckpoint::BackupCreationIntent(_)
    ));
}

#[tokio::test]
async fn complete_replacement_backup_becomes_visible_when_committed_target_changes() {
    let directory = tempdir().unwrap();
    let source = directory.path().join("source");
    let target = directory.path().join("target");
    fs::write(&source, b"replacement").await.unwrap();
    fs::write(&target, b"previous-target").await.unwrap();
    let request = transfer_request(
        source,
        target.clone(),
        RecoverableTransferOperation::Copy,
        TransferConflictStrategy::Replace,
    );
    let journal = MemoryJournal::new(87, TransferWorkKey::top_level(0), None);
    let mut record = journal.record(request.clone());
    loop {
        if matches!(record.checkpoint, TransferCheckpoint::TargetCommitted(_)) {
            break;
        }
        assert!(matches!(
            advance_recoverable_transfer(&mut record, &journal, &running_transfer_options())
                .await
                .unwrap(),
            TransferAdvance::Continue
        ));
        record = journal.record(request.clone());
    }

    fs::write(&target, b"externally-modified").await.unwrap();
    let error = run_recoverable_transfer(record, &journal, running_transfer_options())
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        RecoverableTransferError::RecoveryBlocked { .. }
    ));
    assert_eq!(fs::read(&target).await.unwrap(), b"externally-modified");
    assert_eq!(
        fs::read(target.with_file_name("target.recovered1"))
            .await
            .unwrap(),
        b"previous-target"
    );
    assert!(matches!(
        journal.record(request).checkpoint,
        TransferCheckpoint::TargetCommitted(_)
    ));
}

/// 被替换下来的旧目标在清理前被改过:不删,任务受阻,新目标照常在位。
#[tokio::test]
async fn replacement_backup_changed_before_cleanup_is_preserved() {
    let directory = tempdir().unwrap();
    let source = directory.path().join("source");
    let target = directory.path().join("target");
    fs::write(&source, b"replacement").await.unwrap();
    fs::create_dir(&target).await.unwrap();
    fs::write(target.join("old.txt"), b"old-target")
        .await
        .unwrap();
    let request = transfer_request(
        source,
        target.clone(),
        RecoverableTransferOperation::Copy,
        TransferConflictStrategy::Replace,
    );
    let journal = MemoryJournal::new(1_500, TransferWorkKey::top_level(0), None);
    let mut record = journal.record(request.clone());
    while !matches!(record.checkpoint, TransferCheckpoint::TargetCommitted(_)) {
        assert_eq!(
            advance_recoverable_transfer(&mut record, &journal, &running_transfer_options())
                .await
                .unwrap(),
            TransferAdvance::Continue
        );
    }
    let TransferCheckpoint::TargetCommitted(committed) = &record.checkpoint else {
        unreachable!();
    };
    let backup_entry = committed
        .artifact
        .as_ref()
        .unwrap()
        .plan
        .backup_path()
        .join("old.txt");
    fs::write(&backup_entry, b"externally-modified")
        .await
        .unwrap();

    assert!(matches!(
        run_recoverable_transfer(record, &journal, running_transfer_options()).await,
        Err(RecoverableTransferError::RecoveryBlocked { .. })
    ));
    assert_eq!(fs::read(&target).await.unwrap(), b"replacement");
    assert_eq!(
        fs::read(&backup_entry).await.unwrap(),
        b"externally-modified"
    );
    assert!(matches!(
        journal.record(request).checkpoint,
        TransferCheckpoint::TargetCommitted(_)
    ));
}

#[tokio::test]
async fn replacing_a_folder_removes_the_old_folder_in_one_step() {
    let directory = tempdir().unwrap();
    let source = directory.path().join("source");
    let target = directory.path().join("target");
    fs::write(&source, b"replacement").await.unwrap();
    fs::create_dir(&target).await.unwrap();
    for index in 0..50 {
        fs::write(target.join(format!("old-{index}")), b"old")
            .await
            .unwrap();
    }
    let request = transfer_request(
        source,
        target.clone(),
        RecoverableTransferOperation::Copy,
        TransferConflictStrategy::Replace,
    );
    let journal = MemoryJournal::new(1_501, TransferWorkKey::top_level(0), None);
    let mut record = journal.record(request);
    while !matches!(record.checkpoint, TransferCheckpoint::TargetCommitted(_)) {
        advance_recoverable_transfer(&mut record, &journal, &running_transfer_options())
            .await
            .unwrap();
    }

    assert_eq!(
        advance_recoverable_transfer(&mut record, &journal, &running_transfer_options())
            .await
            .unwrap(),
        TransferAdvance::Continue
    );
    assert!(matches!(
        record.checkpoint,
        TransferCheckpoint::Completed(_)
    ));
    assert_eq!(fs::read(&target).await.unwrap(), b"replacement");
    assert_no_transfer_artifacts(directory.path());
}
