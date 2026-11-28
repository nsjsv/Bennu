use std::path::PathBuf;

use super::commit::{commit_payload_identity, verify_completed_target};
use super::{next_recovered_path, path_exists};
use crate::ops::recoverable_transfer::CommitBarrier;
use crate::ops::recoverable_transfer::{
    inspect_file_identity, owner_marker_written, recover_owned_artifact,
    remove_owned_artifact_if_exists, remove_unclaimed_artifact, rename_noreplace, CommitPayload,
    CommitTransfer, FileIdentity, OwnedArtifact, PreparedTransfer, RecoverableTransferError,
    StagedSourceLocation, StagingTransfer, TransferCheckpoint, TransferExecutionKind,
    TransferFailureIntent, TransferJournalRecord, TransferTransition,
};

pub(super) async fn finish_failure(
    record: &TransferJournalRecord,
    failure: TransferFailureIntent,
    barrier: &mut CommitBarrier,
) -> Result<TransferTransition, RecoverableTransferError> {
    let final_target = cleanup_checkpoint_files(record, &failure.previous, barrier).await?;
    Ok(TransferTransition::Checkpoint(TransferCheckpoint::Failed {
        final_target,
        diagnostic: failure.diagnostic,
    }))
}

pub(super) async fn finish_cancel(
    record: &TransferJournalRecord,
    previous: TransferCheckpoint,
    barrier: &mut CommitBarrier,
) -> Result<TransferTransition, RecoverableTransferError> {
    let final_target = cleanup_checkpoint_files(record, &previous, barrier).await?;
    Ok(TransferTransition::Checkpoint(
        TransferCheckpoint::Canceled { final_target },
    ))
}

async fn cleanup_checkpoint_files(
    record: &TransferJournalRecord,
    checkpoint: &TransferCheckpoint,
    barrier: &mut CommitBarrier,
) -> Result<Option<PathBuf>, RecoverableTransferError> {
    match checkpoint {
        TransferCheckpoint::AwaitingManifest | TransferCheckpoint::Skipped => Ok(None),
        TransferCheckpoint::Merging(merge) => {
            if let Some(child) = merge.active_child.as_ref() {
                Box::pin(cleanup_checkpoint_files(child, &child.checkpoint, barrier)).await?;
            }
            Ok(None)
        }
        TransferCheckpoint::StageCreationIntent(prepared) => {
            if let Some(plan) = prepared.staging_plan.clone() {
                cleanup_stage_creation(record, prepared, plan, barrier).await?;
            }
            Ok(None)
        }
        TransferCheckpoint::Staging(staging) => {
            restore_or_remove_staging(record, staging, barrier).await?;
            Ok(None)
        }
        TransferCheckpoint::DirectMoveIntent(prepared) => {
            cleanup_direct_move_intent(record, prepared).await
        }
        TransferCheckpoint::DirectMoveRenamed(_)
        | TransferCheckpoint::BackupCreationIntent(_)
        | TransferCheckpoint::TargetCommitted(_)
        | TransferCheckpoint::SourceRetirementIntent(_)
        | TransferCheckpoint::SourceRetired(_) => {
            Err(RecoverableTransferError::InvalidCheckpoint {
                message: "forward-only transfer cleanup must only move forward".to_owned(),
            })
        }
        TransferCheckpoint::CommitIntent(commit) => {
            cleanup_commit_intent(record, commit, barrier).await
        }
        TransferCheckpoint::Completed(completed) => {
            verify_completed_target(completed).await?;
            Ok(Some(completed.path.clone()))
        }
        TransferCheckpoint::CancelIntent(previous) => {
            Box::pin(cleanup_checkpoint_files(record, previous, barrier)).await
        }
        TransferCheckpoint::Canceled { final_target } => Ok(final_target.clone()),
        TransferCheckpoint::FailureIntent(failure) => {
            Box::pin(cleanup_checkpoint_files(record, &failure.previous, barrier)).await
        }
        TransferCheckpoint::Failed { final_target, .. } => Ok(final_target.clone()),
    }
}

