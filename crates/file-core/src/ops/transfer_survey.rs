//! 复制、移动动手之前先数一遍：每项多少个文件、多少字节（进度的总数），再看目标盘放不放得下。
//!
//! 只在内存里数，不留条目清单：10 万个文件的清单曾经占 120 MB 内存、往状态库写 200 MB。
//! 空间只算一定要占新空间的部分：同一个文件系统上的移动（改名）、能克隆的文件系统上同盘复制、
//! 两边都是 btrfs（可能是同一个盘的子卷）、选了「跳过」且目标已在的项都不算；普通文件按目标块大小取整
//! （有空洞、复制时会跳过去的只算写过的），每个目录一块。目标报不出容量（`f_blocks == 0`）不查。没有「仍然复制」，所以只能漏拦不能错拦。

use std::collections::HashMap;
use std::fs::Metadata;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use super::transfer_strategy::{keeps_holes, occupied_bytes};
use crate::{FileError, FileOperationControls, TransferConflictStrategy};

pub(crate) const BTRFS_SUPER_MAGIC: u64 = 0x9123_683e;
pub(crate) const XFS_SUPER_MAGIC: u64 = 0x5846_5342;
pub(crate) const BCACHEFS_SUPER_MAGIC: u64 = 0xca45_1a4e;
/// 目标盘报不出块大小时按它算。
const FALLBACK_BLOCK_SIZE: u64 = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferOperation {
    Copy,
    Move,
}

/// 要做的一项：源、想放到的位置、复制还是移动、撞名怎么办。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferRequest {
    pub source: PathBuf,
    pub target: PathBuf,
    pub operation: TransferOperation,
    pub conflict_strategy: TransferConflictStrategy,
}

