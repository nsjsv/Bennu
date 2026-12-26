//! 一个目录的条目：共享不复制，能按路径直接找到条目。

use std::cmp::Ordering;
use std::fmt;
use std::hash::BuildHasher;
use std::ops::{Deref, Range};
use std::path::{Path, PathBuf};
use std::sync::atomic::{self, AtomicU64};
use std::sync::{mpsc, Arc, LazyLock, OnceLock};

use file_core::{DirectoryEntry, ScanOptions};
use file_operations::{
    completed_migrations_change_path, path_after_completed_migrations, CompletedPathMigrations,
};
use hashbrown::{DefaultHashBuilder, HashTable};

use crate::app::listing_order::ListingOrder;

/// 条目（显示顺序）。克隆只增引用计数；改动走 `make_mut`，还有别的持有者时先复制一份。
///
/// 按路径找条目的索引第一次用到时才建，只存位置（8 万项约 0.5 MB）。`make_mut` 一律换掉它：增删、换序、
/// 原地改路径（重命名迁移）之后索引不会和条目对不上。`apply_edit` 不换：按编辑把位置平移过去。
///
/// 版本号认内容：新建、`make_mut` 换新号，克隆沿用。由它派生的数据（列表行流）靠它判断要不要重算；
/// 不能比 `Arc` 指针，独占时 `make_mut` 原地改，指针不变。
#[derive(Clone, Default)]
pub(crate) struct DirectoryEntrySnapshot {
    entries: Arc<Vec<DirectoryEntry>>,
    positions: Arc<OnceLock<HashTable<u32>>>,
    revision: u64,
    /// 是一个目录的列表时是那个目录（条目都是它的直接子项）；搜索结果这类混合的没有。按目录拿掉
    /// 一整棵子树时靠它判断，不必逐项看。
    directory: Option<Arc<Path>>,
}

/// 内容版本号：全进程一个计数器，不同来源、不同标签的号不会撞上。0 留给空快照。
pub(crate) fn next_content_revision() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, atomic::Ordering::Relaxed)
}

impl DirectoryEntrySnapshot {
    /// 路径对应的条目。
    pub(crate) fn find(&self, path: &Path) -> Option<&DirectoryEntry> {
        self.position(path).map(|position| &self.entries[position])
    }

    /// 路径对应的条目在第几项。
    pub(crate) fn position(&self, path: &Path) -> Option<usize> {
        self.position_by_hash(path_hash(path), path)
    }

    /// 同 [`Self::position`]，`hash` 是早算好的 `path_hash(path)`：同一批路径要在每一版条目里找一遍时用。
    pub(crate) fn position_by_hash(&self, hash: u64, path: &Path) -> Option<usize> {
        let positions = self
            .positions
            .get_or_init(|| index_by_path(&self.entries, DirectoryEntry::path));
        positions
            .find(hash, |&position| {
                self.entries[position as usize].path() == path
            })
            .map(|&position| position as usize)
    }

    /// 现在就建好按路径找的索引（后台线程里调，界面线程用时就是现成的）。
    pub(crate) fn build_path_index(&self) {
        self.positions
            .get_or_init(|| index_by_path(&self.entries, DirectoryEntry::path));
    }

