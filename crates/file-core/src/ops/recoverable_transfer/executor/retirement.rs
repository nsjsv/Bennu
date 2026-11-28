//! Move to another filesystem: once the target is committed, the source is
//! renamed into an owned artifact and deleted there in one step. The same
//! deletion removes the target a replacement displaced.

use std::io;
use std::path::Path;

use tokio::fs;

use super::commit::{completed_target, verify_committed_target};
use super::{inspect_optional_identity, manifest_root_identity, path_exists, record_manifest};
use crate::ops::recoverable_transfer::{
    inspect_file_identity, recover_owned_artifact, remove_empty_owned_artifact, rename_noreplace,
    validate_owned_artifact, verify_source_manifest, CommitBarrier, FileObjectKind, OwnedArtifact,
    RecoverableTransferError, RetiredSource, SourceManifest, SourceRetirementPlan,
    TransferCheckpoint, TransferJournalRecord, TransferTransition,
};
use crate::{FileError, FileOperationControls};

pub(super) async fn retire_source(
    record: &TransferJournalRecord,
    retirement: SourceRetirementPlan,
    barrier: &mut CommitBarrier,
) -> Result<TransferTransition, RecoverableTransferError> {
    verify_committed_target(&retirement.committed).await?;
    let Some(artifact) = retirement.artifact.clone() else {
        let artifact = recover_owned_artifact(retirement.artifact_plan.clone(), barrier).await?;
        let mut identified_retirement = retirement;
        identified_retirement.artifact = Some(artifact);
        return Ok(TransferTransition::Checkpoint(
            TransferCheckpoint::SourceRetirementIntent(Box::new(identified_retirement)),
        ));
    };
    validate_owned_artifact(&artifact).await?;
    let manifest = record_manifest(record)?;
    let payload_path = artifact.plan.payload_path();
    let source_exists = path_exists(&record.request.source).await?;
    let payload_exists = path_exists(&payload_path).await?;
    match (source_exists, payload_exists) {
        (true, false) => {
            // 整棵源与复制前的清单逐项精确比对(含 ctime):复制之后改过的源不删。
            verify_source_manifest(manifest).await?;
            rename_noreplace(&record.request.source, &payload_path).map_err(|error| {
                error.into_transfer_error(&record.request.source, &payload_path)
            })?;
            barrier.require_rename(&record.request.source, &payload_path);
        }
        (false, true) => {}
        _ => {
            return Err(RecoverableTransferError::InvalidCheckpoint {
                message: "source retirement paths are ambiguous".to_owned(),
            });
        }
    }
    let payload_identity = inspect_file_identity(&payload_path).await?;
    if !payload_identity.same_object_unchanged(manifest_root_identity(manifest)?) {
        return Err(RecoverableTransferError::SourceChanged { path: payload_path });
    }
    Ok(TransferTransition::Checkpoint(
        TransferCheckpoint::SourceRetired(Box::new(RetiredSource {
            committed: retirement.committed,
            artifact,
        })),
    ))
}

pub(super) async fn advance_retired_source(
    record: &TransferJournalRecord,
    retired: RetiredSource,
    controls: &FileOperationControls,
    barrier: &mut CommitBarrier,
) -> Result<TransferTransition, RecoverableTransferError> {
    verify_committed_target(&retired.committed).await?;
    // 之前的一次运行可能已经删完、只差日志,那时 artifact 已经不在了。
    if path_exists(&retired.artifact.plan.root).await? {
        remove_owned_tree(
            &retired.artifact,
            &retired.artifact.plan.payload_path(),
            record_manifest(record)?,
            controls,
            barrier,
        )
        .await?;
        remove_empty_owned_artifact(&retired.artifact, barrier).await?;
    }
    Ok(TransferTransition::Checkpoint(
        TransferCheckpoint::Completed(completed_target(&retired.committed)),
    ))
}

/// Deletes a tree the transfer no longer needs from inside our owned artifact.
/// An entry goes only while it is still the object the manifest recorded;
/// anything changed or added since stays and stops the deletion. Missing
/// entries were deleted by an earlier run that did not reach the journal.
pub(super) async fn remove_owned_tree(
    artifact: &OwnedArtifact,
    tree_root: &Path,
    manifest: &SourceManifest,
    controls: &FileOperationControls,
    barrier: &mut CommitBarrier,
) -> Result<(), RecoverableTransferError> {
    validate_owned_artifact(artifact).await?;
    // 清单按路径排序,倒着走就是先子后父。
    for entry in manifest.entries.iter().rev() {
        // 这里只能前进,用户取消不理;应用退出时停下,下次启动接着删。
        if let Err(error @ FileError::ApplicationStopping) = controls.checkpoint_now() {
            return Err(error.into());
        }
        let path = if entry.relative_path.as_os_str().is_empty() {
            tree_root.to_path_buf()
        } else {
            tree_root.join(&entry.relative_path)
        };
        let Some(current) = inspect_optional_identity(&path).await? else {
            continue;
        };
        // 目录删到这里时子项已经没了,它的 mtime/ctime/size 都变过,只能认对象;
        // 多出来的东西让 remove_dir 失败。
        let removal = match entry.identity.object_kind {
            FileObjectKind::Directory if current.same_object(&entry.identity) => {
                fs::remove_dir(&path).await
            }
            FileObjectKind::RegularFile | FileObjectKind::SymbolicLink
                if current.same_object_unchanged(&entry.identity) =>
            {
                fs::remove_file(&path).await
            }
            _ => return Err(RecoverableTransferError::SourceChanged { path }),
        };
        match removal {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => {
                return Err(RecoverableTransferError::SourceChanged { path });
            }
            Err(source) => {
                return Err(RecoverableTransferError::file_system(
                    "remove transferred entry",
                    &path,
                    source,
                ));
            }
        }
    }
    barrier.require_parent_of(tree_root);
    Ok(())
}
