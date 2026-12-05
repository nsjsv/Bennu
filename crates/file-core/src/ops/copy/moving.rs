//! 移动一项：同一个文件系统上是不覆盖的改名；改名报跨设备时按复制的规则放到目标，
//! 每项放好、核对源没变之后删源（见 `placement`）。冲突策略与复制相同。

use std::io;
use std::path::Path;

use tokio::fs;

use crate::ops::rename_noreplace::NoReplaceRenameError;
use crate::transfer_conflict::first_available_entry_path;
use crate::{EntryNameKind, FileError};

use super::super::metadata_loss::MetadataLossSummary;
use super::super::transfer_object::{
    inspect_transfer_source, TransferSourceKind, TransferSourceObject,
};
use super::placement::{
    backup_path, move_error, place, rename_without_replacing, resolve_destination, Destination,
    Placement,
};
use super::source_removal::SourceAfterPlacement;
use super::{CopiedTarget, TransferConflictStrategy};

pub(super) async fn move_item(
    from: &Path,
    source_object: &TransferSourceObject,
    destination: Destination,
    conflict_strategy: TransferConflictStrategy,
    placement: &mut Placement<'_>,
) -> Result<CopiedTarget, FileError> {
    match rename_into_place(
        from,
        &destination,
        source_object,
        conflict_strategy,
        placement,
    )
    .await?
    {
        Renamed::Moved(moved) => Ok(moved),
        Renamed::CrossDevice => {
            placement.source_after = SourceAfterPlacement::Remove;
            place(
                from,
                destination,
                source_object,
                conflict_strategy,
                placement,
            )
            .await
        }
    }
}

enum Renamed {
    Moved(CopiedTarget),
    CrossDevice,
}

async fn rename_into_place(
    from: &Path,
    destination: &Destination,
    source_object: &TransferSourceObject,
    conflict_strategy: TransferConflictStrategy,
    placement: &mut Placement<'_>,
) -> Result<Renamed, FileError> {
    match destination {
        Destination::Fresh(to) => {
            let kind = EntryNameKind::of_metadata(&source_object.metadata);
            let mut to = to.clone();
            loop {
                match rename_without_replacing(from, &to).await {
                    Ok(()) => return Ok(moved(to)),
                    Err(NoReplaceRenameError::TargetExists)
                        if conflict_strategy == TransferConflictStrategy::KeepBoth =>
                    {
                        to = first_available_entry_path(&to, kind).await?;
                    }
                    Err(NoReplaceRenameError::CrossDevice) => return Ok(Renamed::CrossDevice),
                    Err(error) => return Err(move_error(from, &to, error.into_io_error())),
                }
            }
        }
        Destination::Replace(to) => {
            let target_is_directory = fs::symlink_metadata(to)
                .await
                .map_err(|source| move_error(from, to, source))?
                .is_dir();
            if !source_object.metadata.is_dir() && !target_is_directory {
                // 普通文件、链接盖普通文件、链接：一次 rename，原子地换掉旧的。
                return match fs::rename(from, to).await {
                    Ok(()) => Ok(moved(to.clone())),
                    Err(error) if error.kind() == io::ErrorKind::CrossesDevices => {
                        Ok(Renamed::CrossDevice)
                    }
                    Err(source) => Err(move_error(from, to, source)),
                };
            }
            replace_by_renaming(from, to).await
        }
        Destination::MergeInto(to) => {
            merge_by_moving_children(from, to, conflict_strategy, placement).await
        }
    }
}

/// 牵涉目录的替换：旧的挪成隐藏备份，源改名过去，再删备份。改不过去（含跨设备）时把旧的挪回来。
async fn replace_by_renaming(from: &Path, to: &Path) -> Result<Renamed, FileError> {
    let backup = first_available_entry_path(&backup_path(to), EntryNameKind::Directory).await?;
    rename_without_replacing(to, &backup)
        .await
        .map_err(|error| move_error(from, to, error.into_io_error()))?;
    match rename_without_replacing(from, to).await {
        Ok(()) => {}
        Err(error) => {
            let _ = rename_without_replacing(&backup, to).await;
            return match error {
                NoReplaceRenameError::CrossDevice => Ok(Renamed::CrossDevice),
                error => Err(move_error(from, to, error.into_io_error())),
            };
        }
    }
    let removed = match fs::symlink_metadata(&backup).await {
        Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(&backup).await,
        Ok(_) => fs::remove_file(&backup).await,
        Err(error) => Err(error),
    };
    removed.map_err(|source| FileError::Delete {
        path: backup,
        source,
    })?;
    Ok(moved(to.to_path_buf()))
}

/// 目录合并进已有目录：子项逐个移进去（子目录接着合并，子文件、链接撞名就留在源里），
/// 最后源目录空了才删。
async fn merge_by_moving_children(
    from: &Path,
    to: &Path,
    conflict_strategy: TransferConflictStrategy,
    placement: &mut Placement<'_>,
) -> Result<Renamed, FileError> {
    let mut metadata_loss = MetadataLossSummary::default();
    let mut entries = fs::read_dir(from)
        .await
        .map_err(|source| move_error(from, to, source))?;
    while let Some(entry) = entries
        .next_entry()
        .await
        .map_err(|source| move_error(from, to, source))?
    {
        placement.controls.wait_until_running().await?;
        let source_child = entry.path();
        let source_object = inspect_transfer_source(&source_child).await?;
        let child_strategy = match source_object.kind {
            TransferSourceKind::Directory => conflict_strategy,
            _ => TransferConflictStrategy::Skip,
        };
        let Some(destination) = resolve_destination(
            &source_child,
            &to.join(entry.file_name()),
            &source_object.metadata,
            child_strategy,
        )
        .await?
        else {
            continue;
        };
        let source_after = placement.source_after;
        let placed = Box::pin(move_item(
            &source_child,
            &source_object,
            destination,
            child_strategy,
            placement,
        ))
        .await;
        // 一个子项跨设备不代表下一个也跨设备（挂载点在子目录里），各项自己判断。
        placement.source_after = source_after;
        metadata_loss.absorb(placed?.metadata_loss);
    }
    match fs::remove_dir(from).await {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => {}
        Err(source) => {
            return Err(FileError::Delete {
                path: from.to_path_buf(),
                source,
            })
        }
    }
    Ok(Renamed::Moved(CopiedTarget {
        target: Some(to.to_path_buf()),
        metadata_loss,
    }))
}

fn moved(target: std::path::PathBuf) -> Renamed {
    Renamed::Moved(CopiedTarget {
        target: Some(target),
        metadata_loss: MetadataLossSummary::default(),
    })
}
