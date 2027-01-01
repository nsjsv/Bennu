//! 放一个普通文件或链接。从写 `.part` 到改成正式名都在同一个阻塞线程里做完：小文件的系统调用一个几微秒，
//! 每一步换一次线程的话，一大半时间花在换线程上（1 万个小文件，2026-12-31 实测 CPU 1.16 秒，不换线程 0.58）。

use std::collections::BTreeSet;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::ops::transfer_strategy::{
    copy_regular_file_payload, remove_unfinished_target, RegularFilePayloadCopy,
    TransferStrategyEngine,
};
use crate::ops::{move_without_replacing, NoReplaceRenameError, SystemEntryFilesystem};
use crate::transfer_conflict::first_available_entry_path_blocking;
use crate::{hidden_sibling_path, EntryNameKind, FileError};

use super::super::copy_verification::verify_copied_file;
use super::super::metadata_loss::MetadataKind;
use super::super::transfer_metadata::preserve_transfer_metadata;
use super::super::transfer_object::{TransferSourceKind, TransferSourceObject};
use super::placement::{copy_error, reported_at_final_name, Destination};
use super::{
    copy_symbolic_link_to_target, FileOperationControls, ProgressSender, TransferConflictStrategy,
};

/// 带进阻塞线程里的一整份。
pub(super) struct LeafPlacement {
    pub(super) controls: FileOperationControls,
    pub(super) progress: Option<ProgressSender>,
    pub(super) strategy_engine: Option<Arc<TransferStrategyEngine>>,
    pub(super) conflict_strategy: TransferConflictStrategy,
}

pub(super) enum LeafAttempt {
    Placed {
        target: PathBuf,
        lost: BTreeSet<MetadataKind>,
    },
    /// 源是文件夹，或者要换掉一个文件夹：什么都没动，一步步放。
    NeedsSteps(Destination),
}

impl LeafPlacement {
    pub(super) fn attempt(
        &mut self,
        from: &Path,
        destination: Destination,
        source_object: &TransferSourceObject,
    ) -> Result<LeafAttempt, FileError> {
        if source_object.metadata.is_dir() {
            return Ok(LeafAttempt::NeedsSteps(destination));
        }
        let (target, lost) = match destination {
            Destination::Fresh(to) => self.place_fresh(from, to, source_object)?,
            Destination::Replace(to) => {
                let old = std::fs::symlink_metadata(&to)
                    .map_err(|source| copy_error(from, &to, source))?;
                if old.is_dir() {
                    return Ok(LeafAttempt::NeedsSteps(Destination::Replace(to)));
                }
                self.replace(from, to, source_object)?
            }
            Destination::MergeInto(_) => return Ok(LeafAttempt::NeedsSteps(destination)),
        };
        Ok(LeafAttempt::Placed { target, lost })
    }

    fn place_fresh(
        &mut self,
        from: &Path,
        mut to: PathBuf,
        source_object: &TransferSourceObject,
    ) -> Result<(PathBuf, BTreeSet<MetadataKind>), FileError> {
        if let TransferSourceKind::SymbolicLink { .. } = source_object.kind {
            loop {
                match copy_symbolic_link_to_target(from, &to, source_object) {
                    // 定名之后才有人占了这个名字：「保留两者」换下一个可用的。
                    Err(FileError::Copy { source, .. })
                        if source.kind() == io::ErrorKind::AlreadyExists
                            && self.conflict_strategy == TransferConflictStrategy::KeepBoth =>
                    {
                        to = first_available_entry_path_blocking(&to, EntryNameKind::File)?;
                    }
                    placed => return placed.map(|lost| (to, lost)),
                }
            }
        }
        let (part, lost) = self.write_part(from, &to, source_object)?;
        let published = publish(from, &part, to, self.conflict_strategy);
        Ok((discarding_part_on_failure(&part, published)?, lost))
    }

