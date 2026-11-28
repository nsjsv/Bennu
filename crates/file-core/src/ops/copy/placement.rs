//! 把一项（普通文件、目录、符号链接）放到目标。
//!
//! 普通文件先写「名字.part」，写完、元数据补好再改成正式名；目录直接建，再逐项放子项；
//! 链接直接建。失败、取消、程序中途退出时已经写下的都留着：没写完的文件就是那个 `.part`，
//! 用户一眼看得出（同 Dolphin），不替用户删任何东西。
//! 复制与跨盘移动共用这一套：移动在每项放好、核对源没被改过之后删掉源。

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use tokio::fs;

use crate::ops::rename_noreplace::{move_without_replacing, NoReplaceRenameError};
use crate::ops::transfer_strategy::{
    copy_regular_file_payload, RegularFilePayloadCopy, TransferStrategyEngine,
};
use crate::transfer_conflict::{first_available_entry_path, transfer_target_metadata_if_exists};
use crate::{EntryNameKind, FileError};

use super::super::copy_verification::{verify_copied_directory, verify_copied_file};
use super::super::metadata_loss::{MetadataKind, MetadataLossSummary};
use super::super::transfer_metadata::apply_transfer_metadata;
use super::super::transfer_object::{
    inspect_transfer_source, TransferSourceKind, TransferSourceObject,
};
use super::super::{already_exists_error, ensure_replace_target_does_not_contain_source_path};
use super::{
    copy_symbolic_link_to_target, CopiedTarget, FileOperationControls, ProgressSender,
    TransferConflictStrategy,
};

/// 放好之后源怎么办：复制留着；跨盘移动核对没变就删。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SourceAfterPlacement {
    Keep,
    Remove,
}

pub(super) struct Placement<'a> {
    pub(super) controls: &'a mut FileOperationControls,
    pub(super) progress: Option<&'a ProgressSender>,
    pub(super) strategy_engine: Option<&'a TransferStrategyEngine>,
    pub(super) source_after: SourceAfterPlacement,
}

/// 按冲突策略定下来的落点。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Destination {
    /// 目标不在（或「保留两者」选好的新名字）：直接放。
    Fresh(PathBuf),
    /// 目录对目录的合并：沿用已有目录，子项逐个放进去。
    MergeInto(PathBuf),
    /// 替换已有的：新内容完整写好之后才换下旧的，写一半失败时旧的不动。
    Replace(PathBuf),
}

/// 冲突策略在这里一次定下落点；`None` 表示这一项不做（跳过、合并时非目录对目录的冲突、源就是目标）。
pub(super) async fn resolve_destination(
    from: &Path,
    to: &Path,
    source_metadata: &std::fs::Metadata,
    conflict_strategy: TransferConflictStrategy,
) -> Result<Option<Destination>, FileError> {
    if from == to && conflict_strategy != TransferConflictStrategy::KeepBoth {
        return Ok(None);
    }
    let Some(target_metadata) = transfer_target_metadata_if_exists(to)
        .await
        .map_err(|source| copy_error(from, to, source))?
    else {
        return Ok(Some(Destination::Fresh(to.to_path_buf())));
    };
    match conflict_strategy {
        TransferConflictStrategy::Fail => Err(copy_error(from, to, already_exists_error())),
        TransferConflictStrategy::Skip => Ok(None),
        TransferConflictStrategy::KeepBoth => {
            first_available_entry_path(to, EntryNameKind::of_metadata(source_metadata))
                .await
                .map(|path| Some(Destination::Fresh(path)))
        }
        TransferConflictStrategy::Replace => {
            ensure_replace_target_does_not_contain_source_path(from, to, &target_metadata)?;
            Ok(Some(Destination::Replace(to.to_path_buf())))
        }
        TransferConflictStrategy::Merge => Ok((source_metadata.is_dir()
            && target_metadata.is_dir())
        .then(|| Destination::MergeInto(to.to_path_buf()))),
    }
}