    /// 改条目：还有别的持有者时先复制一份；按路径找的索引作废。
    pub(crate) fn make_mut(&mut self) -> &mut Vec<DirectoryEntry> {
        self.positions = Arc::default();
        self.revision = next_content_revision();
        Arc::make_mut(&mut self.entries)
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    /// 标明这是 `directory` 的列表（读目录时调）。
    pub(crate) fn in_directory(mut self, directory: &Path) -> Self {
        self.directory = Some(Arc::from(directory));
        self
    }

    /// 条目都是它的直接子项的那个目录；不知道（搜索结果等）时没有。
    pub(crate) fn directory(&self) -> Option<&Path> {
        self.directory.as_deref()
    }

    /// 把一批变化合进来：拿掉 `gone` 这些路径，放进 `arrived`（同路径的旧条目先拿掉；各路径只有一个）。新条目先
    /// 互相排好再和列表归并，一起落地的几万个连成几段，不逐个二分；按路径找的索引按编辑平移，不重算哈希。
    /// 列表上什么都没变（要删的本来就不在、也没有要加的）时返回 `None`，快照原样不动。
    ///
    /// 归并要求列表按 `order` 排好；排序还在等文件信息时列表不是最终顺序，插在哪都行，等重排。
    pub(crate) fn apply_edit<'p>(
        &mut self,
        gone: impl IntoIterator<Item = &'p Path>,
        arrived: Vec<DirectoryEntry>,
        order: &ListingOrder,
    ) -> Option<EntryEdit> {
        let gone = gone.into_iter().filter_map(|path| self.position(path));
        let replaced = arrived
            .iter()
            .filter_map(|entry| self.position(entry.path()));
        let mut removed = gone.chain(replaced).collect::<Vec<_>>();
        if removed.is_empty() && arrived.is_empty() {
            return None;
        }
        removed.sort_unstable();
        // 要拿掉的不参加比较：它可能正因为排序的依据变了才要换位置，和左右已经不是排好的了。拿它后面第一个
        // 留下的来比。
        let removed_runs = runs_of(&removed);
        let kept_from = |position: usize| {
            let run = removed_runs.partition_point(|run| run.end <= position);
            let run = removed_runs.get(run).filter(|run| run.start <= position);
            run.map_or(position, |run| run.end)
        };
        let mut before = 0;
        let inserted = order
            .sorted_indices(&arrived)
            .into_iter()
            .map(|index| {
                let entry = arrived[index].clone();
                before = run_end(before..self.entries.len(), |position| {
                    let existing = self.entries.get(kept_from(position));
                    existing
                        .is_some_and(|existing| order.compare(existing, &entry) == Ordering::Less)
                });
                (before, entry)
            })
            .collect::<Vec<_>>();

        let old_len = self.entries.len();
        // 独占时直接挪走条目；还有别的持有者（选中、缓存）时复制句柄。两种都按段整段搬。
        let merged = match Arc::get_mut(&mut self.entries) {
            Some(entries) => merge_runs(
                std::mem::take(entries).into_iter(),
                old_len,
                &removed,
                inserted,
            ),
            None => merge_runs(self.entries.iter().cloned(), old_len, &removed, inserted),
        };
        let edit_runs = EditRuns::of(&merged.kept);

        if let Some(positions) = Arc::make_mut(&mut self.positions).get_mut() {
            // 拿掉的条目按旧位置从小到大收的，和 `removed` 一一对应。
            for (&old_position, gone) in removed.iter().zip(&merged.removed) {
                if let Ok(found) = positions.find_entry(path_hash(gone.path()), |&position| {
                    position as usize == old_position
                }) {
                    found.remove();
                }
            }
            edit_runs.shift_all(positions.iter_mut());
            let entries = &merged.entries;
            for &position in &merged.inserted_positions {
                positions.insert_unique(
                    path_hash(entries[position as usize].path()),
                    position,
                    |&other| path_hash(entries[other as usize].path()),
                );
            }
        }
        let inserted = merged
            .inserted_positions
            .iter()
            .map(|position| merged.entries[*position as usize].clone())
            .collect();
        self.entries = Arc::new(merged.entries);
        let old_revision = self.revision;
        self.revision = next_content_revision();
        Some(EntryEdit {
            old_revision,
            new_revision: self.revision,
            runs: edit_runs,
            removed: merged.removed,
            inserted,
        })
    }

    /// 整个目录重读了，这份换掉 `old`：同一路径的条目从旧位置到新位置怎么对应。条目记录都是新的（文件
    /// 信息要重新补），所以只用来平移选中这类按位置记的状态。在后台读目录时算（逐个按路径找）。
    pub(crate) fn replacing(&self, old: &DirectoryEntrySnapshot) -> EntryEdit {
        let mut runs: Vec<(u32, u32, u32)> = Vec::new();
        let mut removed = Vec::new();
        let mut matched = vec![false; self.len()];
        for (old_position, entry) in old.iter().enumerate() {
            let Some(new_position) = self.position(entry.path()) else {
                removed.push(entry.clone());
                continue;
            };
            matched[new_position] = true;
            let (old_position, new_position) = (old_position as u32, new_position as u32);
            match runs.last_mut() {
                Some((old_start, new_start, len))
                    if *old_start + *len == old_position && *new_start + *len == new_position =>
                {
                    *len += 1;
                }
                _ => runs.push((old_position, new_position, 1)),
            }
        }
        let inserted = self
            .iter()
            .zip(&matched)
            .filter(|(_, matched)| !**matched)
            .map(|(entry, _)| entry.clone())
            .collect();
        EntryEdit {
            old_revision: old.revision,
            new_revision: self.revision,
            runs: EditRuns(runs),
            removed,
            inserted,
        }
    }

    /// 拿掉 `path` 这一项（不在就是 `None`）。
    pub(crate) fn remove_path(&mut self, path: &Path) -> Option<EntryEdit> {
        // 没有要放进来的，按什么排都一样。
        let order = ListingOrder::as_scanned(&ScanOptions::default());
        self.apply_edit([path], Vec::new(), &order)
    }

