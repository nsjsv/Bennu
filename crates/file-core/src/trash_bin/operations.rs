use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;

#[cfg(unix)]
use std::os::unix::ffi::{OsStrExt, OsStringExt};

use tokio_util::sync::CancellationToken;

use crate::transfer_conflict::first_available_entry_path;
use crate::{EntryNameKind, FileError, ScanOptions};

use super::batch::VerifiedTrashLocations;
use super::catalog::inspect_trash_object;
use super::model::{TrashEntryIdentity, TrashRestoreEntry};
use super::trash_info::read_trash_info;

pub async fn restore_trash_entry(entry: TrashRestoreEntry) -> Result<PathBuf, FileError> {
    super::batch::TrashVerificationBatch::single_entry()
        .restore_entry(entry)
        .await
}

/// 放回哪儿：原处；原处已经有了同名的就编号，绝不盖掉。
pub(super) async fn restore_target(entry: &TrashRestoreEntry) -> Result<PathBuf, FileError> {
    let metadata = tokio::fs::symlink_metadata(&entry.trash_path)
        .await
        .map_err(|source| FileError::Metadata {
            path: entry.trash_path.clone(),
            source,
        })?;
    first_available_entry_path(&entry.original_path, EntryNameKind::of_metadata(&metadata)).await
}

pub async fn delete_trash_entry(entry: TrashRestoreEntry) -> Result<(), FileError> {
    super::batch::TrashVerificationBatch::single_entry()
        .delete_entry(entry)
        .await
}

pub async fn empty_trash() -> Result<(), FileError> {
    empty_trash_with_cancellation(CancellationToken::new()).await
}

pub async fn empty_trash_with_cancellation(
    cancellation: CancellationToken,
) -> Result<(), FileError> {
    let scan = super::scan::scan_trash_with_cancellation(
        ScanOptions {
            include_hidden: true,
            ..ScanOptions::default()
        },
        cancellation.clone(),
    )
    .await?;
    empty_verified_trash_scan(scan, cancellation).await
}

async fn empty_verified_trash_scan(
    scan: super::model::TrashScan,
    cancellation: CancellationToken,
) -> Result<(), FileError> {
    let represented_info_paths = scan
        .entries
        .iter()
        .map(|entry| entry.info_path.clone())
        .collect::<HashSet<_>>();
    let mut failures = scan
        .skipped
        .into_iter()
        .filter(|warning| !represented_info_paths.contains(&warning.path))
        .map(|warning| format!("{}: {}", warning.path.display(), warning.message))
        .collect::<Vec<_>>();
    let batch = super::batch::TrashVerificationBatch::new();
    for entry in scan.entries {
        if cancellation.is_cancelled() {
            return Err(FileError::Cancelled);
        }
        let path = entry.trash_path.clone();
        if let Err(error) = batch.delete_entry(entry.restore_entry()).await {
            failures.push(format!("{}: {error}", path.display()));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(FileError::Trash {
            path: PathBuf::from("Trash"),
            message: format!(
                "Trash was only partially emptied; {} item(s) or location(s) failed: {}",
                failures.len(),
                failures.join("; ")
            ),
        })
    }
}

/// 单条 API 传入空缓存:必然未命中,退化为逐条全套位置验证,行为不变。
pub(super) fn verify_entry_identity_with_locations(
    entry: &TrashRestoreEntry,
    locations: &mut VerifiedTrashLocations,
) -> Result<TrashEntryIdentity, FileError> {
    let expected = entry.identity.as_ref().ok_or_else(|| FileError::Trash {
        path: entry.trash_path.clone(),
        message: "Trash entry has no verified location and object identity".to_owned(),
    })?;
    locations.revalidate_once(&expected.location)?;

    let expected_trash_path = expected.location.files.path.join(&expected.item_name);
    let expected_info_path = expected
        .location
        .info
        .path
        .join(trash_info_name(&expected.item_name));
    if entry.trash_path != expected_trash_path || entry.info_path != expected_info_path {
        return Err(FileError::Trash {
            path: entry.trash_path.clone(),
            message: "Trash entry paths do not match the verified location identity".to_owned(),
        });
    }

    verify_trash_info_identity(entry, expected)?;
    let payload =
        inspect_trash_object(&entry.trash_path).map_err(|source| FileError::Metadata {
            path: entry.trash_path.clone(),
            source,
        })?;
    if !payload.same_payload(&expected.payload) {
        return Err(FileError::Trash {
            path: entry.trash_path.clone(),
            message: "Trash payload identity changed since the Trash snapshot".to_owned(),
        });
    }
    Ok(expected.clone())
}

pub(super) fn remove_trash_payload(entry: &TrashRestoreEntry) -> Result<(), FileError> {
    crate::ops::remove_entry_blocking(&entry.trash_path).map_err(|source| FileError::Delete {
        path: entry.trash_path.clone(),
        source,
    })
}

pub(super) fn remove_trash_info(entry: &TrashRestoreEntry) -> Result<(), FileError> {
    fs::remove_file(&entry.info_path).map_err(|source| FileError::Delete {
        path: entry.info_path.clone(),
        source,
    })
}

pub(super) fn verify_trash_info_identity(
    entry: &TrashRestoreEntry,
    expected: &TrashEntryIdentity,
) -> Result<(), FileError> {
    let parsed = read_trash_info(
        &entry.info_path,
        expected.location.original_path_base,
        &expected.location.top_directory,
    )
    .map_err(|problem| FileError::Trash {
        path: problem.path,
        message: problem.message,
    })?;
    if parsed.original_path != entry.original_path || parsed.identity != expected.info {
        return Err(FileError::Trash {
            path: entry.info_path.clone(),
            message: ".trashinfo identity or original path changed since the Trash snapshot"
                .to_owned(),
        });
    }
    Ok(())
}

pub(super) fn trash_info_name(item_name: &std::ffi::OsStr) -> OsString {
    #[cfg(unix)]
    {
        let mut bytes = item_name.as_bytes().to_vec();
        bytes.extend_from_slice(b".trashinfo");
        OsString::from_vec(bytes)
    }
    #[cfg(not(unix))]
    {
        let mut name = item_name.to_os_string();
        name.push(".trashinfo");
        name
    }
}

#[cfg(test)]
#[path = "operations_tests.rs"]
mod tests;
