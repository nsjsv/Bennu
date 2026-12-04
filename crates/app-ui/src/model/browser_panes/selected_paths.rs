use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use file_core::DirectoryEntry;

use super::{next_content_revision, DirectoryEntrySnapshot};

/// 标签里选中的项。
///
/// 整段选的（全选、Shift 范围、框选）按"哪份条目快照里第几项"记在位图里：10 万项全选只是置
/// 一千多个字，清空只是丢掉位图，不复制 10 万个路径。单独点选、不在这些快照里的按路径记。
/// 快照被新的取代（目录有变化）后旧快照照样留着回答"选没选"：按路径问，答案不变。
///
/// 改动只走这里的方法：每次改动换一个新版本号（跟着选中走的面板按它判断选中变没变），逐项或
/// 按下标的变化记进流水，由选中派生的统计、大小需求只按流水增量更新。整体换掉、清空、按条件
/// 筛时开一本新流水（派生数据整体重算一次）；流水比选中项还长时也开新的。
#[derive(Debug, Default)]
pub(crate) struct SelectedPaths {
    listings: Vec<ListingSelection>,
    /// 不在任何一份已记快照里的路径。
    loose: HashSet<PathBuf>,
    len: usize,
    revision: u64,
    /// 这本流水的号：全进程唯一，克隆出来的另开一本。
    ledger: u64,
    changes: Vec<SelectionChange>,
    /// 流水里记了多少项（按下标记的一批算它的项数）。
    ledger_items: usize,
}

/// 一份条目快照里选了哪几项。克隆只增引用计数，改的时候还有别的持有者才复制位图。
#[derive(Debug, Clone)]
struct ListingSelection {
    entries: DirectoryEntrySnapshot,
    bits: Arc<Vec<u64>>,
    count: usize,
}

impl ListingSelection {
    fn new(entries: &DirectoryEntrySnapshot) -> Self {
        Self {
            bits: Arc::new(vec![0; entries.len().div_ceil(64)]),
            entries: entries.clone(),
            count: 0,
        }
    }

    fn has(&self, index: usize) -> bool {
        self.bits
            .get(index / 64)
            .is_some_and(|word| word & (1 << (index % 64)) != 0)
    }

    /// 置位；原来没选时返回 true。
    fn set(&mut self, index: usize, selected: bool) -> bool {
        if index >= self.entries.len() || self.has(index) == selected {
            return false;
        }
        let word = &mut Arc::make_mut(&mut self.bits)[index / 64];
        *word ^= 1 << (index % 64);
        if selected {
            self.count += 1;
        } else {
            self.count -= 1;
        }
        true
    }

    fn position_of(&self, path: &Path) -> Option<usize> {
        self.entries.position(path).filter(|index| self.has(*index))
    }

    fn selected_indices(&self) -> impl Iterator<Item = usize> + '_ {
        self.bits.iter().enumerate().flat_map(|(word_index, word)| {
            let mut word = *word;
            std::iter::from_fn(move || {
                (word != 0).then(|| {
                    let bit = word.trailing_zeros() as usize;
                    word &= word - 1;
                    word_index * 64 + bit
                })
            })
        })
    }
}

/// 一项或一批变化。
#[derive(Debug, Clone)]
pub(crate) enum SelectionChange {
    Added(PathBuf),
    Removed(PathBuf),
    /// 一份条目快照里按下标加进来、拿掉的一批。
    AddedIndices {
        entries: DirectoryEntrySnapshot,
        indices: Vec<u32>,
    },
    RemovedIndices {
        entries: DirectoryEntrySnapshot,
        indices: Vec<u32>,
    },
}

/// 记到哪一笔：派生数据处理完时记下，下次从这里接着看。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct SelectionMark {
    ledger: u64,
    position: usize,
}

/// 选中的一项：整段选的直接给条目（不必再按路径找），单独选的给路径。
#[derive(Debug, Clone, Copy)]
pub(crate) enum SelectedItem<'a> {
    Entry(&'a DirectoryEntry),
    Path(&'a Path),
}

impl<'a> SelectedItem<'a> {
    pub(crate) fn path(self) -> &'a Path {
        match self {
            Self::Entry(entry) => entry.path(),
            Self::Path(path) => path,
        }
    }
}

impl SelectedPaths {
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    pub(crate) fn mark(&self) -> SelectionMark {
        SelectionMark {
            ledger: self.ledger,
            position: self.changes.len(),
        }
    }