pub(super) async fn place(
    from: &Path,
    destination: Destination,
    source_object: &TransferSourceObject,
    conflict_strategy: TransferConflictStrategy,
    placement: &mut Placement<'_>,
) -> Result<CopiedTarget, FileError> {
    match destination {
        Destination::Fresh(to) => {
            place_fresh(from, to, source_object, conflict_strategy, placement).await
        }
        Destination::MergeInto(to) => {
            let metadata_loss =
                place_directory_tree(from, &to, None, conflict_strategy, placement).await?;
            Ok(CopiedTarget {
                target: Some(to),
                metadata_loss,
            })
        }
        Destination::Replace(to) => place_replacing(from, to, source_object, placement).await,
    }
}

async fn place_fresh(
    from: &Path,
    to: PathBuf,
    source_object: &TransferSourceObject,
    conflict_strategy: TransferConflictStrategy,
    placement: &mut Placement<'_>,
) -> Result<CopiedTarget, FileError> {
    let kind = EntryNameKind::of_metadata(&source_object.metadata);
    match &source_object.kind {
        TransferSourceKind::RegularFile => {
            let (part, lost) = write_part(from, &to, source_object, placement).await?;
            let to = publish(&part, to, kind, conflict_strategy).await?;
            remove_placed_source(from, &to, source_object, placement.source_after).await?;
            Ok(single_entry(to, lost))
        }
        TransferSourceKind::SymbolicLink { .. } => {
            let mut to = to;
            let lost = loop {
                match copy_symbolic_link_to_target(from, &to, source_object, placement.controls)
                    .await
                {
                    // 定名之后才有人占了这个名字：「保留两者」换下一个可用的。
                    Err(FileError::Copy { source, .. })
                        if source.kind() == io::ErrorKind::AlreadyExists
                            && conflict_strategy == TransferConflictStrategy::KeepBoth =>
                    {
                        to = first_available_entry_path(&to, kind).await?;
                    }
                    placed => break placed?,
                }
            };
            remove_placed_source(from, &to, source_object, placement.source_after).await?;
            Ok(single_entry(to, lost))
        }
        TransferSourceKind::Directory => {
            if to.starts_with(from) {
                return Err(FileError::InvalidInput {
                    path: to,
                    message: "cannot copy a directory into itself".to_owned(),
                });
            }
            let to = create_directory(from, to, conflict_strategy).await?;
            let metadata_loss =
                place_directory_tree(from, &to, Some(source_object), conflict_strategy, placement)
                    .await?;
            Ok(CopiedTarget {
                target: Some(to),
                metadata_loss,
            })
        }
    }
}

/// 替换：普通文件、链接换普通文件、链接是一次 `rename`（原子地盖掉旧的）；牵涉目录时先把新内容完整放到
/// 旁边的 `.part`，再把旧的挪成隐藏备份、新的改成正式名、最后删备份。
async fn place_replacing(
    from: &Path,
    to: PathBuf,
    source_object: &TransferSourceObject,
    placement: &mut Placement<'_>,
) -> Result<CopiedTarget, FileError> {
    let target_metadata = fs::symlink_metadata(&to)
        .await
        .map_err(|source| copy_error(from, &to, source))?;
    let kind = EntryNameKind::of_metadata(&source_object.metadata);
    let part = first_available_entry_path(&part_path(&to), kind).await?;
    if !source_object.metadata.is_dir() && !target_metadata.is_dir() {
        let lost = match &source_object.kind {
            TransferSourceKind::RegularFile => {
                write_part_at(from, &part, source_object, placement).await?
            }
            _ => {
                copy_symbolic_link_to_target(from, &part, source_object, placement.controls).await?
            }
        };
        fs::rename(&part, &to)
            .await
            .map_err(|source| copy_error(from, &to, source))?;
        remove_placed_source(from, &to, source_object, placement.source_after).await?;
        return Ok(single_entry(to, lost));
    }
    let placed = place_fresh(
        from,
        part,
        source_object,
        TransferConflictStrategy::Fail,
        placement,
    )
    .await?;
    let part = placed
        .target
        .clone()
        .expect("a fresh placement always has a target");
    swap_in(&part, &to).await?;
    Ok(CopiedTarget {
        target: Some(to.clone()),
        metadata_loss: placed.metadata_loss.rebased(&part, &to),
    })
}

