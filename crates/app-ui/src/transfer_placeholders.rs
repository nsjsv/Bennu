//! 正在传进一个目录、列表里还没有的各项（占位）排在哪里。
//!
//! 占位不是独立状态：有哪几项、传到哪了都在操作队列里（`FileOperationQueue::incoming`），任务结束就没了。这里只记排好的
//! 次序：一次粘贴几万个文件时，每来一批落地的就要重排列表，重排不能把几万个占位再建一遍、排一遍。次序排一次用到传完，
//! 落地了的从里面去掉，其余的和条目成段归并。

use std::cell::{OnceCell, RefCell};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::SystemTime;

use file_core::byte_progress::active_byte_fraction;
use file_core::{compare_names, DirectoryEntry, FileKind, SortDirection, SortField};
use file_operations::{
    FileOperationQueue, IncomingDirectory, IncomingMember, IncomingMembers, IncomingProgress,
    TransferEntrySnapshotState,
};

use crate::model::{path_hash, run_end, DirectoryEntrySnapshot};

/// 占位插入位置使用的排序配置，来自视图当前目录的实际排序
/// （根目录为扫描选项，展开目录为各自的 directory_order_phase）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct TransferSortOptions {
    pub(crate) field: SortField,
    pub(crate) direction: SortDirection,
    pub(crate) directories_first: bool,
}

/// 一项（条目或占位）排在哪由它的这几样定，和 `file_core::compare_entries` 同一个规矩：先看文件夹在不在前，再按字段，
/// 一样的比名字，最后套方向。
struct Standing<'a> {
    is_directory: bool,
    value: StandingValue,
    name: &'a OsStr,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum StandingValue {
    Name,
    KindRank(u8),
    Size(u64),
    Time(Option<SystemTime>),
}

impl<'a> Standing<'a> {
    fn of_entry(entry: &'a DirectoryEntry, field: SortField) -> Self {
        Self {
            is_directory: entry.kind() == FileKind::Directory,
            value: match field {
                SortField::Name => StandingValue::Name,
                SortField::Kind => StandingValue::KindRank(match entry.kind() {
                    FileKind::Directory => 0,
                    FileKind::File => 1,
                    FileKind::Symlink => 2,
                    FileKind::Other => 3,
                }),
                SortField::Size => StandingValue::Size(entry.size()),
                SortField::Modified => StandingValue::Time(entry.modified()),
                SortField::Changed => StandingValue::Time(entry.changed()),
            },
            name: entry.name(),
        }
    }

    /// 占位只分得出文件夹和文件；不知道多大按 0；修改、状态改变都发生在排队之后，都按排队时间算。
    fn of_member(member: &'a IncomingMember, field: SortField) -> Self {
        Self {
            is_directory: member.is_directory,
            value: match field {
                SortField::Name => StandingValue::Name,
                SortField::Kind => StandingValue::KindRank(u8::from(!member.is_directory)),
                SortField::Size => StandingValue::Size(member.total_bytes.unwrap_or(0)),
                SortField::Modified | SortField::Changed => {
                    StandingValue::Time(Some(member.enqueued_at))
                }
            },
            name: member.name(),
        }
    }

    fn compare(&self, other: &Self, sort: TransferSortOptions) -> Ordering {
        if sort.directories_first && self.is_directory != other.is_directory {
            return other.is_directory.cmp(&self.is_directory);
        }
        let ordering =
            (self.value.cmp(&other.value)).then_with(|| compare_names(self.name, other.name));
        match sort.direction {
            SortDirection::Ascending => ordering,
            SortDirection::Descending => ordering.reverse(),
        }
    }
}

/// 图标上那圈进度画多满；还没开始、不知道多大时是空的一圈。
pub(crate) fn ring_fraction(member: &IncomingMember, progress: IncomingProgress) -> f32 {
    match progress.state {
        TransferEntrySnapshotState::Queued => 0.0,
        TransferEntrySnapshotState::Active => progress
            .completed_bytes
            .zip(member.total_bytes)
            .and_then(|(completed, total)| active_byte_fraction(completed, total))
            .unwrap_or(0.0),
        TransferEntrySnapshotState::Completed => 1.0,
    }
}

/// 一些占位按显示的先后；第几个叫它的名次。
#[derive(Debug, Clone, Default)]
pub(crate) struct WaitingItems {
    members: Arc<IncomingMembers>,
    /// 名次 → `members` 里第几项。
    order: Rc<[u32]>,
    /// 反过来：`members` 里第几项 → 名次，不在里面的是 [`NOT_WAITING`]。第一次按路径找时算。
    ranks: OnceCell<Rc<[u32]>>,
}

