//! 复制、移动动手前：目标盘放不放得下。
//!
//! 没有「仍然复制」兜底，所以只算一定要占新空间的字节，拿不准的不算——宁可漏拦（照旧在写满时
//! 报错），不能把放得下的拦住。同盘移动只是改名；能克隆的文件系统里复制只共享数据块；两边都是
//! btrfs 时可能是同一个盘的两个子卷（设备号不同，复制照样走克隆），这些都不占新空间。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::recoverable_transfer::{
    FileObjectKind, RecoverableTransferOperation, SourceManifest, TransferCheckpoint,
    TransferJournalRecord,
};
use crate::TransferConflictStrategy;

pub use super::transfer_survey::SpaceShortage;
#[cfg(test)]
use super::transfer_survey::XFS_SUPER_MAGIC;
use super::transfer_survey::{FilesystemFacts, BTRFS_SUPER_MAGIC};

pub(crate) fn required_bytes(
    manifest: &SourceManifest,
    operation: RecoverableTransferOperation,
    source: FilesystemFacts,
    target: FilesystemFacts,
) -> u64 {
    let same_device = source.device == target.device;
    let shares_data = match operation {
        RecoverableTransferOperation::Move => same_device,
        RecoverableTransferOperation::Copy => {
            (same_device && target.clones_copies())
                || (source.kind == BTRFS_SUPER_MAGIC && target.kind == BTRFS_SUPER_MAGIC)
        }
    };
    if shares_data {
        return 0;
    }
    let blocks = |bytes: u64| {
        bytes
            .div_ceil(target.block_size)
            .saturating_mul(target.block_size)
    };
    manifest
        .entries
        .iter()
        .map(|entry| match entry.identity.object_kind {
            FileObjectKind::RegularFile => blocks(entry.identity.size),
            FileObjectKind::Directory => target.block_size,
            FileObjectKind::SymbolicLink => 0,
        })
        .fold(0, u64::saturating_add)
}

/// 按目标文件系统汇总，返回第一个放不下的。读不到某处的信息就不查那一处（真写满时照常报错）。
/// 读盘（`stat`、`statfs`，网络盘上可能慢）放到阻塞线程；清单很大，只把路径交过去。
pub async fn transfer_space_shortage(records: &[TransferJournalRecord]) -> Option<SpaceShortage> {
    // 重启后接着做的任务里，开了头的记录已经写进去一部分，剩多少说不准，不算。
    let pending: Vec<(&TransferJournalRecord, &SourceManifest, &Path)> = records
        .iter()
        .filter_map(|record| match (&record.checkpoint, &record.manifest) {
            (TransferCheckpoint::AwaitingManifest, Some(manifest)) => record
                .request
                .requested_target
                .parent()
                .map(|target_directory| (record, manifest, target_directory)),
            _ => None,
        })
        .collect();
    let paths: Vec<PathBuf> = pending
        .iter()
        .flat_map(|(_, manifest, target_directory)| {
            [manifest.root.clone(), target_directory.to_path_buf()]
        })
        .collect();
    let skipped_targets: Vec<PathBuf> = pending
        .iter()
        .filter(|(record, _, _)| record.request.conflict_strategy == TransferConflictStrategy::Skip)
        .map(|(record, _, _)| record.request.requested_target.clone())
        .collect();
    let (facts, existing_targets) = tokio::task::spawn_blocking(move || {
        let mut facts = HashMap::new();
        for path in paths {
            facts
                .entry(path)
                .or_insert_with_key(|path| FilesystemFacts::read(path).ok());
        }
        let existing: Vec<PathBuf> = skipped_targets
            .into_iter()
            .filter(|target| std::fs::symlink_metadata(target).is_ok())
            .collect();
        (facts, existing)
    })
    .await
    .ok()?;

    // 目标设备号 → (目标目录, 目标盘, 要写的字节)
    let mut demand: HashMap<u64, (PathBuf, FilesystemFacts, u64)> = HashMap::new();
    for (record, manifest, target_directory) in pending {
        // 选了「跳过」、目标又已经在了：这一项不写。
        if existing_targets.contains(&record.request.requested_target) {
            continue;
        }
        let (Some(Some(source)), Some(Some(target))) =
            (facts.get(&manifest.root), facts.get(target_directory))
        else {
            continue;
        };
        let bytes = required_bytes(manifest, record.request.operation, *source, *target);
        let slot = demand
            .entry(target.device)
            .or_insert_with(|| (target_directory.to_path_buf(), *target, 0));
        slot.2 = slot.2.saturating_add(bytes);
    }
    demand
        .into_values()
        .find_map(|(destination, target, required_bytes)| {
            let available_bytes = target.available_bytes?;
            (required_bytes > available_bytes).then_some(SpaceShortage {
                destination,
                required_bytes,
                available_bytes,
            })
        })
}

#[cfg(test)]
#[path = "transfer_space_tests.rs"]
mod tests;