/// 新的已经完整放在 `part`：旧的挪成同目录下的隐藏备份，新的改成正式名，再删备份。
/// 新的改不过去时把旧的挪回来，两样都还在。
async fn swap_in(part: &Path, to: &Path) -> Result<(), FileError> {
    let backup = first_available_entry_path(&backup_path(to), EntryNameKind::Directory).await?;
    rename_without_replacing(to, &backup)
        .await
        .map_err(|error| move_error(to, &backup, error.into_io_error()))?;
    if let Err(error) = rename_without_replacing(part, to).await {
        let _ = rename_without_replacing(&backup, to).await;
        return Err(move_error(part, to, error.into_io_error()));
    }
    let backup_metadata =
        fs::symlink_metadata(&backup)
            .await
            .map_err(|source| FileError::Delete {
                path: backup.clone(),
                source,
            })?;
    let removed = if backup_metadata.is_dir() {
        fs::remove_dir_all(&backup).await
    } else {
        fs::remove_file(&backup).await
    };
    removed.map_err(|source| FileError::Delete {
        path: backup,
        source,
    })
}

/// 目录树：根已经在了（新建的，或合并时已有的）。`root_source` 是新建根的源，最后给它补元数据；
/// 合并进已有目录时为 `None`，不动已有目录的元数据。
async fn place_directory_tree(
    from: &Path,
    to: &Path,
    root_source: Option<&TransferSourceObject>,
    conflict_strategy: TransferConflictStrategy,
    placement: &mut Placement<'_>,
) -> Result<MetadataLossSummary, FileError> {
    let mut metadata_loss = MetadataLossSummary::default();
    let mut pending = vec![TreeStep::RemoveSourceDirectory {
        source: from.to_path_buf(),
    }];
    if let Some(source_object) = root_source {
        pending.push(TreeStep::PreserveMetadata {
            source: from.to_path_buf(),
            target: to.to_path_buf(),
            source_object: source_object.clone(),
        });
    }
    pending.push(TreeStep::PlaceChildren {
        source: from.to_path_buf(),
        target: to.to_path_buf(),
    });
    verify_copied_directory(from, to).await?;

    while let Some(step) = pending.pop() {
        placement.controls.wait_until_running().await?;
        match step {
            TreeStep::PreserveMetadata {
                source,
                target,
                source_object,
            } => {
                let lost = apply_transfer_metadata(&source, &target, &source_object).await?;
                metadata_loss.record(&target, lost);
            }
            TreeStep::RemoveSourceDirectory { source } => {
                remove_placed_source_directory(&source, placement.source_after).await?;
            }
            TreeStep::PlaceChildren { source, target } => {
                place_children(
                    &source,
                    &target,
                    conflict_strategy,
                    placement,
                    &mut pending,
                    &mut metadata_loss,
                )
                .await?;
            }
        }
    }
    Ok(metadata_loss)
}

enum TreeStep {
    PlaceChildren {
        source: PathBuf,
        target: PathBuf,
    },
    PreserveMetadata {
        source: PathBuf,
        target: PathBuf,
        source_object: TransferSourceObject,
    },
    RemoveSourceDirectory {
        source: PathBuf,
    },
}