    /// 改名、移动完成：这份快照（`directory` 的列表）里被搬走的条目原地换成新路径，位置不变，索引换键。
    /// `directory` 自己（或上级）被搬走时整棵树换了地方，全部条目都换。没有要换的返回 `None`。
    pub(crate) fn relocate(
        &mut self,
        directory: &Path,
        migrations: &CompletedPathMigrations,
    ) -> Option<EntryEdit> {
        let moves: Vec<(usize, PathBuf)> =
            if completed_migrations_change_path(directory, migrations) {
                self.entries
                    .iter()
                    .enumerate()
                    .map(|(position, entry)| {
                        (
                            position,
                            path_after_completed_migrations(entry.path(), migrations),
                        )
                    })
                    .collect()
            } else {
                migrations
                    .sources_in(directory)
                    .filter_map(|migration| {
                        let position = self.position(migration.source())?;
                        Some((
                            position,
                            path_after_completed_migrations(migration.source(), migrations),
                        ))
                    })
                    .collect()
            };
        if moves.is_empty() {
            return None;
        }
        if let Some(listed) = &mut self.directory {
            *listed = Arc::from(path_after_completed_migrations(listed, migrations));
        }
        let entries = Arc::make_mut(&mut self.entries);
        // 先按旧路径拿掉索引里的键，换完路径再按新路径放回去（放回时要按位置读条目的路径）。
        let mut index = Arc::make_mut(&mut self.positions).take();
        if let Some(index) = &mut index {
            for (position, _) in &moves {
                if let Ok(found) = index.find_entry(path_hash(entries[*position].path()), |&at| {
                    at as usize == *position
                }) {
                    found.remove();
                }
            }
        }
        for (position, path) in &moves {
            entries[*position].relocate(path.clone());
        }
        if let Some(index) = &mut index {
            for (position, _) in &moves {
                index.insert_unique(
                    path_hash(entries[*position].path()),
                    *position as u32,
                    |&other| path_hash(entries[other as usize].path()),
                );
            }
        }
        self.positions = Arc::new(index.map(OnceLock::from).unwrap_or_default());
        let old_revision = self.revision;
        self.revision = next_content_revision();
        Some(EntryEdit {
            old_revision,
            new_revision: self.revision,
            runs: EditRuns::unmoved(self.entries.len()),
            removed: Vec::new(),
            inserted: Vec::new(),
        })
    }

    /// 和 `other` 会不会有同一路径的条目：两份都是目录的列表时，只有同一个目录的才会。
    pub(crate) fn may_share_paths_with(&self, other: &Self) -> bool {
        match (&self.directory, &other.directory) {
            (Some(mine), Some(theirs)) => mine == theirs,
            (Some(_), None) | (None, Some(_)) | (None, None) => true,
        }
    }

    /// 与 `other` 是不是同一份条目（没有复制过）。
    #[cfg(test)]
    pub(crate) fn shares_entries_with(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.entries, &other.entries)
    }
}

/// 从小到大的位置并成连着的几段。
fn runs_of(positions: &[usize]) -> Vec<Range<usize>> {
    positions
        .chunk_by(|left, right| left + 1 == *right)
        .map(|run| run[0]..run[0] + run.len())
        .collect()
}

/// `range` 里从头连着满足 `holds` 的到第几个为止。倍增着找：比较的次数只跟个数的对数有关。
pub(crate) fn run_end(range: Range<usize>, holds: impl Fn(usize) -> bool) -> usize {
    let (mut start, mut end) = (range.start, range.end);
    let mut step = 1;
    while start < end {
        let probe = (start + step).min(end) - 1;
        if !holds(probe) {
            end = probe;
            break;
        }
        start = probe + 1;
        step *= 2;
    }
    while start < end {
        let middle = start + (end - start) / 2;
        match holds(middle) {
            true => start = middle + 1,
            false => end = middle,
        }
    }
    start
}

/// 只在本进程内用，种子随机即可，建索引和查找用同一个。
static PATH_HASHER: LazyLock<DefaultHashBuilder> = LazyLock::new(DefaultHashBuilder::default);

pub(crate) fn path_hash(path: &Path) -> u64 {
    PATH_HASHER.hash_one(path)
}

/// 按路径找是第几项；路径用 [`path_hash`] 找。
pub(crate) fn index_by_path<T>(items: &[T], path: impl Fn(&T) -> &Path) -> HashTable<u32> {
    let hash = |item: &T| path_hash(path(item));
    let mut positions = HashTable::with_capacity(items.len());
    for (position, item) in items.iter().enumerate() {
        positions.insert_unique(hash(item), position as u32, |&other| {
            hash(&items[other as usize])
        });
    }
    positions
}

