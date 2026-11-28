//! 正在传入各目录的条目（复制、移动的顶层项），按目标目录分好、每个目录带修订号。
//!
//! 视图每一帧都要问“这个目录有没有传入的、变没变”。原来每问一次都把所有任务的全部顶层项
//! 逐条比一遍父目录、建出占位再整份哈希：复制 1 万个文件时光这一项就占了界面线程一成
//! （2026-11-28 实测）。现在只在执行器报来变化时改一处，问的时候查表、比修订号。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::progress::{TransferEntryChange, TransferEntrySnapshot};

/// 一个目录正在传入的条目。`revision` 只要内容变了就换成没用过的新值，
/// 所以视图拿它当缓存指纹就够了，不必比内容。
#[derive(Debug)]
pub struct IncomingDirectory {
    revision: u64,
    /// 按（任务 id, 第几项）排：先入队的在前，同一任务按项的顺序。
    entries: BTreeMap<(u64, usize), IncomingEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncomingEntry {
    pub snapshot: TransferEntrySnapshot,
    /// 任务入队时刻；占位行在按修改时间排序时用它（≈最新落地）。
    pub enqueued_at: SystemTime,
}

impl IncomingDirectory {
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn entries(&self) -> impl ExactSizeIterator<Item = &IncomingEntry> {
        self.entries.values()
    }
}

#[derive(Debug, Default)]
pub(super) struct IncomingEntries {
    directories: HashMap<PathBuf, IncomingDirectory>,
    /// 每个任务的条目落在哪些目录：任务结束时只动这几个目录。
    directories_by_task: HashMap<u64, HashSet<PathBuf>>,
    last_revision: u64,
}

impl IncomingEntries {
    pub(super) fn in_directory(&self, directory: &Path) -> Option<&IncomingDirectory> {
        self.directories.get(directory)
    }

    pub(super) fn apply(
        &mut self,
        task_id: u64,
        enqueued_at: SystemTime,
        changes: Vec<TransferEntryChange>,
    ) {
        for TransferEntryChange { index, snapshot } in changes {
            let Some(directory) = snapshot.target.parent() else {
                continue;
            };
            // 先查再插：每条变化都按目录建一份 `PathBuf` 当键，一秒十次、一次上万条时就是白分配。
            let task_directories = self.directories_by_task.entry(task_id).or_default();
            if !task_directories.contains(directory) {
                task_directories.insert(directory.to_path_buf());
            }
            let incoming = match self.directories.get_mut(directory) {
                Some(incoming) => incoming,
                None => self
                    .directories
                    .entry(directory.to_path_buf())
                    .or_insert_with(|| IncomingDirectory {
                        revision: 0,
                        entries: BTreeMap::new(),
                    }),
            };
            self.last_revision += 1;
            incoming.revision = self.last_revision;
            incoming.entries.insert(
                (task_id, index),
                IncomingEntry {
                    snapshot,
                    enqueued_at,
                },
            );
        }
    }

    /// 任务结束：它的条目要么已经落地成真实条目，要么不会来了。
    pub(super) fn remove_task(&mut self, task_id: u64) {
        let Some(directories) = self.directories_by_task.remove(&task_id) else {
            return;
        };
        for directory in directories {
            let Some(incoming) = self.directories.get_mut(&directory) else {
                continue;
            };
            incoming
                .entries
                .retain(|(entry_task_id, _), _| *entry_task_id != task_id);
            self.last_revision += 1;
            incoming.revision = self.last_revision;
            if incoming.entries.is_empty() {
                self.directories.remove(&directory);
            }
        }
    }
}