async fn cleanup_direct_move_intent(
    record: &TransferJournalRecord,
    prepared: &PreparedTransfer,
) -> Result<Option<PathBuf>, RecoverableTransferError> {
    if path_exists(&record.request.source).await? {
        return Ok(None);
    }
    if !path_exists(&prepared.resolved_target).await? {
        return Err(RecoverableTransferError::SourceChanged {
            path: record.request.source.clone(),
        });
    }
    let target_identity = inspect_file_identity(&prepared.resolved_target).await?;
    if target_identity.same_object_unchanged(&prepared.source_identity) {
        Err(RecoverableTransferError::InvalidCheckpoint {
            message: "a visible direct move can only recover forward".to_owned(),
        })
    } else {
        Err(RecoverableTransferError::TargetConflict {
            path: prepared.resolved_target.clone(),
        })
    }
}

async fn cleanup_stage_creation(
    record: &TransferJournalRecord,
    prepared: &PreparedTransfer,
    plan: crate::ops::recoverable_transfer::OwnedArtifactPlan,
    barrier: &mut CommitBarrier,
) -> Result<(), RecoverableTransferError> {
    if !path_exists(&plan.root).await? {
        return Ok(());
    }
    if !owner_marker_written(&plan).await? {
        return remove_unclaimed_artifact(&plan, barrier).await;
    }
    let artifact = recover_owned_artifact(plan, barrier).await?;
    restore_or_remove_artifact_payload(record, &artifact, prepared, barrier).await
}

async fn restore_or_remove_staging(
    record: &TransferJournalRecord,
    staging: &StagingTransfer,
    barrier: &mut CommitBarrier,
) -> Result<(), RecoverableTransferError> {
    restore_or_remove_artifact_payload(record, &staging.artifact, &staging.prepared, barrier).await
}

/// Before the commit intent the payload is either our own copy (deleted with
/// the artifact) or the source of a move renamed in, which goes back first.
/// Which one it is follows from the source path: a source still in place means
/// the payload is a copy (a move that crossed filesystems copies too).
async fn restore_or_remove_artifact_payload(
    record: &TransferJournalRecord,
    artifact: &OwnedArtifact,
    prepared: &PreparedTransfer,
    barrier: &mut CommitBarrier,
) -> Result<(), RecoverableTransferError> {
    if prepared.execution == TransferExecutionKind::MoveToStage
        && !path_exists(&record.request.source).await?
    {
        restore_owned_payload(
            record,
            artifact,
            &prepared.source_identity,
            PayloadIdentity::RecordedBeforeRename,
            barrier,
        )
        .await?;
    }
    remove_owned_artifact_if_exists(artifact, barrier).await
}

async fn cleanup_commit_intent(
    record: &TransferJournalRecord,
    commit: &CommitTransfer,
    barrier: &mut CommitBarrier,
) -> Result<Option<PathBuf>, RecoverableTransferError> {
    let CommitPayload::Artifact {
        artifact,
        payload_identity,
        source_location,
    } = &commit.payload;
    if path_exists(&commit.prepared.resolved_target).await? {
        let target_identity = inspect_file_identity(&commit.prepared.resolved_target).await?;
        if target_identity.same_object_unchanged(commit_payload_identity(commit)) {
            return Err(RecoverableTransferError::InvalidCheckpoint {
                message: "committed target cannot be rolled back by terminal cleanup".to_owned(),
            });
        }
        restore_displaced_backup(commit, artifact, barrier).await?;
    } else {
        let backup_path = artifact.plan.backup_path();
        if path_exists(&backup_path).await? {
            verify_displaced_backup(commit, &backup_path).await?;
            rename_noreplace(&backup_path, &commit.prepared.resolved_target).map_err(|error| {
                error.into_transfer_error(&backup_path, &commit.prepared.resolved_target)
            })?;
            barrier.require_rename(&backup_path, &commit.prepared.resolved_target);
        }
    }
    if *source_location == StagedSourceLocation::ArtifactPayload {
        restore_owned_payload(
            record,
            artifact,
            payload_identity,
            PayloadIdentity::RecordedInPlace,
            barrier,
        )
        .await?;
    } else {
        verify_owned_payload(artifact, payload_identity, PayloadIdentity::RecordedInPlace).await?;
    }
    remove_owned_artifact_if_exists(artifact, barrier).await?;
    Ok(None)
}