/// 列表到这么长，最后一份没了时交给后台线程释放。
const RELEASE_IN_BACKGROUND_FROM: usize = 4096;

/// 最后一份大列表放到后台线程释放：10 万个条目逐个释放要二十毫秒以上，重读目录、换目录时这占了
/// 界面线程那一下的九成（2026-12-04 采样）。还有别的持有者时只是少一个引用，照常就地放下。
impl Drop for DirectoryEntrySnapshot {
    fn drop(&mut self) {
        if self.entries.len() < RELEASE_IN_BACKGROUND_FROM {
            return;
        }
        if let Some(entries) = Arc::get_mut(&mut self.entries) {
            release_in_background(std::mem::take(entries));
        }
    }
}

/// 里面有几万份的东西用完了，在后台放掉。
pub(crate) fn release_in_background(crowd: impl Send + 'static) {
    static RELEASER: LazyLock<Option<mpsc::Sender<Box<dyn Send>>>> = LazyLock::new(|| {
        let (sender, receiver) = mpsc::channel::<Box<dyn Send>>();
        std::thread::Builder::new()
            .name("entry-release".into())
            .spawn(move || receiver.into_iter().for_each(drop))
            .ok()?;
        Some(sender)
    });
    match &*RELEASER {
        Some(sender) => {
            // 线程没了时 send 把它原样还回来，就地放下。
            let _ = sender.send(Box::new(crowd));
        }
        None => drop(crowd),
    }
}

impl Deref for DirectoryEntrySnapshot {
    type Target = Vec<DirectoryEntry>;

    fn deref(&self) -> &Self::Target {
        &self.entries
    }
}

impl From<Vec<DirectoryEntry>> for DirectoryEntrySnapshot {
    fn from(entries: Vec<DirectoryEntry>) -> Self {
        Self {
            entries: Arc::new(entries),
            positions: Arc::default(),
            revision: next_content_revision(),
            directory: None,
        }
    }
}

impl FromIterator<DirectoryEntry> for DirectoryEntrySnapshot {
    fn from_iter<I: IntoIterator<Item = DirectoryEntry>>(entries: I) -> Self {
        entries.into_iter().collect::<Vec<_>>().into()
    }
}

impl<'a> IntoIterator for &'a DirectoryEntrySnapshot {
    type Item = &'a DirectoryEntry;
    type IntoIter = std::slice::Iter<'a, DirectoryEntry>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.iter()
    }
}

impl fmt::Debug for DirectoryEntrySnapshot {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.entries.fmt(formatter)
    }
}

/// 一次编辑把位置怎么变了：派生状态（选中位图）靠它从旧快照平移到新快照。
#[derive(Debug, Clone)]
pub(crate) struct EntryEdit {
    /// 编辑前快照的版本号：只有指着这一份的派生状态能平移。
    pub(crate) old_revision: u64,
    pub(crate) new_revision: u64,
    /// 留下来的条目一段段挪到了哪。
    pub(crate) runs: EditRuns,
    /// 拿掉的条目（含被同路径新条目换掉的旧条目）和放进来的条目：合计这类按条目加总的数据只加减它们。
    pub(crate) removed: Vec<DirectoryEntry>,
    pub(crate) inserted: Vec<DirectoryEntry>,
}

impl EntryEdit {
    /// 旧快照里第 `position` 项在新快照里的位置；拿掉了是 `None`。
    #[cfg(test)]
    pub(crate) fn new_position(&self, position: usize) -> Option<usize> {
        self.runs.new_position(position)
    }
}

/// 留下来的条目：一段段（旧起点, 新起点, 长度），按旧起点排好。段数跟变化数走，不跟条目数走。
#[derive(Debug, Clone)]
pub(crate) struct EditRuns(Vec<(u32, u32, u32)>);

impl EditRuns {
    fn of(runs: &[(u32, u32, u32)]) -> Self {
        Self(runs.to_vec())
    }

    /// 位置都没变（只换了路径）。
    fn unmoved(len: usize) -> Self {
        Self(vec![(0, 0, len as u32)])
    }

    #[cfg(test)]
    fn new_position(&self, position: usize) -> Option<usize> {
        let position = u32::try_from(position).ok()?;
        let found = self
            .0
            .partition_point(|(old_start, _, _)| *old_start <= position);
        let (old_start, new_start, len) = *self.0.get(found.checked_sub(1)?)?;
        let offset = position - old_start;
        (offset < len).then(|| (new_start + offset) as usize)
    }

