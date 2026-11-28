use super::retirement::remove_owned_tree;
use super::{
    commit_artifact, commit_payload_path, next_recovered_path, path_exists, record_manifest,
    target_parent,
};
use crate::ops::recoverable_transfer::{
    inspect_file_identity, plan_owned_artifact, remove_empty_owned_artifact, rename_noreplace,
    validate_owned_artifact, verify_source_manifest_with_controls, BackupCreationTransfer,
    CommitBarrier, CommitPayload, CommitTransfer, CommittedTransfer, CompletedTarget, FileIdentity,
    NoReplaceRenameError, OwnedArtifactKind, PreparedTransfer, RecoverableTransferError,
    RecoverableTransferOperation, SourceDisposition, SourceRetirementPlan, StagedSourceLocation,
    TransferCheckpoint, TransferJournalRecord, TransferTransition,
};
use crate::ops::FileOperationControls;
use crate::transfer_conflict::first_available_entry_path;
use crate::EntryNameKind;

pub(super) async fn commit_transfer(
    record: &TransferJournalRecord,
    mut commit: CommitTransfer,
    barrier: &mut CommitBarrier,
) -> Result<TransferTransition, RecoverableTransferError> {
    if commit.prepared.expected_target_identity.is_some() && commit.backup_identity.is_none() {
        return Err(RecoverableTransferError::InvalidCheckpoint {
            message: "replacement commit has no verified backup identity".to_owned(),
        });
    }

    let payload_path = commit_payload_path(&commit);
    let payload_exists = path_exists(&payload_path).await?;
    let target_exists = path_exists(&commit.prepared.resolved_target).await?;

    if target_exists && !payload_exists {
        return persist_inferred_commit(record, commit).await;
    }
    if !payload_exists
        || inspect_file_identity(&payload_path).await? != *commit_payload_identity(&commit)
    {
        return Err(RecoverableTransferError::SourceChanged { path: payload_path });
    }

    if let Some(expected_backup_identity) = &commit.backup_identity {
        verify_expected_backup(&commit, expected_backup_identity).await?;
    } else if target_exists {
        if record.request.conflict_strategy == crate::TransferConflictStrategy::KeepBoth {
            commit.prepared.resolved_target = first_available_entry_path(
                &record.request.requested_target,
                EntryNameKind::from(commit.prepared.source_identity.object_kind),
            )
            .await?;
            return Ok(TransferTransition::Checkpoint(
                TransferCheckpoint::CommitIntent(commit),
            ));
        }
        return Err(RecoverableTransferError::TargetConflict {
            path: commit.prepared.resolved_target,
        });
    }

    match rename_noreplace(&payload_path, &commit.prepared.resolved_target) {
        Ok(()) => {}
        Err(NoReplaceRenameError::TargetExists)
            if record.request.conflict_strategy == crate::TransferConflictStrategy::KeepBoth =>
        {
            commit.prepared.resolved_target = first_available_entry_path(
                &record.request.requested_target,
                EntryNameKind::from(commit.prepared.source_identity.object_kind),
            )
            .await?;
            return Ok(TransferTransition::Checkpoint(
                TransferCheckpoint::CommitIntent(commit),
            ));
        }
        Err(error) => {
            return Err(error.into_transfer_error(&payload_path, &commit.prepared.resolved_target));
        }
    }
    barrier.require_rename(&payload_path, &commit.prepared.resolved_target);
    let committed = committed_transfer(record, &commit).await?;
    Ok(TransferTransition::Checkpoint(
        TransferCheckpoint::TargetCommitted(committed),
    ))
}

async fn verify_expected_backup(
    commit: &CommitTransfer,
    expected_backup_identity: &FileIdentity,
) -> Result<(), RecoverableTransferError> {
    let backup_path = commit_artifact(commit).plan.backup_path();
    if inspect_file_identity(&backup_path).await? != *expected_backup_identity {
        return Err(RecoverableTransferError::TargetConflict { path: backup_path });
    }
    Ok(())
}

