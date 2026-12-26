//! 把一项（普通文件、目录、符号链接）放到目标。
//!
//! 普通文件先写「.名字.part」，写完、元数据补好再改成正式名；目录直接建，再逐项放子项；
//! 链接直接建。失败、取消时删掉这次自己建的、没换成正式名的 `.part`（2026-12-19 用户定：盘满失败后
//! 隐藏的 `.part` 占着剩下的空间、用户找不到）；别的已经放好的都留着，不替用户删。程序被杀时来不及删，
//! 留下的 `.part` 显示隐藏文件时认得出。
//! 复制与跨盘移动共用这一套：移动把放好的源记下，刷盘以后再删（见 `source_removal`）。

use futures_util::stream::{FuturesUnordered, StreamExt};
use std::collections::BTreeSet;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use tokio::fs;

use crate::ops::transfer_strategy::{
    copy_regular_file_payload, remove_unfinished_target, RegularFilePayloadCopy,
    TransferStrategyEngine,
};
use crate::ops::{
    move_without_replacing, no_replace_rename_error, NoReplaceRenameError, SystemEntryFilesystem,
    UnrestoredEntry,
};
use crate::transfer_conflict::{first_available_entry_path, transfer_target_metadata_if_exists};
use crate::{delete_path_permanently, hidden_sibling_path, EntryNameKind, FileError};

use super::super::already_exists_error;
use super::super::copy_verification::{verify_copied_directory, verify_copied_file};
use super::super::metadata_loss::{MetadataKind, MetadataLossSummary};
use super::super::run_blocking;
use super::super::transfer_metadata::{apply_transfer_metadata, preserve_transfer_metadata};
use super::super::transfer_object::{
    inspect_transfer_source, TransferSourceKind, TransferSourceObject,
};
use super::nesting::{ensure_replacement_outlives_the_target, ensure_target_is_another_item};
use super::source_removal::{MovedSources, SourceAfterPlacement};
use super::{
    copy_symbolic_link_to_target, CopiedTarget, FileOperationControls, ProgressSender,
    StoppedTransfer, TransferConflictStrategy,
};

pub(super) struct Placement<'a> {
    pub(super) controls: &'a mut FileOperationControls,
    pub(super) progress: Option<&'a ProgressSender>,
    pub(super) strategy_engine: Option<&'a TransferStrategyEngine>,
    pub(super) source_after: SourceAfterPlacement<'a>,
}

impl Placement<'_> {
    /// 别的都一样，放好的源记进 `sources`；没有是复制，不记。
    fn recording_into<'b>(&'b mut self, sources: Option<&'b MovedSources>) -> Placement<'b> {
        Placement {
            controls: self.controls,
            progress: self.progress,
            strategy_engine: self.strategy_engine,
            source_after: sources.map_or(
                SourceAfterPlacement::Keep,
                SourceAfterPlacement::RemoveLater,
            ),
        }
    }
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

impl Destination {
    pub(super) fn path(&self) -> &Path {
        match self {
            Self::Fresh(path) | Self::MergeInto(path) | Self::Replace(path) => path,
        }
    }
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
            ensure_target_is_another_item(to, source_metadata, &target_metadata)?;
            ensure_replacement_outlives_the_target(from, to, source_metadata, &target_metadata)
                .await?;
            Ok(Some(Destination::Replace(to.to_path_buf())))
        }
        TransferConflictStrategy::Merge => {
            if !source_metadata.is_dir() || !target_metadata.is_dir() {
                return Ok(None);
            }
            ensure_target_is_another_item(to, source_metadata, &target_metadata)?;
            Ok(Some(Destination::MergeInto(to.to_path_buf())))
        }
    }
}