async fn place_children(
    source_directory: &Path,
    target_directory: &Path,
    conflict_strategy: TransferConflictStrategy,
    placement: &mut Placement<'_>,
    pending: &mut Vec<TreeStep>,
    metadata_loss: &mut MetadataLossSummary,
) -> Result<(), FileError> {
    let mut entries = fs::read_dir(source_directory)
        .await
        .map_err(|source| copy_error(source_directory, target_directory, source))?;
    while let Some(entry) = entries
        .next_entry()
        .await
        .map_err(|source| copy_error(source_directory, target_directory, source))?
    {
        placement.controls.wait_until_running().await?;
        let source_child = entry.path();
        let source_object = inspect_transfer_source(&source_child).await?;
        // 合并时子目录接着合并，子文件、链接撞名就留着已有的。
        let child_strategy = match (&source_object.kind, conflict_strategy) {
            (TransferSourceKind::Directory, _) => conflict_strategy,
            (_, TransferConflictStrategy::Merge) => TransferConflictStrategy::Skip,
            _ => conflict_strategy,
        };
        let Some(destination) = resolve_destination(
            &source_child,
            &target_directory.join(entry.file_name()),
            &source_object.metadata,
            child_strategy,
        )
        .await?
        else {
            continue;
        };
        match (&source_object.kind, destination) {
            (TransferSourceKind::Directory, Destination::Fresh(target_child)) => {
                let target_child =
                    create_directory(&source_child, target_child, child_strategy).await?;
                pending.push(TreeStep::RemoveSourceDirectory {
                    source: source_child.clone(),
                });
                pending.push(TreeStep::PreserveMetadata {
                    source: source_child.clone(),
                    target: target_child.clone(),
                    source_object,
                });
                pending.push(TreeStep::PlaceChildren {
                    source: source_child,
                    target: target_child,
                });
            }
            (TransferSourceKind::Directory, Destination::MergeInto(target_child)) => {
                pending.push(TreeStep::RemoveSourceDirectory {
                    source: source_child.clone(),
                });
                pending.push(TreeStep::PlaceChildren {
                    source: source_child,
                    target: target_child,
                });
            }
            (_, destination) => {
                let placed = Box::pin(place(
                    &source_child,
                    destination,
                    &source_object,
                    child_strategy,
                    placement,
                ))
                .await?;
                metadata_loss.absorb(placed.metadata_loss);
            }
        }
    }
    Ok(())
}

/// 新建目录；定名之后有人抢先用了这个名字时，「保留两者」换下一个，其它策略报冲突。
async fn create_directory(
    from: &Path,
    mut to: PathBuf,
    conflict_strategy: TransferConflictStrategy,
) -> Result<PathBuf, FileError> {
    loop {
        match fs::create_dir(&to).await {
            Ok(()) => return Ok(to),
            Err(source)
                if source.kind() == io::ErrorKind::AlreadyExists
                    && conflict_strategy == TransferConflictStrategy::KeepBoth =>
            {
                to = first_available_entry_path(&to, EntryNameKind::Directory).await?;
            }
            Err(source) => return Err(copy_error(from, &to, source)),
        }
    }
}

/// 写到 `名字.part`（被占用时取下一个可用的 `.part` 名），返回 `.part` 的路径和没能保留的元数据。
async fn write_part(
    from: &Path,
    to: &Path,
    source_object: &TransferSourceObject,
    placement: &mut Placement<'_>,
) -> Result<(PathBuf, BTreeSet<MetadataKind>), FileError> {
    let part = first_available_entry_path(&part_path(to), EntryNameKind::File).await?;
    let lost = write_part_at(from, &part, source_object, placement).await?;
    Ok((part, lost))
}

async fn write_part_at(
    from: &Path,
    part: &Path,
    source_object: &TransferSourceObject,
    placement: &mut Placement<'_>,
) -> Result<BTreeSet<MetadataKind>, FileError> {
    let metadata = &source_object.metadata;
    let local_engine;
    let engine = match placement.strategy_engine {
        Some(engine) => engine,
        None => {
            local_engine = TransferStrategyEngine::probe(metadata.dev(), part);
            &local_engine
        }
    };
    copy_regular_file_payload(RegularFilePayloadCopy {
        source: from,
        target: part,
        source_device: metadata.dev(),
        bytes_total: metadata.len(),
        engine,
        controls: placement.controls,
        progress: placement.progress,
    })
    .await?;
    verify_copied_file(from, part, metadata, placement.controls).await?;
    let lost = apply_transfer_metadata(from, part, source_object).await?;
    placement.controls.wait_until_running().await?;
    Ok(lost)
}