pub(super) async fn create_replace_backup(
    backup: BackupCreationTransfer,
    barrier: &mut CommitBarrier,
) -> Result<TransferTransition, RecoverableTransferError> {
    let CommitPayload::Artifact {
        artifact,
        payload_identity,
        ..
    } = &backup.payload;
    validate_owned_artifact(artifact).await?;
    let payload_path = artifact.plan.payload_path();
    if inspect_file_identity(&payload_path).await? != *payload_identity {
        return Err(RecoverableTransferError::SourceChanged { path: payload_path });
    }

    let expected_target_identity = backup
        .prepared
        .expected_target_identity
        .as_ref()
        .ok_or_else(|| RecoverableTransferError::InvalidCheckpoint {
            message: "backup creation has no expected target identity".to_owned(),
        })?;
    let backup_path = artifact.plan.backup_path();
    let target_exists = path_exists(&backup.prepared.resolved_target).await?;
    let backup_exists = path_exists(&backup_path).await?;
    match (target_exists, backup_exists) {
        (true, false) => {
            let current_target = inspect_file_identity(&backup.prepared.resolved_target).await?;
            if current_target != *expected_target_identity {
                return Err(RecoverableTransferError::TargetConflict {
                    path: backup.prepared.resolved_target,
                });
            }
            rename_noreplace(&backup.prepared.resolved_target, &backup_path).map_err(|error| {
                error.into_transfer_error(&backup.prepared.resolved_target, &backup_path)
            })?;
            barrier.require_rename(&backup.prepared.resolved_target, &backup_path);
        }
        (false, true) => {}
        _ => {
            return Err(RecoverableTransferError::InvalidCheckpoint {
                message: "replacement target and backup slots are ambiguous".to_owned(),
            });
        }
    }

    let backup_identity = inspect_file_identity(&backup_path).await?;
    if !backup_identity.same_object_unchanged(expected_target_identity) {
        return Err(RecoverableTransferError::TargetConflict { path: backup_path });
    }
    Ok(TransferTransition::Checkpoint(
        TransferCheckpoint::CommitIntent(CommitTransfer {
            prepared: backup.prepared,
            payload: backup.payload,
            backup_identity: Some(backup_identity),
            metadata_loss: backup.metadata_loss,
        }),
    ))
}

pub(super) fn commit_payload_identity(commit: &CommitTransfer) -> &FileIdentity {
    let CommitPayload::Artifact {
        payload_identity, ..
    } = &commit.payload;
    payload_identity
}

/// The target exists and the payload is gone: an earlier run renamed the
/// payload but did not reach the journal.
async fn persist_inferred_commit(
    record: &TransferJournalRecord,
    commit: CommitTransfer,
) -> Result<TransferTransition, RecoverableTransferError> {
    let committed = committed_transfer(record, &commit).await?;
    Ok(TransferTransition::Checkpoint(
        TransferCheckpoint::TargetCommitted(committed),
    ))
}

async fn committed_transfer(
    record: &TransferJournalRecord,
    commit: &CommitTransfer,
) -> Result<CommittedTransfer, RecoverableTransferError> {
    let target_identity = inspect_file_identity(&commit.prepared.resolved_target).await?;
    if !target_identity.same_object_unchanged(commit_payload_identity(commit)) {
        return Err(RecoverableTransferError::TargetConflict {
            path: commit.prepared.resolved_target.clone(),
        });
    }
    let CommitPayload::Artifact {
        artifact,
        source_location,
        ..
    } = &commit.payload;
    let source_disposition = match record.request.operation {
        RecoverableTransferOperation::Copy => SourceDisposition::Preserved,
        RecoverableTransferOperation::Move
            if *source_location == StagedSourceLocation::OriginalPath =>
        {
            SourceDisposition::RequiresRetirement
        }
        RecoverableTransferOperation::Move => SourceDisposition::MovedByCommit,
    };
    Ok(CommittedTransfer {
        final_target: commit.prepared.resolved_target.clone(),
        target_identity,
        artifact: Some(artifact.clone()),
        source_disposition,
        backup_identity: commit.backup_identity.clone(),
        metadata_loss: commit.metadata_loss.clone(),
    })
}

