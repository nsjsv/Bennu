use super::*;

/// 旧版本的检查点带着内容哈希字段(以及已删除的校验模式写进的空字段):
/// 解码时丢掉它们,任务照常跑完。
#[tokio::test]
async fn checkpoints_written_with_content_fingerprints_still_decode_and_finish() {
    let directory = tempdir().unwrap();
    let source = directory.path().join("source");
    let target = directory.path().join("target");
    fs::write(&source, b"content").await.unwrap();
    let request = transfer_request(
        source.clone(),
        target.clone(),
        RecoverableTransferOperation::Copy,
        TransferConflictStrategy::Fail,
    );
    let journal = MemoryJournal::new(1_600, TransferWorkKey::top_level(0), None);
    let mut record = journal.record(request.clone());
    while !matches!(record.checkpoint, TransferCheckpoint::CommitIntent(_)) {
        advance_recoverable_transfer(&mut record, &journal, &running_transfer_options())
            .await
            .unwrap();
    }

    let mut legacy = serde_json::to_value(&record.checkpoint).unwrap();
    let fields = legacy
        .get_mut("fields")
        .and_then(serde_json::Value::as_object_mut)
        .unwrap();
    fields.insert(
        "fingerprint".to_owned(),
        serde_json::json!([7u8; 32].to_vec()),
    );
    let prepared = fields
        .get_mut("prepared")
        .and_then(serde_json::Value::as_object_mut)
        .unwrap();
    prepared.insert("source_fingerprint".to_owned(), serde_json::Value::Null);
    prepared.insert(
        "expected_target_fingerprint".to_owned(),
        serde_json::Value::Null,
    );
    let decoded = serde_json::from_value::<TransferCheckpoint>(legacy).unwrap();
    assert_eq!(decoded, record.checkpoint);

    record.checkpoint = decoded;
    run_recoverable_transfer(record, &journal, running_transfer_options())
        .await
        .unwrap();
    assert_eq!(fs::read(&target).await.unwrap(), b"content");
    assert!(matches!(
        journal.record(request).checkpoint,
        TransferCheckpoint::Completed(_)
    ));
}

#[tokio::test]
async fn copy_cannot_execute_a_direct_move_from_corrupted_checkpoint() {
    let directory = tempdir().unwrap();
    let source = directory.path().join("source");
    let target = directory.path().join("target");
    fs::write(&source, b"content").await.unwrap();
    let source_identity = inspect_file_identity(&source).await.unwrap();
    let manifest = build_source_manifest(&source).await.unwrap();
    let request = transfer_request(
        source.clone(),
        target.clone(),
        RecoverableTransferOperation::Copy,
        TransferConflictStrategy::Fail,
    );
    let key = TransferWorkKey::top_level(0);
    let journal = MemoryJournal::new(1_601, key.clone(), None);
    let corrupted = TransferCheckpoint::DirectMoveIntent(PreparedTransfer {
        source_identity,
        resolved_target: target.clone(),
        expected_target_identity: None,
        execution: TransferExecutionKind::MoveDirect,
        staging_plan: None,
    });
    journal
        .commit(vec![TransferJournalMutation {
            task_id: 1_601,
            key,
            expected_revision: 0,
            transition: TransferTransition::ManifestAndCheckpoint {
                manifest,
                replacement_manifest: None,
                checkpoint: corrupted.clone(),
            },
        }])
        .await
        .unwrap();

    assert!(matches!(
        run_recoverable_transfer(
            journal.record(request.clone()),
            &journal,
            running_transfer_options(),
        )
        .await,
        Err(RecoverableTransferError::RecoveryBlocked { .. })
    ));
    assert_eq!(journal.record(request).checkpoint, corrupted);
    assert_eq!(fs::read(&source).await.unwrap(), b"content");
    assert!(fs::symlink_metadata(&target).await.is_err());
}

#[tokio::test]
async fn semantic_checkpoint_corruption_blocks_without_cleanup_mutation() {
    let directory = tempdir().unwrap();
    let source = directory.path().join("source");
    let target = directory.path().join("target");
    fs::write(&source, b"content").await.unwrap();
    let source_identity = inspect_file_identity(&source).await.unwrap();
    let request = transfer_request(
        source.clone(),
        target.clone(),
        RecoverableTransferOperation::Copy,
        TransferConflictStrategy::Fail,
    );
    let key = TransferWorkKey::top_level(0);
    let journal = MemoryJournal::new(1_600, key.clone(), None);
    let corrupted = TransferCheckpoint::StageCreationIntent(PreparedTransfer {
        source_identity,
        resolved_target: target.clone(),
        expected_target_identity: None,
        execution: TransferExecutionKind::CopyToStage,
        staging_plan: None,
    });
    journal
        .commit(vec![TransferJournalMutation {
            task_id: 1_600,
            key,
            expected_revision: 0,
            transition: TransferTransition::Checkpoint(corrupted.clone()),
        }])
        .await
        .unwrap();

    assert!(matches!(
        run_recoverable_transfer(
            journal.record(request.clone()),
            &journal,
            running_transfer_options(),
        )
        .await,
        Err(RecoverableTransferError::RecoveryBlocked { .. })
    ));
    assert_eq!(journal.record(request).checkpoint, corrupted);
    assert_eq!(fs::read(&source).await.unwrap(), b"content");
    assert!(fs::symlink_metadata(&target).await.is_err());
}
