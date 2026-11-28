//! 一次复制、移动的进度：按顶层各项汇总，进度条按文件数走（全是小文件时按字节会一直停在 0），
//! 字节只做文字；占位行只发变了的那几项。

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use file_core::{CopyProgress, TransferSurvey};

use super::QueuedTransferMode;
use crate::{
    CurrentFileProgress, FileOperationProgressUpdate, QueuedTransfer, TransferEntryChange,
    TransferEntrySnapshot, TransferEntrySnapshotState,
};

pub(super) struct TransferProgress {
    items: Vec<ItemProgress>,
    total_items: usize,
    /// 有一项数不出字节时为 `None`：只显示文件数。
    total_bytes: Option<u64>,
    /// `CopyProgress` 只带源文件路径：沿着它往上找到顶层源，就知道是哪一项。
    item_by_source: HashMap<PathBuf, usize>,
    /// 上次发出之后变过的项。
    changed: BTreeSet<usize>,
}

struct ItemProgress {
    /// 这一项算几个文件（数不出来时算 1）。
    files: usize,
    bytes: Option<u64>,
    state: TransferEntrySnapshotState,
    copied_files: usize,
    copied_bytes: u64,
    /// 正在写的文件：源路径 → (已写字节, 总字节)。
    in_flight: HashMap<PathBuf, (u64, u64)>,
    target: PathBuf,
    is_directory: bool,
    /// 这一项要不要占位行：复制的每一项都要；移动的只在真的在复制字节（跨盘）时要，
    /// 同盘改名一闪就完，出占位只会闪一下。
    shows_placeholder: bool,
}

impl TransferProgress {
    /// 复制的每一项一开始就算“变了”：头一批占位（排队中）在清点之前就发出去，
    /// 大文件夹数上好几秒时目标目录里也立刻看得到要来的东西。
    pub(super) fn new(transfers: &[QueuedTransfer], mode: QueuedTransferMode) -> Self {
        let items = transfers
            .iter()
            .map(|transfer| ItemProgress {
                files: 1,
                bytes: None,
                state: TransferEntrySnapshotState::Queued,
                copied_files: 0,
                copied_bytes: 0,
                in_flight: HashMap::new(),
                target: transfer.target.clone(),
                is_directory: std::fs::symlink_metadata(&transfer.source)
                    .is_ok_and(|metadata| metadata.is_dir()),
                shows_placeholder: mode == QueuedTransferMode::Copy,
            })
            .collect::<Vec<_>>();
        Self {
            total_items: items.len(),
            total_bytes: None,
            item_by_source: transfers
                .iter()
                .enumerate()
                .map(|(index, transfer)| (transfer.source.clone(), index))
                .collect(),
            changed: (0..items.len()).collect(),
            items,
        }
    }

    /// 清点完：每项的文件数、字节数成为进度的总数。
    pub(super) fn count(&mut self, survey: &TransferSurvey) {
        for (index, item) in self.items.iter_mut().enumerate() {
            let tally = survey.tally(index);
            item.files = tally.map_or(1, |tally| tally.files);
            item.bytes = tally.map(|tally| tally.bytes);
        }
        self.total_items = self.items.iter().map(|item| item.files).sum();
        self.total_bytes = self
            .items
            .iter()
            .try_fold(0_u64, |total, item| total.checked_add(item.bytes?))
            .filter(|total| *total > 0);
    }

    pub(super) fn start(&mut self, index: usize) {
        self.items[index].state = TransferEntrySnapshotState::Active;
        self.changed.insert(index);
    }