const NOT_WAITING: u32 = u32::MAX;

impl WaitingItems {
    fn new(members: Arc<IncomingMembers>, order: Rc<[u32]>) -> Self {
        Self {
            members,
            order,
            ranks: OnceCell::new(),
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.order.len()
    }

    pub(crate) fn member(&self, rank: usize) -> &IncomingMember {
        &self.members.list()[self.order[rank] as usize]
    }

    /// 落到 `target` 的那个占位的名次。
    pub(crate) fn rank_of(&self, target: &Path) -> Option<usize> {
        let index = self.members.position(target)?;
        let ranks = self.ranks.get_or_init(|| {
            let mut ranks = vec![NOT_WAITING; self.members.list().len()];
            for (rank, index) in self.order.iter().enumerate() {
                ranks[*index as usize] = rank as u32;
            }
            ranks.into()
        });
        Some(ranks[index])
            .filter(|rank| *rank != NOT_WAITING)
            .map(|rank| rank as usize)
    }

    /// 换个先后：`ranks` 是原来的名次。
    pub(crate) fn reordered(&self, ranks: impl Iterator<Item = u32>) -> Self {
        let order = ranks.map(|rank| self.order[rank as usize]).collect();
        Self::new(Arc::clone(&self.members), order)
    }
}

/// 连着排的几个占位：都插在第 `before_entry` 个条目前面（等于条目数时在最后）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WaitingRun {
    pub(crate) before_entry: usize,
    /// 哪几个名次。
    pub(crate) ranks: Range<usize>,
}

/// 占位落在一个目录的条目流里的哪里。已经有同名条目的不在里面：进度画在那个条目上。
#[derive(Debug, Default)]
pub(crate) struct PlaceholderPlacement {
    pub(crate) waiting: WaitingItems,
    /// 从前到后，名次接着排，前面的条目一段比一段多。
    pub(crate) runs: Vec<WaitingRun>,
}

impl PlaceholderPlacement {
    /// 两边都按 `sort` 排好了：倍增着找各自连着的一段，比较的次数只跟段数有关。同名平局条目在前。
    fn merge(entries: &[DirectoryEntry], waiting: WaitingItems, sort: TransferSortOptions) -> Self {
        let comes_first = |index: u32, entry: &DirectoryEntry| {
            let member = &waiting.members.list()[index as usize];
            let member = Standing::of_member(member, sort.field);
            member.compare(&Standing::of_entry(entry, sort.field), sort) == Ordering::Less
        };
        let mut runs = Vec::new();
        let (mut entry, mut rank) = (0, 0);
        while let Some(&next) = waiting.order.get(rank) {
            entry = run_end(entry..entries.len(), |at| !comes_first(next, &entries[at]));
            let end = match entries.get(entry) {
                Some(entry) => run_end(rank..waiting.len(), |rank| {
                    comes_first(waiting.order[rank], entry)
                }),
                None => waiting.len(),
            };
            runs.push(WaitingRun {
                before_entry: entry,
                ranks: rank..end,
            });
            rank = end;
        }
        Self { waiting, runs }
    }
}

/// 排好的行流拿它判断要不要重排：多了项、少了任务、知道了多大都会变，进度变了不变。
pub(crate) fn incoming_version(incoming: &IncomingDirectory) -> impl std::hash::Hash {
    (
        incoming.epoch(),
        incoming.members().list().len(),
        incoming.sizes_revision(),
    )
}

/// 各目录传进来的东西排好的次序，一个目录按几种排法看着就有几份。
#[derive(Debug, Default)]
pub(crate) struct IncomingOrders(RefCell<HashMap<PathBuf, Vec<IncomingOrder>>>);

#[derive(Debug)]
struct IncomingOrder {
    sort: TransferSortOptions,
    epoch: u64,
    sizes_revision: u64,
    members: Arc<IncomingMembers>,
    /// 按路径在条目里找时用的哈希，和 `members` 一一对应。
    hashes: Vec<u64>,
    /// 列表里还没有的，排好。露过面的就去掉，不再回来：传完又被删掉的不该又冒出来。
    waiting: Rc<[u32]>,
    /// 现在画着的各份条目（版本、文件信息版本）里的位置：分栏每描述一次都来要。
    placements: Vec<((u64, Option<u64>), Weak<PlaceholderPlacement>)>,
}

