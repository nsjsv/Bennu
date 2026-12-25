//! 正在传入各目录的条目（复制、移动的顶层项），按目标目录分好。
//!
//! 视图每一帧都要问「这个目录有没有传入的、多没多」，几万项一起传时进度一秒变十次。所以有哪几项和传到哪了
//! 分开记：排位置只看前一半，它几乎不变；进度等画到那一项时才按目标路径来取。

use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use crate::progress::{TransferEntrySnapshot, TransferEntrySnapshotState};

/// 一个目录正在传入的条目。
#[derive(Debug)]
pub struct IncomingDirectory {
    epoch: u64,
    sizes_revision: u64,
    members: Arc<IncomingMembers>,
    /// 和 `members` 一一对应。
    progress: Vec<IncomingProgress>,
}

/// 有哪几项，按报来的先后。视图排好位置后和队列拿着同一份。
#[derive(Debug, Clone, Default)]
pub struct IncomingMembers {
    list: Vec<IncomingMember>,
    /// 几万项一次报来，每次进度又都按它找：用快的哈希。
    by_target: hashbrown::HashMap<Arc<Path>, u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncomingMember {
    pub target: Arc<Path>,
    pub is_directory: bool,
    /// 数完才知道；数不出来的一直是 `None`。
    pub total_bytes: Option<u64>,
    /// 任务入队时刻；占位行在按修改时间排序时用它（≈最新落地）。
    pub enqueued_at: SystemTime,
    task_id: u64,
}

/// 一项传到哪了。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IncomingProgress {
    /// `None` 是还没开始、不知道多大。
    pub completed_bytes: Option<u64>,
    pub state: TransferEntrySnapshotState,
}

impl IncomingMember {
    /// 最终落地名（含重名序号）。
    pub fn name(&self) -> &OsStr {
        self.target.file_name().expect("落地路径都有名字")
    }
}

impl IncomingMembers {
    pub fn list(&self) -> &[IncomingMember] {
        &self.list
    }

    /// 落到 `target` 的是第几项。
    pub fn position(&self, target: &Path) -> Option<usize> {
        self.by_target.get(target).map(|index| *index as usize)
    }

    fn reserve(&mut self, count: usize) {
        self.list.reserve(count);
        self.by_target.reserve(count);
    }

    fn push(&mut self, member: IncomingMember) {
        self.by_target
            .insert(Arc::clone(&member.target), self.list.len() as u32);
        self.list.push(member);
    }
}

impl IncomingDirectory {
    fn empty(epoch: u64) -> Self {
        Self {
            epoch,
            sizes_revision: epoch,
            members: Arc::default(),
            progress: Vec::new(),
        }
    }

    /// 同一个号里已经报来的各项（除了总大小）不变，只会在后面多出新的。
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// 哪一项的总大小变了就换。
    pub fn sizes_revision(&self) -> u64 {
        self.sizes_revision
    }

    pub fn members(&self) -> &Arc<IncomingMembers> {
        &self.members
    }

    /// 和 [`IncomingMembers::list`] 一一对应。
    pub fn progress(&self) -> &[IncomingProgress] {
        &self.progress
    }

    /// 正在传到 `target` 的那一项和它传到哪了。
    pub fn entry(&self, target: &Path) -> Option<(&IncomingMember, IncomingProgress)> {
        let index = self.members.position(target)?;
        Some((&self.members.list[index], self.progress[index]))
    }

    fn put(
        &mut self,
        member: IncomingMember,
        progress: IncomingProgress,
        next_revision: &mut impl FnMut() -> u64,
    ) {
        let Some(index) = self.members.position(&member.target) else {
            Arc::make_mut(&mut self.members).push(member);
            self.progress.push(progress);
            return;
        };
        self.progress[index] = progress;
        let known = &self.members.list[index];
        if *known == member {
            return;
        }
        let only_resized = *known
            == IncomingMember {
                total_bytes: known.total_bytes,
                ..member.clone()
            };
        match only_resized {
            true => self.sizes_revision = next_revision(),
            false => self.epoch = next_revision(),
        }
        Arc::make_mut(&mut self.members).list[index] = member;
    }

    fn remove_task(&mut self, task_id: u64, next_revision: &mut impl FnMut() -> u64) {
        if self
            .members
            .list
            .iter()
            .all(|member| member.task_id != task_id)
        {
            return;
        }
        let members = std::mem::take(&mut self.members);
        let progress = std::mem::take(&mut self.progress);
        *self = Self::empty(next_revision());
        for (member, progress) in members.list.iter().zip(progress) {
            if member.task_id != task_id {
                self.put(member.clone(), progress, next_revision);
            }
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct IncomingEntries {
    directories: HashMap<PathBuf, IncomingDirectory>,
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
        changes: Vec<TransferEntrySnapshot>,
    ) {
        let Self {
            directories,
            last_revision,
        } = self;
        let mut next_revision = || {
            *last_revision += 1;
            *last_revision
        };
        // 一次粘贴的几万项都落进同一个目录，连着的一起查一次表。
        let mut rest = changes.as_slice();
        while let Some(first) = rest.first() {
            let directory = first.directory();
            let siblings = rest
                .iter()
                .take_while(|change| change.directory() == directory);
            let (changes, others) = rest.split_at(siblings.count());
            rest = others;
            if !directories.contains_key(directory) {
                let incoming = IncomingDirectory::empty(next_revision());
                directories.insert(directory.to_path_buf(), incoming);
            }
            let incoming = directories.get_mut(directory).expect("上面放进去了");
            if incoming.members.list.is_empty() {
                Arc::make_mut(&mut incoming.members).reserve(changes.len());
                incoming.progress.reserve(changes.len());
            }
            for change in changes {
                let member = IncomingMember {
                    target: Arc::clone(&change.target),
                    is_directory: change.is_directory,
                    total_bytes: change.total_bytes,
                    enqueued_at,
                    task_id,
                };
                let progress = IncomingProgress {
                    completed_bytes: change.completed_bytes,
                    state: change.state,
                };
                incoming.put(member, progress, &mut next_revision);
            }
        }
    }

    /// 任务结束：它的条目要么已经落地成真实条目，要么不会来了。
    pub(super) fn remove_task(&mut self, task_id: u64) {
        let Self {
            directories,
            last_revision,
        } = self;
        let mut next_revision = || {
            *last_revision += 1;
            *last_revision
        };
        directories.retain(|_, incoming| {
            incoming.remove_task(task_id, &mut next_revision);
            !incoming.members.list.is_empty()
        });
    }
}