    /// 一批留下来的条目的位置（不能有拿掉的）原地换成新位置。先摊成一张「原来第几个 → 现在第几个」的表：隔一个拿掉
    /// 一个时有几百段，几万个位置各找一遍自己在哪段，比查表慢几十倍。
    fn shift_all<'a>(&self, positions: impl Iterator<Item = &'a mut u32>) {
        let last = self.0.last();
        let old_len = last.map_or(0, |(old_start, _, len)| old_start + len);
        let mut moved_to = vec![0; old_len as usize];
        for (old_start, new_start, len) in self.iter() {
            let run = &mut moved_to[old_start..old_start + len];
            for (slot, new) in run.iter_mut().zip(new_start as u32..) {
                *slot = new;
            }
        }
        for position in positions {
            *position = moved_to[*position as usize];
        }
    }

    /// 旧列表里第 `before` 个条目前面那条缝，两边留下来的条目在新列表里（`new_len` 个）隔开了哪几个位置：都是新放进来的。
    pub(crate) fn gap(&self, before: usize, new_len: usize) -> Range<usize> {
        let runs = &self.0;
        let next = runs.partition_point(|(old, _, len)| (old + len) as usize <= before);
        match runs.get(next) {
            // 在一段中间：两边照旧挨着。
            Some((old, new, _)) if (*old as usize) < before => {
                let at = *new as usize + before - *old as usize;
                at..at
            }
            following => {
                let start = runs[..next].last().map_or(0, |(_, new, len)| new + len);
                let end = following.map_or(new_len, |(_, new, _)| *new as usize);
                start as usize..end
            }
        }
    }

    /// 一段段（旧起点, 新起点, 长度）。
    pub(crate) fn iter(&self) -> impl Iterator<Item = (usize, usize, usize)> + '_ {
        self.0
            .iter()
            .map(|(old, new, len)| (*old as usize, *new as usize, *len as usize))
    }
}

/// 合并的结果：新数组、留下来的段、拿掉的条目（按旧位置排）、新条目在新数组里的位置（从小到大）。
struct Merged {
    entries: Vec<DirectoryEntry>,
    kept: Vec<(u32, u32, u32)>,
    removed: Vec<DirectoryEntry>,
    inserted_positions: Vec<u32>,
}

/// 按段合并：两个变化点之间的旧条目整段搬，拿掉的跳过，新条目插在各自位置前。`removed` 是旧位置
/// （从小到大），`inserted` 是（插在第几个旧条目前, 新条目），已排好。
fn merge_runs(
    mut old: impl Iterator<Item = DirectoryEntry>,
    old_len: usize,
    removed: &[usize],
    inserted: Vec<(usize, DirectoryEntry)>,
) -> Merged {
    let mut merged = Merged {
        entries: Vec::with_capacity(old_len - removed.len() + inserted.len()),
        kept: Vec::with_capacity(removed.len() + inserted.len() + 1),
        removed: Vec::with_capacity(removed.len()),
        inserted_positions: Vec::with_capacity(inserted.len()),
    };
    let mut next_old = 0;
    let mut removed = removed.iter().copied().peekable();
    let mut inserted = inserted.into_iter().peekable();
    loop {
        let next_removed = removed.peek().copied();
        let next_inserted = inserted.peek().map(|(before, _)| *before);
        match (next_removed, next_inserted) {
            // 插在第 i 个旧条目前的先放，第 i 个旧条目拿不拿掉再说。
            (_, Some(before)) if next_removed.is_none_or(|gone| before <= gone) => {
                copy_until(&mut old, &mut merged, &mut next_old, before);
                let (_, entry) = inserted.next().expect("peeked");
                merged.inserted_positions.push(merged.entries.len() as u32);
                merged.entries.push(entry);
            }
            (Some(gone), _) => {
                copy_until(&mut old, &mut merged, &mut next_old, gone);
                removed.next();
                merged.removed.extend(old.next());
                next_old = gone + 1;
            }
            _ => break,
        }
    }
    copy_until(&mut old, &mut merged, &mut next_old, old_len);
    merged
}

/// 把旧条目从 `next_old` 起整段搬到 `until` 之前，记下这一段挪到了哪。
fn copy_until(
    old: &mut impl Iterator<Item = DirectoryEntry>,
    merged: &mut Merged,
    next_old: &mut usize,
    until: usize,
) {
    if until > *next_old {
        let len = until - *next_old;
        merged
            .kept
            .push((*next_old as u32, merged.entries.len() as u32, len as u32));
        merged.entries.extend(old.by_ref().take(len));
        *next_old = until;
    }
}

#[cfg(test)]
#[path = "entry_snapshot_tests.rs"]
mod tests;