impl IncomingOrders {
    /// 传进 `directory` 的占位落在 `entries` 的哪里。
    pub(crate) fn placement(
        &self,
        directory: &Path,
        incoming: &IncomingDirectory,
        entries: &DirectoryEntrySnapshot,
        entry_metadata_revision: u64,
        sort: TransferSortOptions,
    ) -> Rc<PlaceholderPlacement> {
        let mut directories = self.0.borrow_mut();
        let orders = directories.entry(directory.to_path_buf()).or_default();
        let known = orders.iter().position(|order| order.sort == sort);
        let index = known.unwrap_or_else(|| {
            orders.push(IncomingOrder::new(incoming, sort));
            orders.len() - 1
        });
        orders[index].placement(incoming, entries, entry_metadata_revision)
    }

    /// 任务结束了：没有东西再传进来的目录，次序不留着。
    pub(crate) fn forget_finished(&self, queue: &FileOperationQueue) {
        for (directory, orders) in self.0.borrow_mut().iter_mut() {
            if queue.incoming(directory).is_none() {
                *orders = Vec::new();
            }
        }
    }

    /// 看着这个目录时有没有东西传进来过：传完了那圈进度还要留着淡掉。
    pub(crate) fn received_into(&self, directory: &Path) -> bool {
        self.0.borrow().contains_key(directory)
    }
}

impl IncomingOrder {
    fn new(incoming: &IncomingDirectory, sort: TransferSortOptions) -> Self {
        Self {
            sort,
            epoch: incoming.epoch(),
            sizes_revision: incoming.sizes_revision(),
            members: Arc::default(),
            hashes: Vec::new(),
            waiting: Rc::from([]),
            placements: Vec::new(),
        }
    }

    fn placement(
        &mut self,
        incoming: &IncomingDirectory,
        entries: &DirectoryEntrySnapshot,
        entry_metadata_revision: u64,
    ) -> Rc<PlaceholderPlacement> {
        self.follow(incoming);
        let reads_metadata = self.sort.field.needs_filesystem_metadata();
        let version = (
            entries.revision(),
            reads_metadata.then_some(entry_metadata_revision),
        );
        self.placements
            .retain(|(_, placed)| placed.strong_count() > 0);
        let placed = self.placements.iter().find(|(known, _)| *known == version);
        if let Some(placed) = placed.and_then(|(_, placed)| placed.upgrade()) {
            return placed;
        }
        self.drop_landed(entries);
        let waiting = WaitingItems::new(Arc::clone(&self.members), Rc::clone(&self.waiting));
        let placed = Rc::new(PlaceholderPlacement::merge(entries, waiting, self.sort));
        self.placements.push((version, Rc::downgrade(&placed)));
        placed
    }

    /// 跟上队列：新报来的排进去；报来时已经传完的不出占位，条目马上就到。
    fn follow(&mut self, incoming: &IncomingDirectory) {
        if self.epoch != incoming.epoch() {
            *self = Self::new(incoming, self.sort);
        }
        let known = self.members.list().len();
        let members = incoming.members().list();
        let resized = self.sizes_revision != incoming.sizes_revision();
        if known == members.len() && !resized {
            return;
        }
        self.sizes_revision = incoming.sizes_revision();
        self.members = Arc::clone(incoming.members());
        self.placements.clear();
        if known == members.len() && self.sort.field != SortField::Size {
            return;
        }
        let added = members[known..].iter();
        self.hashes
            .extend(added.map(|member| path_hash(&member.target)));
        let progress = incoming.progress();
        let started = (known..members.len())
            .filter(|index| progress[*index].state != TransferEntrySnapshotState::Completed)
            .map(|index| index as u32);
        let mut standings: Vec<(Standing<'_>, u32)> = (self.waiting.iter().copied())
            .chain(started)
            .map(|index| {
                let member = &members[index as usize];
                (Standing::of_member(member, self.sort.field), index)
            })
            .collect();
        standings.sort_by(|(left, _), (right, _)| left.compare(right, self.sort));
        self.waiting = standings.into_iter().map(|(_, index)| index).collect();
    }

    fn drop_landed(&mut self, entries: &DirectoryEntrySnapshot) {
        let members = self.members.list();
        let still_waiting: Vec<u32> = (self.waiting.iter().copied())
            .filter(|index| {
                let index = *index as usize;
                let found = entries.position_by_hash(self.hashes[index], &members[index].target);
                found.is_none()
            })
            .collect();
        if still_waiting.len() < self.waiting.len() {
            self.waiting = still_waiting.into();
        }
    }
}

#[cfg(test)]
#[path = "transfer_placeholders/tests.rs"]
mod tests;
#[cfg(test)]
pub(crate) use tests::{announce_copies, waiting_among};