/// `.part` 改成正式名，绝不覆盖；定名之后有人抢先用了这个名字时，「保留两者」换下一个。
async fn publish(
    part: &Path,
    mut to: PathBuf,
    kind: EntryNameKind,
    conflict_strategy: TransferConflictStrategy,
) -> Result<PathBuf, FileError> {
    loop {
        match rename_without_replacing(part, &to).await {
            Ok(()) => return Ok(to),
            Err(NoReplaceRenameError::TargetExists)
                if conflict_strategy == TransferConflictStrategy::KeepBoth =>
            {
                to = first_available_entry_path(&to, kind).await?;
            }
            Err(error) => return Err(copy_error(part, &to, error.into_io_error())),
        }
    }
}

/// 跨盘移动：放好的这一项，源从开始复制到现在没被改过（设备、inode、大小、修改与变更时间都一样）才删。
async fn remove_placed_source(
    from: &Path,
    to: &Path,
    source_object: &TransferSourceObject,
    source_after: SourceAfterPlacement,
) -> Result<(), FileError> {
    if source_after == SourceAfterPlacement::Keep {
        return Ok(());
    }
    let now = fs::symlink_metadata(from)
        .await
        .map_err(|source| move_error(from, to, source))?;
    if !unchanged_since(&source_object.metadata, &now) {
        return Err(move_error(
            from,
            to,
            io::Error::other("the source changed while it was being moved; it was kept"),
        ));
    }
    fs::remove_file(from)
        .await
        .map_err(|source| FileError::Delete {
            path: from.to_path_buf(),
            source,
        })
}

/// 子项都移走之后删源目录；里面还有东西（合并时跳过的、移动期间新出现的）就留着它。
async fn remove_placed_source_directory(
    source: &Path,
    source_after: SourceAfterPlacement,
) -> Result<(), FileError> {
    if source_after == SourceAfterPlacement::Keep {
        return Ok(());
    }
    match fs::remove_dir(source).await {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => Ok(()),
        Err(source_error) => Err(FileError::Delete {
            path: source.to_path_buf(),
            source: source_error,
        }),
    }
}

fn unchanged_since(before: &std::fs::Metadata, now: &std::fs::Metadata) -> bool {
    before.dev() == now.dev()
        && before.ino() == now.ino()
        && before.len() == now.len()
        && before.mtime() == now.mtime()
        && before.mtime_nsec() == now.mtime_nsec()
        && before.ctime() == now.ctime()
        && before.ctime_nsec() == now.ctime_nsec()
}

pub(super) async fn rename_without_replacing(
    from: &Path,
    to: &Path,
) -> Result<(), NoReplaceRenameError> {
    let (from, to) = (from.to_path_buf(), to.to_path_buf());
    tokio::task::spawn_blocking(move || move_without_replacing(&from, &to))
        .await
        .unwrap_or_else(|error| Err(NoReplaceRenameError::Failed(io::Error::other(error))))
}

/// 「名字.part」：没写完的文件在目标里的样子。
fn part_path(to: &Path) -> PathBuf {
    let mut name = to.file_name().map(OsString::from).unwrap_or_default();
    name.push(".part");
    to.with_file_name(name)
}

/// 替换时旧目标挪去的地方：同目录下的隐藏名，删掉之前出了事用户还找得到。
pub(super) fn backup_path(to: &Path) -> PathBuf {
    let mut name = OsString::from(".");
    name.push(to.file_name().unwrap_or_default());
    name.push(".replaced");
    to.with_file_name(name)
}

fn single_entry(target: PathBuf, lost: BTreeSet<MetadataKind>) -> CopiedTarget {
    let mut metadata_loss = MetadataLossSummary::default();
    metadata_loss.record(&target, lost);
    CopiedTarget {
        target: Some(target),
        metadata_loss,
    }
}

fn copy_error(from: &Path, to: &Path, source: io::Error) -> FileError {
    FileError::Copy {
        from: from.to_path_buf(),
        to: to.to_path_buf(),
        source,
    }
}

pub(super) fn move_error(from: &Path, to: &Path, source: io::Error) -> FileError {
    FileError::Move {
        from: from.to_path_buf(),
        to: to.to_path_buf(),
        source,
    }
}

#[cfg(test)]
#[path = "placement_tests.rs"]
mod tests;