    /// `mark` 之后的变化；中间开过新流水时没有（调用方整体重算）。
    pub(crate) fn changes_since(&self, mark: SelectionMark) -> Option<&[SelectionChange]> {
        (mark.ledger == self.ledger)
            .then(|| self.changes.get(mark.position..))
            .flatten()
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub(crate) fn contains(&self, path: &Path) -> bool {
        self.loose.contains(path)
            || self
                .listings
                .iter()
                .any(|listing| listing.position_of(path).is_some())
    }

    /// `entries` 里第 `index` 项选没选：同一份快照上直接看位，否则按路径问。
    pub(crate) fn contains_entry(&self, entries: &DirectoryEntrySnapshot, index: usize) -> bool {
        match self
            .listings
            .iter()
            .find(|listing| listing.entries.revision() == entries.revision())
        {
            Some(listing) if listing.has(index) => true,
            _ => entries
                .get(index)
                .is_some_and(|entry| self.contains(entry.path())),
        }
    }

    pub(crate) fn items(&self) -> impl Iterator<Item = SelectedItem<'_>> + '_ {
        self.listings
            .iter()
            .flat_map(|listing| {
                listing
                    .selected_indices()
                    .map(|index| SelectedItem::Entry(&listing.entries[index]))
            })
            .chain(self.loose.iter().map(|path| SelectedItem::Path(path)))
    }

    /// 整段选的：每份条目快照和其中选了的下标。
    pub(crate) fn listing_indices(
        &self,
    ) -> impl Iterator<Item = (&DirectoryEntrySnapshot, impl Iterator<Item = usize> + '_)> + '_
    {
        self.listings
            .iter()
            .map(|listing| (&listing.entries, listing.selected_indices()))
    }

    /// 按路径记的。
    pub(crate) fn loose_paths(&self) -> impl Iterator<Item = &Path> + '_ {
        self.loose.iter().map(PathBuf::as_path)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &Path> + '_ {
        self.items().map(SelectedItem::path)
    }

    /// 一次性要一整份路径集合时（保存会话、框选开始时记下原来的选中）。
    pub(crate) fn to_path_set(&self) -> HashSet<PathBuf> {
        self.iter().map(Path::to_path_buf).collect()
    }

    pub(crate) fn insert(&mut self, path: PathBuf) -> bool {
        if self.contains(&path) {
            return false;
        }
        match self
            .listings
            .iter_mut()
            .find_map(|listing| Some((listing.entries.position(&path)?, listing)))
        {
            Some((index, listing)) => {
                listing.set(index, true);
            }
            None => {
                self.loose.insert(path.clone());
            }
        }
        self.len += 1;
        self.record(SelectionChange::Added(path), 1);
        true
    }

    pub(crate) fn remove(&mut self, path: &Path) -> bool {
        let mut removed = self.loose.remove(path);
        for listing in &mut self.listings {
            if let Some(index) = listing.position_of(path) {
                removed |= listing.set(index, false);
            }
        }
        if !removed {
            return false;
        }
        self.len -= 1;
        self.record(SelectionChange::Removed(path.to_path_buf()), 1);
        true
    }

    pub(crate) fn extend(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        for path in paths {
            self.insert(path);
        }
    }

    /// 选中 `entries` 里的这些项（按下标）：全选、Shift 范围、框选走这里，不复制路径。
    pub(crate) fn select_indices(
        &mut self,
        entries: &DirectoryEntrySnapshot,
        indices: impl IntoIterator<Item = usize>,
    ) {
        let listing = self.listing_for(entries);
        // 按路径记的已经挪进这份位图；只有别的快照里也有同一路径时（搜索结果里又展开了它的
        // 目录）才要防重复，全选这类只有一份快照的不必逐项按路径问。
        let other_listings = self.listings.len() > 1;
        let mut changed = Vec::new();
        for index in indices {
            if other_listings {
                let held_elsewhere = entries.get(index).is_some_and(|entry| {
                    self.listings.iter().enumerate().any(|(other, held)| {
                        other != listing && held.position_of(entry.path()).is_some()
                    })
                });
                if held_elsewhere {
                    continue;
                }
            }
            if self.listings[listing].set(index, true) {
                changed.push(index as u32);
            }
        }
        self.len += changed.len();
        self.record_indices(entries, changed, true);
    }

    /// 取消选中 `entries` 里的这些项。
    pub(crate) fn deselect_indices(
        &mut self,
        entries: &DirectoryEntrySnapshot,
        indices: impl IntoIterator<Item = usize>,
    ) {
        let mut changed = Vec::new();
        for index in indices {
            let Some(path) = entries.get(index).map(DirectoryEntry::path) else {
                continue;
            };
            let mut removed = self.loose.remove(path);
            for listing in &mut self.listings {
                let position = if listing.entries.revision() == entries.revision() {
                    Some(index)
                } else {
                    listing.position_of(path)
                };
                if let Some(position) = position {
                    removed |= listing.set(position, false);
                }
            }
            if removed {
                changed.push(index as u32);
            }
        }
        self.len -= changed.len();
        self.record_indices(entries, changed, false);
    }

    pub(crate) fn clear(&mut self) {
        self.listings.clear();
        self.loose.clear();
        self.len = 0;
        self.open_new_ledger();
    }

    /// 整体换成 `paths`。
    pub(crate) fn replace(&mut self, paths: HashSet<PathBuf>) {
        self.listings.clear();
        self.len = paths.len();
        self.loose = paths;
        self.open_new_ledger();
    }

    /// 整体换成另一份选中（框选从开始时的选中加框住的项算出来）。
    pub(crate) fn assign(&mut self, other: SelectedPaths) {
        self.listings = other.listings;
        self.loose = other.loose;
        self.len = other.len;
        self.open_new_ledger();
    }

    pub(crate) fn retain(&mut self, mut keep: impl FnMut(&Path) -> bool) {
        let before = self.len;
        for listing in &mut self.listings {
            let dropped: Vec<usize> = listing
                .selected_indices()
                .filter(|index| !keep(listing.entries[*index].path()))
                .collect();
            for index in dropped {
                listing.set(index, false);
            }
        }
        self.listings.retain(|listing| listing.count > 0);
        self.loose.retain(|path| keep(path));
        self.len = self.loose.len()
            + self
                .listings
                .iter()
                .map(|listing| listing.count)
                .sum::<usize>();
        if self.len != before {
            self.open_new_ledger();
        }
    }

    /// `entries` 在 `listings` 里的位置，没有就新建一份；同时把按路径记着、其实在这份快照里的
    /// 项挪进位图（一项只记一处）。
    fn listing_for(&mut self, entries: &DirectoryEntrySnapshot) -> usize {
        if let Some(position) = self
            .listings
            .iter()
            .position(|listing| listing.entries.revision() == entries.revision())
        {
            return position;
        }
        let mut listing = ListingSelection::new(entries);
        self.loose.retain(|path| match entries.position(path) {
            Some(index) => !listing.set(index, true),
            None => true,
        });
        self.listings.push(listing);
        self.listings.len() - 1
    }

    fn record(&mut self, change: SelectionChange, items: usize) {
        self.revision = next_content_revision();
        self.changes.push(change);
        self.ledger_items += items;
        if self.ledger_items > self.len + 64 {
            self.open_new_ledger();
        }
    }

    fn record_indices(&mut self, entries: &DirectoryEntrySnapshot, indices: Vec<u32>, added: bool) {
        if indices.is_empty() {
            return;
        }
        let items = indices.len();
        let entries = entries.clone();
        let change = if added {
            SelectionChange::AddedIndices { entries, indices }
        } else {
            SelectionChange::RemovedIndices { entries, indices }
        };
        self.record(change, items);
    }

    fn open_new_ledger(&mut self) {
        self.revision = next_content_revision();
        self.ledger = self.revision;
        self.changes.clear();
        self.ledger_items = 0;
    }
}

impl Clone for SelectedPaths {
    /// 位图共享，只在改的时候复制；流水另开一本。
    fn clone(&self) -> Self {
        let mut clone = Self {
            listings: self.listings.clone(),
            loose: self.loose.clone(),
            len: self.len,
            ..Self::default()
        };
        clone.open_new_ledger();
        clone
    }
}

impl From<HashSet<PathBuf>> for SelectedPaths {
    fn from(paths: HashSet<PathBuf>) -> Self {
        let mut selected = Self::default();
        selected.replace(paths);
        selected
    }
}

impl FromIterator<PathBuf> for SelectedPaths {
    fn from_iter<I: IntoIterator<Item = PathBuf>>(paths: I) -> Self {
        Self::from(paths.into_iter().collect::<HashSet<_>>())
    }
}

/// 只比选中了哪些路径：版本号、流水、怎么记的都不算。
impl PartialEq<HashSet<PathBuf>> for SelectedPaths {
    fn eq(&self, other: &HashSet<PathBuf>) -> bool {
        self.len == other.len() && other.iter().all(|path| self.contains(path))
    }
}

#[cfg(test)]
#[path = "selected_paths_tests.rs"]
mod tests;