async fn restore_displaced_backup(
    commit: &CommitTransfer,
    artifact: &OwnedArtifact,
    barrier: &mut CommitBarrier,
) -> Result<(), RecoverableTransferError> {
    let backup_path = artifact.plan.backup_path();
    if !path_exists(&backup_path).await? {
        return Ok(());
    }
    verify_displaced_backup(commit, &backup_path).await?;
    let restored = next_recovered_path(&commit.prepared.resolved_target).await?;
    rename_noreplace(&backup_path, &restored)
        .map_err(|error| error.into_transfer_error(&backup_path, &restored))?;
    barrier.require_rename(&backup_path, &restored);
    Ok(())
}

async fn verify_displaced_backup(
    commit: &CommitTransfer,
    backup_path: &std::path::Path,
) -> Result<(), RecoverableTransferError> {
    let expected_identity = commit.backup_identity.as_ref().ok_or_else(|| {
        RecoverableTransferError::InvalidCheckpoint {
            message: "commit backup has no verified backup identity".to_owned(),
        }
    })?;
    if inspect_file_identity(backup_path).await? == *expected_identity {
        Ok(())
    } else {
        Err(RecoverableTransferError::TargetConflict {
            path: backup_path.to_path_buf(),
        })
    }
}

/// Where the expected payload identity was read: at the payload slot itself,
/// or at the source before it was renamed into the slot.
#[derive(Clone, Copy)]
enum PayloadIdentity {
    RecordedInPlace,
    RecordedBeforeRename,
}

async fn verify_owned_payload(
    artifact: &OwnedArtifact,
    expected_identity: &FileIdentity,
    recorded: PayloadIdentity,
) -> Result<(), RecoverableTransferError> {
    crate::ops::recoverable_transfer::validate_owned_artifact(artifact).await?;
    let payload_path = artifact.plan.payload_path();
    let payload_identity = inspect_file_identity(&payload_path).await?;
    let payload_matches = match recorded {
        PayloadIdentity::RecordedInPlace => payload_identity == *expected_identity,
        PayloadIdentity::RecordedBeforeRename => {
            payload_identity.same_object_unchanged(expected_identity)
        }
    };
    if payload_matches {
        Ok(())
    } else {
        Err(RecoverableTransferError::SourceChanged { path: payload_path })
    }
}

async fn restore_owned_payload(
    record: &TransferJournalRecord,
    artifact: &OwnedArtifact,
    expected_identity: &FileIdentity,
    recorded: PayloadIdentity,
    barrier: &mut CommitBarrier,
) -> Result<(), RecoverableTransferError> {
    let payload_path = artifact.plan.payload_path();
    if !path_exists(&payload_path).await? {
        // 一次更早的运行已经把它改名回源路径、没来得及写日志:改名会动 ctime。
        if !path_exists(&record.request.source).await? {
            return Err(RecoverableTransferError::SourceChanged { path: payload_path });
        }
        let source_identity = inspect_file_identity(&record.request.source).await?;
        return if source_identity.same_object_unchanged(expected_identity) {
            Ok(())
        } else {
            Err(RecoverableTransferError::SourceChanged {
                path: record.request.source.clone(),
            })
        };
    }
    verify_owned_payload(artifact, expected_identity, recorded).await?;
    let restored = if !path_exists(&record.request.source).await? {
        record.request.source.clone()
    } else {
        next_recovered_path(&record.request.source).await?
    };
    rename_noreplace(&payload_path, &restored)
        .map_err(|error| error.into_transfer_error(&payload_path, &restored))?;
    barrier.require_rename(&payload_path, &restored);
    Ok(())
}