    /// 换掉一个文件或链接：新内容完整写到旁边，一次 `rename` 原子地盖掉旧的。
    fn replace(
        &mut self,
        from: &Path,
        to: PathBuf,
        source_object: &TransferSourceObject,
    ) -> Result<(PathBuf, BTreeSet<MetadataKind>), FileError> {
        let part = first_available_entry_path_blocking(&part_path(&to), EntryNameKind::File)?;
        let lost = match &source_object.kind {
            TransferSourceKind::RegularFile => self.write_part_at(from, &part, source_object),
            _ => copy_symbolic_link_to_target(from, &part, source_object),
        }
        .map_err(|error| reported_at_final_name(error, &part, &to))?;
        let swapped = std::fs::rename(&part, &to).map_err(|source| copy_error(from, &to, source));
        discarding_part_on_failure(&part, swapped)?;
        Ok((to, lost))
    }

    /// 写到 `.名字.part`（被占用时取下一个可用的 `.part` 名），返回 `.part` 的路径和没能保留的元数据。
    pub(super) fn write_part(
        &mut self,
        from: &Path,
        to: &Path,
        source_object: &TransferSourceObject,
    ) -> Result<(PathBuf, BTreeSet<MetadataKind>), FileError> {
        // 先直接新建「.名字.part」，被占用了才去找下一个空名：先查再建挡不住查完之后才出现的同名文件。
        let mut part = part_path(to);
        loop {
            match self.write_part_at(from, &part, source_object) {
                Err(FileError::Copy { source, .. })
                    if source.kind() == io::ErrorKind::AlreadyExists =>
                {
                    part = first_available_entry_path_blocking(&part, EntryNameKind::File)?;
                }
                Err(error) => return Err(reported_at_final_name(error, &part, to)),
                Ok(lost) => return Ok((part, lost)),
            }
        }
    }

    fn write_part_at(
        &mut self,
        from: &Path,
        part: &Path,
        source_object: &TransferSourceObject,
    ) -> Result<BTreeSet<MetadataKind>, FileError> {
        let metadata = &source_object.metadata;
        let local_engine;
        let engine = match &self.strategy_engine {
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
            controls: &mut self.controls,
            progress: self.progress.as_ref(),
        })?;
        discarding_part_on_failure(part, self.finish_part(from, part, source_object))
    }

    /// 拷完的 `.part`：校验写好的类型、长度，再补元数据。
    fn finish_part(
        &mut self,
        from: &Path,
        part: &Path,
        source_object: &TransferSourceObject,
    ) -> Result<BTreeSet<MetadataKind>, FileError> {
        self.controls.block_until_running()?;
        verify_copied_file(from, part, &source_object.metadata)?;
        let lost = preserve_transfer_metadata(from, part, source_object)?;
        self.controls.block_until_running()?;
        Ok(lost)
    }
}

/// `.part` 改成正式名，绝不覆盖；定名之后有人抢先用了这个名字时，「保留两者」换下一个。
pub(super) fn publish(
    from: &Path,
    part: &Path,
    mut to: PathBuf,
    conflict_strategy: TransferConflictStrategy,
) -> Result<PathBuf, FileError> {
    loop {
        match move_without_replacing(&mut SystemEntryFilesystem, part, &to) {
            Ok(()) => return Ok(to),
            Err(NoReplaceRenameError::TargetExists)
                if conflict_strategy == TransferConflictStrategy::KeepBoth =>
            {
                to = first_available_entry_path_blocking(&to, EntryNameKind::File)?;
            }
            Err(error) => return Err(copy_error(from, &to, error.into_io_error())),
        }
    }
}

/// 这次自己建的 `.part` 没换成正式名就失败、取消了：删掉，不留着占盘。返回原来的错：用户要知道的是复制为什么
/// 没成；删不掉时另记警告。
fn discarding_part_on_failure<T>(part: &Path, step: Result<T, FileError>) -> Result<T, FileError> {
    if step.is_err() {
        remove_unfinished_target(part);
    }
    step
}

/// 「.名字.part」：没写完的文件在目标里的样子。点开头平时看不见（进度由界面的占位行显示）；
/// 显示隐藏文件时仍认得出是哪个文件、没写完。
pub(super) fn part_path(to: &Path) -> PathBuf {
    hidden_sibling_path(to, ".part")
}