pub(super) async fn advance_committed_transfer(
    record: &TransferJournalRecord,
    mut committed: CommittedTransfer,
    controls: &FileOperationControls,
    barrier: &mut CommitBarrier,
) -> Result<TransferTransition, RecoverableTransferError> {
    if let Err(target_error) = verify_committed_target(&committed).await {
        if let Some(recovered_backup) =
            recover_complete_backup_after_target_conflict(record, &committed, barrier).await?
        {
            return Err(RecoverableTransferError::RecoveryBlocked {
                diagnostic: format!(
                    "committed target verification failed: {target_error}; previous target recovered to {}",
                    recovered_backup.display()
                ),
            });
        }
        return Err(target_error);
    }
    // 暂存 artifact 提交后只剩替换下来的旧目标(备份槽);删掉它和空 artifact。
    // 之前的一次运行可能已经删完、只差日志,那时 artifact 已经不在了。
    if let Some(artifact) = committed.artifact.take() {
        if path_exists(&artifact.plan.root).await? {
            if let Some(replacement_manifest) = record.replacement_manifest.as_ref() {
                remove_owned_tree(
                    &artifact,
                    &artifact.plan.backup_path(),
                    replacement_manifest,
                    controls,
                    barrier,
                )
                .await?;
            }
            remove_empty_owned_artifact(&artifact, barrier).await?;
        }
    }
    match committed.source_disposition {
        SourceDisposition::RequiresRetirement => {
            let source_parent = target_parent(&record.request.source)?;
            let artifact_plan = plan_owned_artifact(
                source_parent,
                OwnedArtifactKind::SourceRetirement,
                record.owner(1),
            )?;
            Ok(TransferTransition::Checkpoint(
                TransferCheckpoint::SourceRetirementIntent(Box::new(SourceRetirementPlan {
                    committed,
                    artifact_plan,
                    artifact: None,
                })),
            ))
        }
        SourceDisposition::Preserved | SourceDisposition::MovedByCommit => {
            let completed = completed_target(&committed);
            Ok(TransferTransition::Checkpoint(
                TransferCheckpoint::Completed(completed),
            ))
        }
    }
}

/// The committed target is not ours any more: put the target it replaced back
/// under a recovered name instead of deleting it with the artifact.
async fn recover_complete_backup_after_target_conflict(
    record: &TransferJournalRecord,
    committed: &CommittedTransfer,
    barrier: &mut CommitBarrier,
) -> Result<Option<std::path::PathBuf>, RecoverableTransferError> {
    let Some(artifact) = &committed.artifact else {
        return Ok(None);
    };
    if record.replacement_manifest.is_none() {
        return Ok(None);
    }
    let expected_identity = committed.backup_identity.as_ref().ok_or_else(|| {
        RecoverableTransferError::InvalidCheckpoint {
            message: "replacement checkpoint has no backup identity".to_owned(),
        }
    })?;
    let backup_path = artifact.plan.backup_path();
    if !path_exists(&backup_path).await? {
        return Ok(None);
    }
    validate_owned_artifact(artifact).await?;
    if inspect_file_identity(&backup_path).await? != *expected_identity {
        return Err(RecoverableTransferError::TargetConflict { path: backup_path });
    }

    let recovered_path = next_recovered_path(&committed.final_target).await?;
    rename_noreplace(&backup_path, &recovered_path)
        .map_err(|error| error.into_transfer_error(&backup_path, &recovered_path))?;
    barrier.require_rename(&backup_path, &recovered_path);
    Ok(Some(recovered_path))
}

pub(super) fn completed_target(committed: &CommittedTransfer) -> CompletedTarget {
    CompletedTarget {
        path: committed.final_target.clone(),
        identity: committed.target_identity.clone(),
        metadata_loss: committed.metadata_loss.clone(),
    }
}

pub(super) async fn verify_completed_target(
    completed: &CompletedTarget,
) -> Result<(), RecoverableTransferError> {
    if inspect_file_identity(&completed.path).await? != completed.identity {
        return Err(RecoverableTransferError::TargetConflict {
            path: completed.path.clone(),
        });
    }
    Ok(())
}

pub(super) async fn verify_committed_target(
    committed: &CommittedTransfer,
) -> Result<(), RecoverableTransferError> {
    if inspect_file_identity(&committed.final_target).await? != committed.target_identity {
        return Err(RecoverableTransferError::TargetConflict {
            path: committed.final_target.clone(),
        });
    }
    Ok(())
}

pub(super) async fn verify_prepared_source_with_controls(
    record: &TransferJournalRecord,
    prepared: &PreparedTransfer,
    controls: &FileOperationControls,
) -> Result<(), RecoverableTransferError> {
    let manifest = record_manifest(record)?;
    let mut manifest_controls = controls.clone();
    verify_source_manifest_with_controls(manifest, &mut manifest_controls).await?;
    if inspect_file_identity(&record.request.source).await? != prepared.source_identity {
        return Err(RecoverableTransferError::SourceChanged {
            path: record.request.source.clone(),
        });
    }
    Ok(())
}