/// 一项的工作量：文件数（普通文件和链接；空目录也算 1，进度才有东西可数）和普通文件的字节数。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TransferTally {
    pub files: usize,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpaceShortage {
    pub destination: PathBuf,
    pub required_bytes: u64,
    pub available_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FilesystemFacts {
    pub(crate) device: u64,
    pub(crate) kind: u64,
    pub(crate) block_size: u64,
    pub(crate) available_bytes: Option<u64>,
}

impl FilesystemFacts {
    pub(crate) fn read(path: &Path) -> io::Result<Self> {
        let device = std::fs::metadata(path)?.dev();
        let stats = rustix::fs::statfs(path)?;
        let block_size = (stats.f_frsize as u64).max(1);
        Ok(Self {
            device,
            kind: stats.f_type as u64,
            block_size,
            available_bytes: (stats.f_blocks > 0)
                .then(|| (stats.f_bavail as u64).saturating_mul(block_size)),
        })
    }

    /// 放不下 `required_bytes` 时差多少；查不出还剩多少的算放得下。
    fn shortage(self, destination: PathBuf, required_bytes: u64) -> Option<SpaceShortage> {
        let available_bytes = self.available_bytes?;
        (required_bytes > available_bytes).then_some(SpaceShortage {
            destination,
            required_bytes,
            available_bytes,
        })
    }

    pub(crate) fn clones_copies(self) -> bool {
        matches!(
            self.kind,
            BTRFS_SUPER_MAGIC | XFS_SUPER_MAGIC | BCACHEFS_SUPER_MAGIC
        )
    }
}

/// 数过的各项。`space_shortage` 每次调用都重读目标盘的剩余空间（用户腾出空间后点重试）。
#[derive(Debug, Clone)]
pub struct TransferSurvey {
    /// 数不出来（源读不了）的那项为 `None`：进度显示未知，真正的错误在做这一项时报。
    tallies: Vec<Option<TransferTally>>,
    /// 各个目标目录（所在盘）里一共要占多少新空间。
    demands: HashMap<PathBuf, u64>,
}

impl TransferSurvey {
    /// 逐项数。取消、程序退出时返回对应错误；其余读不了的项只记成“数不出”。
    pub async fn scan(
        requests: &[TransferRequest],
        controls: &FileOperationControls,
        scanned: &AtomicUsize,
    ) -> Result<Self, FileError> {
        let requests = requests.to_vec();
        let controls = controls.clone();
        // 数的过程是一连串同步的 stat：整段放在一个阻塞线程里，不为每次 stat 来回调度。
        let scanned_items = std::sync::Arc::new(AtomicUsize::new(0));
        let counter = scanned_items.clone();
        let survey = tokio::task::spawn_blocking(move || {
            // 盘的情况每块盘、每个目标目录只问一次：上万个文件一起复制时，一个个问比数还慢。
            let mut source_disks: HashMap<u64, Option<FilesystemFacts>> = HashMap::new();
            let mut target_disks: HashMap<&Path, Option<FilesystemFacts>> = HashMap::new();
            let mut tallies = Vec::with_capacity(requests.len());
            let mut demands: HashMap<PathBuf, u64> = HashMap::new();
            for request in &requests {
                let target_directory = request.target.parent().unwrap_or(Path::new("/"));
                let target_facts = *target_disks
                    .entry(target_directory)
                    .or_insert_with(|| FilesystemFacts::read(target_directory).ok());
                let root = std::fs::symlink_metadata(&request.source).ok();
                // 链接不占地方，也不能顺着它去问：它指着的可能在别的盘上，可能不在了。
                let source_facts = match &root {
                    Some(root) if !root.is_symlink() => *source_disks
                        .entry(root.dev())
                        .or_insert_with(|| FilesystemFacts::read(&request.source).ok()),
                    _ => None,
                };
                let footprint = Footprint::between(source_facts, target_facts);
                let tallied = root.ok_or(TallyError::Unreadable).and_then(|root| {
                    tally_tree(&request.source, &root, footprint, &controls, &counter)
                });
                let tally = match tallied {
                    Ok(tally) => Some(tally),
                    Err(TallyError::Stopped(error)) => return Err(error),
                    Err(TallyError::Unreadable) => None,
                };
                let skipped = request.conflict_strategy == TransferConflictStrategy::Skip
                    && std::fs::symlink_metadata(&request.target).is_ok();
                if let (Some((_, allocated)), Some(source), Some(target)) =
                    (tally, source_facts, target_facts)
                {
                    if !skipped {
                        let required = required_bytes(allocated, request.operation, source, target);
                        let demand = demands.entry(target_directory.to_path_buf()).or_default();
                        *demand = demand.saturating_add(required);
                    }
                }
                tallies.push(tally.map(|(tally, _)| tally));
            }
            Ok(Self { tallies, demands })
        });
        // 数的线程每数一项加一；这里只是把它转给调用方的计数（调用方定时读它报“已扫描 N 项”）。
        let mut survey = std::pin::pin!(survey);
        loop {
            tokio::select! {
                finished = &mut survey => {
                    scanned.store(scanned_items.load(Ordering::Relaxed), Ordering::Relaxed);
                    return finished.map_err(|error| FileError::InvalidInput {
                        path: PathBuf::new(),
                        message: format!("transfer survey worker failed: {error}"),
                    })?;
                }
                () = tokio::time::sleep(std::time::Duration::from_millis(50)) => {
                    scanned.store(scanned_items.load(Ordering::Relaxed), Ordering::Relaxed);
                }
            }
        }
    }

    pub fn tally(&self, index: usize) -> Option<TransferTally> {
        self.tallies.get(index).copied().flatten()
    }

    /// 按目标盘合计要占的新空间，与此刻的剩余空间比。放得下（或查不了）时为 `None`。
    pub async fn space_shortage(&self) -> Option<SpaceShortage> {
        let demands = self.demands.clone();
        tokio::task::spawn_blocking(move || {
            let mut by_device: HashMap<u64, (PathBuf, u64, FilesystemFacts)> = HashMap::new();
            for (target_directory, bytes) in demands {
                let Ok(facts) = FilesystemFacts::read(&target_directory) else {
                    continue;
                };
                let slot = by_device
                    .entry(facts.device)
                    .or_insert_with(|| (target_directory, 0, facts));
                slot.1 = slot.1.saturating_add(bytes);
            }
            by_device
                .into_values()
                .find_map(|(destination, required_bytes, facts)| {
                    facts.shortage(destination, required_bytes)
                })
        })
        .await
        .ok()
        .flatten()
    }
}

/// 往 `directory` 里写 `required_bytes` 之前问一声，放不下就是错误。文件夹看不了的不在这里说，写的时候自己会报。
pub(crate) fn refuse_without_space(directory: &Path, required_bytes: u64) -> Result<(), FileError> {
    let facts = FilesystemFacts::read(directory).ok();
    match facts.and_then(|facts| facts.shortage(directory.to_path_buf(), required_bytes)) {
        Some(shortage) => Err(FileError::NotEnoughSpace(shortage)),
        None => Ok(()),
    }
}

enum TallyError {
    Stopped(FileError),
    Unreadable,
}

/// 目标盘上一项占多大地方。
#[derive(Clone, Copy)]
struct Footprint {
    block_size: u64,
    /// 空洞搬过去还空着：只算写过的。
    skips_holes: bool,
}

impl Footprint {
    fn between(source: Option<FilesystemFacts>, target: Option<FilesystemFacts>) -> Self {
        let keeps = |facts: Option<FilesystemFacts>| facts.is_some_and(|it| keeps_holes(it.kind));
        Self {
            block_size: target.map_or(FALLBACK_BLOCK_SIZE, |facts| facts.block_size),
            skips_holes: keeps(source) && keeps(target),
        }
    }

    fn of_file(self, metadata: &Metadata) -> u64 {
        let written = match self.skips_holes {
            true => metadata.len().min(occupied_bytes(metadata)),
            false => metadata.len(),
        };
        written
            .div_ceil(self.block_size)
            .saturating_mul(self.block_size)
    }
}

/// 数一棵树：返回工作量和在目标盘上要占的空间（普通文件取整、每个目录一块、链接不占）。
fn tally_tree(
    root: &Path,
    root_metadata: &Metadata,
    footprint: Footprint,
    controls: &FileOperationControls,
    scanned: &AtomicUsize,
) -> Result<(TransferTally, u64), TallyError> {
    let mut tally = TransferTally::default();
    let mut allocated = 0_u64;
    let mut pending = vec![root.to_path_buf()];
    if !root_metadata.is_dir() {
        if root_metadata.is_file() {
            tally.bytes = root_metadata.len();
            allocated = footprint.of_file(root_metadata);
        }
        tally.files = 1;
        scanned.fetch_add(1, Ordering::Relaxed);
        return Ok((tally, allocated));
    }
    while let Some(directory) = pending.pop() {
        controls.checkpoint_now().map_err(TallyError::Stopped)?;
        allocated = allocated.saturating_add(footprint.block_size);
        let entries = std::fs::read_dir(&directory).map_err(|_| TallyError::Unreadable)?;
        for entry in entries {
            controls.checkpoint_now().map_err(TallyError::Stopped)?;
            let entry = entry.map_err(|_| TallyError::Unreadable)?;
            // DirEntry::metadata 不跟随符号链接。
            let metadata = entry.metadata().map_err(|_| TallyError::Unreadable)?;
            scanned.fetch_add(1, Ordering::Relaxed);
            if metadata.is_dir() {
                pending.push(entry.path());
            } else {
                tally.files += 1;
                if metadata.is_file() {
                    tally.bytes = tally.bytes.saturating_add(metadata.len());
                    allocated = allocated.saturating_add(footprint.of_file(&metadata));
                }
            }
        }
    }
    tally.files = tally.files.max(1);
    Ok((tally, allocated))
}

fn required_bytes(
    allocated: u64,
    operation: TransferOperation,
    source: FilesystemFacts,
    target: FilesystemFacts,
) -> u64 {
    let same_device = source.device == target.device;
    let shares_data = match operation {
        TransferOperation::Move => same_device,
        TransferOperation::Copy => {
            (same_device && target.clones_copies())
                || (source.kind == BTRFS_SUPER_MAGIC && target.kind == BTRFS_SUPER_MAGIC)
        }
    };
    if shares_data {
        0
    } else {
        allocated
    }
}

#[cfg(test)]
#[path = "transfer_survey_tests.rs"]
mod tests;