pub(super) async fn place(
    from: &Path,
    destination: Destination,
    source_object: &TransferSourceObject,
    conflict_strategy: TransferConflictStrategy,
    placement: &mut Placement<'_>,
) -> Result<CopiedTarget, StoppedTransfer> {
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
                leftover_backup: None,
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
) -> Result<CopiedTarget, StoppedTransfer> {
    let kind = EntryNameKind::of_metadata(&source_object.metadata);
    match &source_object.kind {
        TransferSourceKind::RegularFile => {
            let (part, lost) = write_part(from, &to, source_object, placement).await?;
            let to = discarding_part_on_failure(
                &part,
                publish(from, &part, to, kind, conflict_strategy),
            )
            .await?;
            placement.source_after.item_placed(from, &to, source_object);
            Ok(single_entry(to, lost))
        }
        TransferSourceKind::SymbolicLink { .. } => {
            let mut to = to;
            let lost = loop {
                match copy_symbolic_link_to_target(from, &to, source_object).await {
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
            placement.source_after.item_placed(from, &to, source_object);
            Ok(single_entry(to, lost))
        }
        TransferSourceKind::Directory => {
            let to = create_directory(from, to, conflict_strategy).await?;
            let inside = match placement.source_after {
                SourceAfterPlacement::Keep => None,
                SourceAfterPlacement::RemoveLater(moved) => Some((moved, moved.staged())),
            };
            let placed = place_directory_tree(
                from,
                &to,
                Some(source_object),
                conflict_strategy,
                &mut placement.recording_into(inside.as_ref().map(|(_, inside)| inside)),
            )
            .await;
            match (inside, &placed) {
                (None, _) => {}
                (Some((moved, inside)), Ok(_)) => moved.tree_placed(from, inside),
                (Some((moved, inside)), Err(_)) => moved.tree_interrupted(inside),
            }
            match placed {
                Ok(metadata_loss) => Ok(CopiedTarget {
                    target: Some(to),
                    metadata_loss,
                    leftover_backup: None,
                }),
                Err(error) => Err(StoppedTransfer {
                    error,
                    unfinished: Some(to),
                }),
            }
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
) -> Result<CopiedTarget, StoppedTransfer> {
    let target_metadata = fs::symlink_metadata(&to)
        .await
        .map_err(|source| copy_error(from, &to, source))?;
    let kind = EntryNameKind::of_metadata(&source_object.metadata);
    let part = first_available_entry_path(&part_path(&to), kind).await?;
    if !source_object.metadata.is_dir() && !target_metadata.is_dir() {
        let lost = match &source_object.kind {
            TransferSourceKind::RegularFile => {
                write_part_at(from, &part, source_object, placement).await
            }
            _ => copy_symbolic_link_to_target(from, &part, source_object).await,
        }
        .map_err(|error| reported_at_final_name(error, &part, &to))?;
        discarding_part_on_failure(&part, async {
            fs::rename(&part, &to)
                .await
                .map_err(|source| copy_error(from, &to, source))
        })
        .await?;
        placement.source_after.item_placed(from, &to, source_object);
        return Ok(single_entry(to, lost));
    }
    // 换进去之前出错、取消时一个源都不能删，所以先记在另一份里。
    let staged = match placement.source_after {
        SourceAfterPlacement::Keep => None,
        SourceAfterPlacement::RemoveLater(moved) => Some((moved, moved.staged())),
    };
    let placed = place_fresh(
        from,
        part.clone(),
        source_object,
        TransferConflictStrategy::Fail,
        &mut placement.recording_into(staged.as_ref().map(|(_, staged)| staged)),
    )
    .await
    .map_err(|stopped| StoppedTransfer {
        error: reported_at_final_name(stopped.error, &part, &to),
        ..stopped
    })?;
    let backup = swap_in(from, &part, &to)
        .await
        .map_err(|error| StoppedTransfer {
            error,
            unfinished: Some(part.clone()),
        })?;
    if let Some((moved, staged)) = staged {
        moved.absorb_swapped_in(staged, &part, &to);
    }
    Ok(CopiedTarget {
        target: Some(to.clone()),
        metadata_loss: placed.metadata_loss.rebased(&part, &to),
        leftover_backup: delete_path_permanently(&backup).await.err(),
    })
}

/// 新的已经完整放在 `part`：旧的挪成同目录下的隐藏备份，新的改成正式名，返回备份在哪。
/// 换不进去时报的是“复制 `from` 到 `to`”，不报中间的临时名。
async fn swap_in(from: &Path, part: &Path, to: &Path) -> Result<PathBuf, FileError> {
    let backup = first_available_entry_path(&backup_path(to), EntryNameKind::Directory).await?;
    rename_without_replacing(to, &backup)
        .await
        .map_err(|error| copy_error(from, to, error.into_io_error()))?;
    if let Err(error) = rename_without_replacing(part, to).await {
        let cause = copy_error(from, to, error.into_io_error());
        return Err(not_swapped(cause, put_back(&backup, to).await));
    }
    Ok(backup)
}

/// 新的换不进去：把旧的从 `backup` 挪回 `to`，两样都还在。
pub(super) async fn put_back(backup: &Path, to: &Path) -> Result<(), UnrestoredEntry> {
    rename_without_replacing(backup, to)
        .await
        .map_err(|error| UnrestoredEntry {
            original: to.to_path_buf(),
            current: backup.to_path_buf(),
            error: no_replace_rename_error(error, backup, to),
        })
}

/// 旧的没能挪回去时（那个名字又被占了、盘拔了）连它此刻在哪一起报：它在隐藏的名字下，不说就等于丢了。
pub(super) fn not_swapped(cause: FileError, old: Result<(), UnrestoredEntry>) -> FileError {
    match old {
        Ok(()) => cause,
        Err(unrestored) => FileError::EntryMovesIncomplete {
            cause: Box::new(cause),
            unrestored: vec![unrestored],
            leftover_entries: Vec::new(),
        },
    }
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
        into: root_source.map_or(TargetDirectory::Existing, |_| TargetDirectory::Created),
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
                placement.source_after.directory_placed(&source);
            }
            TreeStep::PlaceChildren {
                source,
                target,
                into,
            } => {
                place_children(
                    &source,
                    &target,
                    into,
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
        into: TargetDirectory,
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

/// 子项要放进的目录是这次新建的，还是本来就有（合并进去）。新建的目录里本来什么都没有，子项不用先查
/// 目标在不在：落名用的都是不覆盖的原语，真有别人同时放了同名的东西也只会报冲突，不会盖掉。
/// 一个小文件省一趟线程池。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TargetDirectory {
    Created,
    Existing,
}

/// 一个目录下的子项按目标盘的并行度同时放。一个小文件要在线程池里来回好几趟（打开、建 `.part`、
/// 校验、补元数据、改名），一个接一个放时，10 万个小文件的文件夹要 17 s（2026-11-28 实测，cp 2.2 s）。
/// 子目录在这里建好，它的子项和元数据交回外层的步骤栈，目录元数据照样等所有后代放完才补。
/// 一项出错就不再开始新的，已经在放的放完，再报第一个错误。
async fn place_children(
    source_directory: &Path,
    target_directory: &Path,
    into: TargetDirectory,
    conflict_strategy: TransferConflictStrategy,
    placement: &mut Placement<'_>,
    pending: &mut Vec<TreeStep>,
    metadata_loss: &mut MetadataLossSummary,
) -> Result<(), FileError> {
    match into {
        TargetDirectory::Created => {}
        TargetDirectory::Existing => {
            placement
                .source_after
                .will_write_into(source_directory, target_directory)
                .await?;
        }
    }
    let mut entries = fs::read_dir(source_directory)
        .await
        .map_err(|source| copy_error(source_directory, target_directory, source))?;
    let parallelism = placement
        .strategy_engine
        .map_or(1, TransferStrategyEngine::parallelism);
    let siblings = Siblings {
        into,
        conflict_strategy,
        progress: placement.progress,
        strategy_engine: placement.strategy_engine,
        source_after: placement.source_after,
    };
    let mut running = FuturesUnordered::new();
    let mut listing = true;
    let mut first_error = None;
    loop {
        while listing && first_error.is_none() && running.len() < parallelism {
            match entries.next_entry().await {
                Ok(Some(entry)) => running.push(place_child(
                    entry.path(),
                    target_directory.join(entry.file_name()),
                    placement.controls.clone(),
                    siblings,
                )),
                Ok(None) => listing = false,
                Err(source) => {
                    listing = false;
                    first_error = Some(copy_error(source_directory, target_directory, source));
                }
            }
        }
        let Some(placed) = running.next().await else {
            break;
        };
        match placed {
            Ok(PlacedChild::Leaf(lost)) => metadata_loss.absorb(lost),
            Ok(PlacedChild::Directory(steps)) => pending.extend(steps),
            Ok(PlacedChild::Skipped) => {}
            Err(error) => {
                first_error.get_or_insert(error);
            }
        }
    }
    first_error.map_or(Ok(()), Err)
}

enum PlacedChild {
    Leaf(MetadataLossSummary),
    /// 建好了（或合并进已有的）子目录：它的步骤，按出栈顺序的反序排好。
    Directory(Vec<TreeStep>),
    Skipped,
}

/// 同一目录下各子项共用的放法。
#[derive(Clone, Copy)]
struct Siblings<'a> {
    into: TargetDirectory,
    conflict_strategy: TransferConflictStrategy,
    progress: Option<&'a ProgressSender>,
    strategy_engine: Option<&'a TransferStrategyEngine>,
    source_after: SourceAfterPlacement<'a>,
}

/// 同时放的子项各拿一份控制句柄（暂停、取消对它们一起生效）。
async fn place_child(
    source_child: PathBuf,
    target_child: PathBuf,
    mut controls: FileOperationControls,
    siblings: Siblings<'_>,
) -> Result<PlacedChild, FileError> {
    let Siblings {
        into,
        conflict_strategy,
        progress,
        strategy_engine,
        source_after,
    } = siblings;
    controls.wait_until_running().await?;
    let source_child = source_child.as_path();
    let source_object = inspect_transfer_source(source_child).await?;
    // 合并时子目录接着合并，子文件、链接撞名就留着已有的。
    let child_strategy = match (&source_object.kind, conflict_strategy) {
        (TransferSourceKind::Directory, _) => conflict_strategy,
        (_, TransferConflictStrategy::Merge) => TransferConflictStrategy::Skip,
        _ => conflict_strategy,
    };
    let destination = match into {
        TargetDirectory::Created => Some(Destination::Fresh(target_child)),
        TargetDirectory::Existing => {
            resolve_destination(
                source_child,
                &target_child,
                &source_object.metadata,
                child_strategy,
            )
            .await?
        }
    };
    let Some(destination) = destination else {
        return Ok(PlacedChild::Skipped);
    };
    let source = source_child.to_path_buf();
    match (&source_object.kind, destination) {
        (TransferSourceKind::Directory, Destination::Fresh(target_child)) => {
            let target = create_directory(source_child, target_child, child_strategy).await?;
            Ok(PlacedChild::Directory(vec![
                TreeStep::RemoveSourceDirectory {
                    source: source.clone(),
                },
                TreeStep::PreserveMetadata {
                    source: source.clone(),
                    target: target.clone(),
                    source_object,
                },
                TreeStep::PlaceChildren {
                    source,
                    target,
                    into: TargetDirectory::Created,
                },
            ]))
        }
        (TransferSourceKind::Directory, Destination::MergeInto(target)) => {
            Ok(PlacedChild::Directory(vec![
                TreeStep::RemoveSourceDirectory {
                    source: source.clone(),
                },
                TreeStep::PlaceChildren {
                    source,
                    target,
                    into: TargetDirectory::Existing,
                },
            ]))
        }
        (_, destination) => {
            let placed = Box::pin(place(
                source_child,
                destination,
                &source_object,
                child_strategy,
                &mut Placement {
                    controls: &mut controls,
                    progress,
                    strategy_engine,
                    source_after,
                },
            ))
            .await
            .map_err(|stopped| stopped.error)?;
            Ok(PlacedChild::Leaf(placed.metadata_loss))
        }
    }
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

/// 写到 `.名字.part`（被占用时取下一个可用的 `.part` 名），返回 `.part` 的路径和没能保留的元数据。
async fn write_part(
    from: &Path,
    to: &Path,
    source_object: &TransferSourceObject,
    placement: &mut Placement<'_>,
) -> Result<(PathBuf, BTreeSet<MetadataKind>), FileError> {
    // 先直接新建「.名字.part」，被占用了才去找下一个空名：先查再建要多走一趟线程池，还挡不住
    // 查完之后才出现的同名文件。
    let mut part = part_path(to);
    loop {
        match write_part_at(from, &part, source_object, placement).await {
            Err(FileError::Copy { source, .. })
                if source.kind() == io::ErrorKind::AlreadyExists =>
            {
                part = first_available_entry_path(&part, EntryNameKind::File).await?;
            }
            Err(error) => return Err(reported_at_final_name(error, &part, to)),
            Ok(lost) => return Ok((part, lost)),
        }
    }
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
    // 没拷完时 `copy_regular_file_payload` 自己删掉它建的 `.part`；拷完以后的每一步失败在这里删。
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
    discarding_part_on_failure(part, finish_part(from, part, source_object, placement)).await
}

/// 拷完的 `.part`：校验写好的类型、长度，再补元数据。
async fn finish_part(
    from: &Path,
    part: &Path,
    source_object: &TransferSourceObject,
    placement: &mut Placement<'_>,
) -> Result<BTreeSet<MetadataKind>, FileError> {
    placement.controls.wait_until_running().await?;
    // 校验写好的类型、长度，再补元数据：放在线程池的同一趟里，小文件少一次线程往返。
    let (source, part, source_object) = (
        from.to_path_buf(),
        part.to_path_buf(),
        source_object.clone(),
    );
    let lost = run_blocking(move || {
        verify_copied_file(&source, &part, &source_object.metadata)?;
        preserve_transfer_metadata(&source, &part, &source_object)
    })
    .await?;
    placement.controls.wait_until_running().await?;
    Ok(lost)
}

/// `.part` 改成正式名，绝不覆盖；定名之后有人抢先用了这个名字时，「保留两者」换下一个。
async fn publish(
    from: &Path,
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
            Err(error) => return Err(copy_error(from, &to, error.into_io_error())),
        }
    }
}

pub(super) async fn rename_without_replacing(
    from: &Path,
    to: &Path,
) -> Result<(), NoReplaceRenameError> {
    let (from, to) = (from.to_path_buf(), to.to_path_buf());
    tokio::task::spawn_blocking(move || {
        move_without_replacing(&mut SystemEntryFilesystem, &from, &to)
    })
    .await
    .unwrap_or_else(|error| Err(NoReplaceRenameError::Failed(io::Error::other(error))))
}

/// 这次自己建的 `.part` 没换成正式名就失败、取消了：删掉，不留着占盘。返回原来的错：用户要知道的是复制为什么
/// 没成；删不掉时另记警告。
async fn discarding_part_on_failure<T>(
    part: &Path,
    step: impl std::future::Future<Output = Result<T, FileError>>,
) -> Result<T, FileError> {
    let result = step.await;
    if result.is_err() {
        remove_unfinished_target(part).await;
    }
    result
}

/// 「.名字.part」：没写完的文件在目标里的样子。点开头平时看不见（进度由界面的占位行显示）；
/// 显示隐藏文件时仍认得出是哪个文件、没写完。
fn part_path(to: &Path) -> PathBuf {
    hidden_sibling_path(to, ".part")
}

/// 替换时旧目标挪去的地方：同目录下的隐藏名，删掉之前出了事用户还找得到。
pub(super) fn backup_path(to: &Path) -> PathBuf {
    hidden_sibling_path(to, ".replaced")
}

fn single_entry(target: PathBuf, lost: BTreeSet<MetadataKind>) -> CopiedTarget {
    let mut metadata_loss = MetadataLossSummary::default();
    metadata_loss.record(&target, lost);
    CopiedTarget {
        target: Some(target),
        metadata_loss,
        leftover_backup: None,
    }
}

/// 临时名（文件的 `.part`、替换目录时整棵新内容所在的 `.part`）只是放的过程：一项放失败时报用户要的
/// 位置，里面的子项按同样换算。放的过程中带目标路径的错误都在这里列着，其余的不带目标路径。
fn reported_at_final_name(error: FileError, staged: &Path, final_path: &Path) -> FileError {
    let rebased = |path: PathBuf| super::super::rebased_path(path, staged, final_path);
    match error {
        FileError::Copy { from, to, source } => FileError::Copy {
            from,
            to: rebased(to),
            source,
        },
        FileError::Move { from, to, source } => FileError::Move {
            from,
            to: rebased(to),
            source,
        },
        FileError::PreserveTimes { path, source } => FileError::PreserveTimes {
            path: rebased(path),
            source,
        },
        FileError::Metadata { path, source } => FileError::Metadata {
            path: rebased(path),
            source,
        },
        FileError::InvalidInput { path, message } => FileError::InvalidInput {
            path: rebased(path),
            message,
        },
        FileError::EntryNameCandidatesExhausted { directory, base } => {
            FileError::EntryNameCandidatesExhausted {
                directory: rebased(directory),
                base,
            }
        }
        other => other,
    }
}

pub(super) fn copy_error(from: &Path, to: &Path, source: io::Error) -> FileError {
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