    /// 每一条 `CopyProgress` 都要经过这里（只有发往界面的消息才节流），否则完成计数会丢。
    /// 搬运方对每个文件先发 `0/total`，第一条 `done == total` 即完成（空文件 `0/0` 两者合一）。
    pub(super) fn observe(&mut self, progress: &CopyProgress) {
        let Some(index) = self.item_of(&progress.from) else {
            return;
        };
        let item = &mut self.items[index];
        if item.state == TransferEntrySnapshotState::Completed {
            return;
        }
        item.shows_placeholder = true;
        if progress.bytes_done >= progress.bytes_total {
            if item.in_flight.remove(&progress.from).is_some() || progress.bytes_done == 0 {
                item.copied_files += 1;
                item.copied_bytes = item.copied_bytes.saturating_add(progress.bytes_total);
            }
        } else {
            let slot = item
                .in_flight
                .entry(progress.from.clone())
                .or_insert((0, progress.bytes_total));
            slot.0 = slot.0.max(progress.bytes_done);
        }
        self.changed.insert(index);
    }

    /// 这一项做完了（成功、跳过或出错都算结束）。
    pub(super) fn settle(&mut self, index: usize) {
        let item = &mut self.items[index];
        item.state = TransferEntrySnapshotState::Completed;
        item.in_flight.clear();
        self.changed.insert(index);
    }

    pub(super) fn update(&self) -> FileOperationProgressUpdate {
        let mut completed_items = 0;
        let mut completed_bytes = 0_u64;
        for item in &self.items {
            if item.state == TransferEntrySnapshotState::Completed {
                // 链接、改名这类没有字节事件的在这里补齐。
                completed_items += item.files;
                completed_bytes = completed_bytes.saturating_add(item.bytes.unwrap_or(0));
            } else {
                completed_items += item.copied_files.min(item.files);
                completed_bytes = completed_bytes.saturating_add(item.written_bytes());
            }
        }
        FileOperationProgressUpdate::Transfer {
            completed_items,
            total_items: self.total_items,
            bytes: self
                .total_bytes
                .map(|total_bytes| (completed_bytes.min(total_bytes), total_bytes)),
            current_file: self.current_file(),
        }
    }

    /// 上次之后变过的项的占位快照，取走后清空。
    pub(super) fn take_changes(&mut self) -> Vec<TransferEntryChange> {
        std::mem::take(&mut self.changed)
            .into_iter()
            .filter(|index| self.items[*index].shows_placeholder)
            .map(|index| {
                let item = &self.items[index];
                TransferEntryChange {
                    index,
                    snapshot: TransferEntrySnapshot {
                        target: item.target.clone(),
                        is_directory: item.is_directory,
                        completed_bytes: match item.state {
                            TransferEntrySnapshotState::Queued => None,
                            TransferEntrySnapshotState::Active => Some(item.written_bytes()),
                            TransferEntrySnapshotState::Completed => item.bytes,
                        },
                        total_bytes: item.bytes,
                        state: item.state,
                    },
                }
            })
            .collect()
    }

    fn item_of(&self, path: &Path) -> Option<usize> {
        path.ancestors()
            .find_map(|ancestor| self.item_by_source.get(ancestor).copied())
    }

    /// 并行搬运时取最大的那个：小文件一闪就完，条不会在它们之间乱跳；同样大按路径定序。
    fn current_file(&self) -> Option<CurrentFileProgress> {
        self.items
            .iter()
            .flat_map(|item| item.in_flight.iter())
            .max_by(
                |(left_path, (_, left_total)), (right_path, (_, right_total))| {
                    left_total
                        .cmp(right_total)
                        .then_with(|| right_path.cmp(left_path))
                },
            )
            .map(
                |(path, &(completed_bytes, total_bytes))| CurrentFileProgress {
                    name: path
                        .file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy()
                        .into_owned(),
                    completed_bytes,
                    total_bytes,
                },
            )
    }
}

impl ItemProgress {
    fn written_bytes(&self) -> u64 {
        self.in_flight
            .values()
            .fold(self.copied_bytes, |total, (done, _)| {
                total.saturating_add(*done)
            })
    }
}

#[cfg(test)]
#[path = "progress_tests.rs"]
mod tests;
