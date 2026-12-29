use std::collections::{BTreeSet, HashSet};
use std::ops::{Bound, Range};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use file_core::DirectoryEntry;
use file_operations::{path_after_completed_migrations, CompletedPathMigrations};

use super::{next_content_revision, DirectoryEntrySnapshot, EditRuns, EntryEdit};

/// 标签里选中的项。
///
/// 整段选的（全选、Shift 范围、框选）按"哪份条目快照里第几项"记在位图里：10 万项全选只是置
/// 一千多个字，清空只是丢掉位图，不复制 10 万个路径。单独点选、不在这些快照里的按路径记。
/// 目录有变化时位图跟着编辑平移到新快照（`follow_edit`）；别的原因换了快照时旧快照照样留着回答
/// "选没选"：按路径问，答案不变。
///
/// 改动只走这里的方法：每次改动换一个新版本号（跟着选中走的面板按它判断选中变没变），逐项或
/// 按下标的变化记进流水，由选中派生的统计、大小需求只按流水增量更新。整体换掉、清空、按条件
/// 筛时开一本新流水（派生数据整体重算一次）；流水比选中项还长时也开新的。
#[derive(Debug, Default)]
pub(crate) struct SelectedPaths {
    listings: Vec<ListingSelection>,
    /// 不在任何一份已记快照里的路径。按路径排着：一棵子树的路径挨在一起，拿掉、搬走一棵子树只碰那一段。
    loose: BTreeSet<PathBuf>,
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

    /// 按编辑平移到新快照：留下来的一段段整字搬，不逐位看。
    fn moved(&self, entries: &DirectoryEntrySnapshot, runs: &EditRuns) -> Self {
        let mut bits = vec![0; entries.len().div_ceil(64)];
        for (old, new, len) in runs.iter() {
            copy_bits(&self.bits, old, &mut bits, new, len);
        }
        Self {
            count: bits.iter().map(|word| word.count_ones() as usize).sum(),
            bits: Arc::new(bits),
            entries: entries.clone(),
        }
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

/// 把 `source` 里从 `from` 起的 `len` 位抄到 `target` 里从 `to` 起（目标那段原来是 0）。每次抄到
/// 目标一个字的末尾为止，一个字一个字地走。
fn copy_bits(source: &[u64], from: usize, target: &mut [u64], to: usize, len: usize) {
    let mut done = 0;
    while done < len {
        let at = to + done;
        let take = (len - done).min(64 - at % 64);
        target[at / 64] |= read_bits(source, from + done, take) << (at % 64);
        done += take;
    }
}

/// `source` 里从 `at` 起的 `count` 位（1 到 64 位），放在低位。
fn read_bits(source: &[u64], at: usize, count: usize) -> u64 {
    let (word, shift) = (at / 64, at % 64);
    let low = source.get(word).copied().unwrap_or(0) >> shift;
    let high = match shift {
        0 => 0,
        _ => source.get(word + 1).copied().unwrap_or(0) << (64 - shift),
    };
    let value = low | high;
    match count {
        64 => value,
        _ => value & ((1 << count) - 1),
    }
}

/// 一项或一批变化。
#[derive(Debug, Clone)]
pub(crate) enum SelectionChange {
    Added(PathBuf),
    Removed(PathBuf),
    /// 一份条目快照里按下标加进来的一批。
    AddedIndices {
        entries: DirectoryEntrySnapshot,
        indices: Vec<u32>,
    },
}

/// 一次列表编辑碰到的选中项：没了的、换了条目的（同路径，内容变了）、原来找不到条目现在有了的
/// （按路径记着、条目刚出现）。
#[derive(Debug, Default)]
pub(crate) struct SelectionEditEffect {
    pub(crate) dropped: Vec<DirectoryEntry>,
    pub(crate) swapped: Vec<(DirectoryEntry, DirectoryEntry)>,
    pub(crate) gained: Vec<DirectoryEntry>,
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

    /// 选的是不是同样那几个：都在同几份快照上时整字比，不逐项问。
    pub(crate) fn same_items(&self, other: &Self) -> bool {
        let same_bits = |(one, two): (&ListingSelection, &ListingSelection)| {
            one.entries.revision() == two.entries.revision() && one.bits == two.bits
        };
        let same_places = self.listings.len() == other.listings.len()
            && self.listings.iter().zip(&other.listings).all(same_bits)
            && self.loose == other.loose;
        same_places || self.len == other.len && self.iter().all(|path| other.contains(path))
    }

    /// `entries` 里第 `index` 项选没选：同一份快照上直接看位，否则按路径问。别的目录的列表里不会有
    /// `entries` 里的路径，不找。
    pub(crate) fn contains_entry(&self, entries: &DirectoryEntrySnapshot, index: usize) -> bool {
        match self
            .listings
            .iter()
            .find(|listing| listing.entries.revision() == entries.revision())
        {
            Some(listing) if listing.has(index) => true,
            _ => entries.get(index).is_some_and(|entry| {
                self.loose.contains(entry.path())
                    || self.listings.iter().any(|listing| {
                        listing.entries.may_share_paths_with(entries)
                            && listing.position_of(entry.path()).is_some()
                    })
            }),
        }
    }

    /// `entries` 里选中的那几段（没排、没并）：同一份快照上一个字一个字地扫，整段选的不逐项看；
    /// 别的快照里选的、按路径记的按路径找回来。别的目录的列表里不会有 `entries` 里的路径，不找。
    pub(crate) fn ranges_in(&self, entries: &DirectoryEntrySnapshot) -> Vec<Range<usize>> {
        let mut ranges = Vec::new();
        for listing in &self.listings {
            if listing.entries.revision() == entries.revision() {
                for (word_index, word) in listing.bits.iter().enumerate() {
                    let mut word = *word;
                    while word != 0 {
                        let start = word.trailing_zeros();
                        let run = (word >> start).trailing_ones();
                        let first = word_index * 64 + start as usize;
                        ranges.push(first..first + run as usize);
                        word &= u64::MAX.checked_shl(start + run).unwrap_or(0);
                    }
                }
            } else if !listing.entries.may_share_paths_with(entries) {
                continue;
            } else if entries.len() < listing.count {
                // 从少的那边找：回到选了十万个的文件夹，头一批才列出来一百来个。
                let chosen = |&index: &usize| listing.position_of(entries[index].path()).is_some();
                let chosen = (0..entries.len()).filter(chosen);
                ranges.extend(chosen.map(|index| index..index + 1));
            } else {
                ranges.extend(
                    listing
                        .selected_indices()
                        .filter_map(|index| entries.position(listing.entries[index].path()))
                        .map(|index| index..index + 1),
                );
            }
        }
        ranges.extend(
            self.loose
                .iter()
                .filter_map(|path| entries.position(path))
                .map(|index| index..index + 1),
        );
        ranges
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
        // 按路径记的已经挪进这份位图；只有别的快照里可能也有同一路径时（搜索结果里又展开了它的
        // 目录、同一个目录换过快照）才要防重复。别的目录的列表（原地展开的子目录）不会有，不必逐项
        // 按路径问：10 万项全选连着展开的子目录也只是置位。
        let overlapping: Vec<usize> = (0..self.listings.len())
            .filter(|&other| {
                other != listing && self.listings[other].entries.may_share_paths_with(entries)
            })
            .collect();
        let mut changed = Vec::new();
        for index in indices {
            let held_elsewhere = entries.get(index).is_some_and(|entry| {
                overlapping
                    .iter()
                    .any(|&other| self.listings[other].position_of(entry.path()).is_some())
            });
            if held_elsewhere {
                continue;
            }
            if self.listings[listing].set(index, true) {
                changed.push(index as u32);
            }
        }
        self.len += changed.len();
        self.record_added(entries, changed);
    }

    /// 换成这几份快照里的这几段。本来选的就是它们时什么都不动，版本号照旧：在全选的一个上按右键，跟着选中走的
    /// 不用整个重算。
    pub(crate) fn replace_with(&mut self, chosen: &[(DirectoryEntrySnapshot, Vec<Range<usize>>)]) {
        let mut replacement = Self::default();
        for (entries, ranges) in chosen {
            replacement.select_indices(entries, ranges.iter().cloned().flatten());
        }
        if !self.same_items(&replacement) {
            replacement.open_new_ledger();
            *self = replacement;
        }
    }

    pub(crate) fn clear(&mut self) {
        self.listings.clear();
        self.loose.clear();
        self.len = 0;
        self.open_new_ledger();
    }

    /// 离开 `directory`：直接在它里面选中的收起来带走，这里清空。别处的（就地展开着、跟着收起来的文件夹里）不要：回来时
    /// 看不见的不能选着。选得不多的改按路径记，不为几项留着整份列表；一大片的照旧指着列表，逐个抄路径会卡住界面。
    pub(crate) fn put_away(&mut self, directory: &Path) -> Self {
        const MANY: usize = 2_000;
        let mut left = std::mem::take(self);
        self.open_new_ledger();
        left.listings.retain(|listing| {
            let listed = listing.entries.directory();
            listed.is_none_or(|listed| listed == directory)
        });
        if let Some(whole) = left
            .listings
            .iter()
            .find(|listing| listing.count > MANY && listing.entries.directory().is_some())
        {
            let mut kept = Self {
                len: whole.count,
                listings: vec![whole.clone()],
                ..Self::default()
            };
            kept.open_new_ledger();
            return kept;
        }
        let here = left.iter().filter(|path| path.parent() == Some(directory));
        here.map(Path::to_path_buf).collect()
    }

    /// 选中的指着 `directory` 的哪一份列表。
    pub(crate) fn listing_of(&self, directory: &Path) -> Option<&DirectoryEntrySnapshot> {
        let mut listings = self.listings.iter().map(|listing| &listing.entries);
        listings.find(|entries| entries.directory() == Some(directory))
    }

    /// 整体换成 `paths`。
    pub(crate) fn replace(&mut self, paths: HashSet<PathBuf>) {
        self.listings.clear();
        self.len = paths.len();
        self.loose = paths.into_iter().collect();
        self.open_new_ledger();
    }

    /// 拿掉 `root` 和它下面的选中项（删掉、移走的路径）。只看 `root` 自己、目录在它下面的那几份位图和按
    /// 路径记的那一段；不知道目录的快照（搜索结果）才逐项看。
    pub(crate) fn forget_subtree(&mut self, root: &Path) {
        let before = self.len;
        for listing in &mut self.listings {
            match listing.entries.directory() {
                Some(directory) if directory.starts_with(root) => {
                    listing.count = 0;
                }
                Some(_) => {
                    if let Some(index) = listing.position_of(root) {
                        listing.set(index, false);
                    }
                }
                None => {
                    let under: Vec<usize> = listing
                        .selected_indices()
                        .filter(|index| listing.entries[*index].path().starts_with(root))
                        .collect();
                    for index in under {
                        listing.set(index, false);
                    }
                }
            }
        }
        self.listings.retain(|listing| listing.count > 0);
        for path in self.loose_under(root) {
            self.loose.remove(&path);
        }
        self.recount();
        if self.len != before {
            self.open_new_ledger();
        }
    }

    /// 改名、移动完成后选中项跟着换路径。只看被搬走的源自己、目录在源下面的位图和按路径记的那一段。
    /// 先按原路径收齐再换：一批里 a→b、b→c 时，原来的 a 要到 b，不能接着被搬到 c。
    pub(crate) fn migrate(&mut self, migrations: &CompletedPathMigrations) {
        let mut moved = Vec::new();
        for migration in migrations.iter() {
            let source = migration.source();
            if self.contains(source) {
                moved.push(source.to_path_buf());
            }
            for listing in &self.listings {
                if listing
                    .entries
                    .directory()
                    .is_some_and(|directory| directory.starts_with(source))
                {
                    moved.extend(
                        listing
                            .selected_indices()
                            .map(|index| listing.entries[index].path().to_path_buf()),
                    );
                }
            }
            moved.extend(
                self.loose_under(source)
                    .into_iter()
                    .filter(|path| path != source),
            );
        }
        if moved.is_empty() {
            return;
        }
        moved.sort_unstable();
        moved.dedup();
        let targets = moved
            .iter()
            .map(|path| path_after_completed_migrations(path, migrations))
            .collect::<Vec<_>>();
        for path in &moved {
            self.remove(path);
        }
        self.extend(targets);
    }

    /// 按路径记的、在 `root` 下面（含它自己）的那一段。
    fn loose_under(&self, root: &Path) -> Vec<PathBuf> {
        self.loose
            .range::<Path, _>((Bound::Included(root), Bound::Unbounded))
            .take_while(|path| path.starts_with(root))
            .cloned()
            .collect()
    }

    fn recount(&mut self) {
        self.len = self.loose.len()
            + self
                .listings
                .iter()
                .map(|listing| listing.count)
                .sum::<usize>();
    }

    pub(crate) fn retain(&mut self, keep: impl FnMut(&Path) -> bool) {
        self.retain_listed(|_| false, keep);
    }

    /// 列表编辑之后：指着编辑前那份快照的位图平移到新快照 `entries`。被同路径新条目换掉的（内容变了）
    /// 仍然选着；真没了的从选中里去掉。按路径记的选中项也一样看。返回选中项碰到了什么，由选中派生的
    /// 统计只加减这几项。开销和选中项数、变化数有关，和列表长短无关。
    pub(crate) fn follow_edit(
        &mut self,
        entries: &DirectoryEntrySnapshot,
        edit: &EntryEdit,
    ) -> SelectionEditEffect {
        let mut effect = SelectionEditEffect::default();
        if let Some(listing) = self
            .listings
            .iter_mut()
            .find(|listing| listing.entries.revision() == edit.old_revision)
        {
            let mut moved = listing.moved(entries, &edit.runs);
            for old in &edit.removed {
                let selected = listing
                    .entries
                    .position(old.path())
                    .is_some_and(|old_position| listing.has(old_position));
                if !selected {
                    continue;
                }
                match entries.position(old.path()) {
                    Some(new_position) => {
                        moved.set(new_position, true);
                        effect
                            .swapped
                            .push((old.clone(), entries[new_position].clone()));
                    }
                    None => effect.dropped.push(old.clone()),
                }
            }
            *listing = moved;
        }
        if !self.loose.is_empty() {
            for old in &edit.removed {
                if !self.loose.contains(old.path()) {
                    continue;
                }
                match entries.find(old.path()) {
                    Some(new) => effect.swapped.push((old.clone(), new.clone())),
                    None => {
                        self.loose.remove(old.path());
                        effect.dropped.push(old.clone());
                    }
                }
            }
            for new in &edit.inserted {
                let replaced = effect
                    .swapped
                    .iter()
                    .any(|(_, swapped)| swapped.path() == new.path());
                if !replaced && self.loose.contains(new.path()) {
                    effect.gained.push(new.clone());
                }
            }
        }
        self.listings.retain(|listing| listing.count > 0);
        if !effect.dropped.is_empty() {
            self.len -= effect.dropped.len();
            self.open_new_ledger();
        }
        effect
    }

    /// 列表只是换了顺序（整表重排）：指着旧那份的位图按新旧位置平移到新快照，选中的还是那些。
    pub(crate) fn follow_reorder(
        &mut self,
        old_revision: u64,
        entries: &DirectoryEntrySnapshot,
        new_to_old: &[u32],
    ) {
        let Some(listing) = self
            .listings
            .iter_mut()
            .find(|listing| listing.entries.revision() == old_revision)
        else {
            return;
        };
        let mut moved = ListingSelection::new(entries);
        for (new_position, old_position) in new_to_old.iter().enumerate() {
            if listing.has(*old_position as usize) {
                moved.set(new_position, true);
            }
        }
        *listing = moved;
    }

    /// `directory` 整个重读成了 `entries`：选中都换到新列表上，没了的去掉。`replacement` 是后台算好的
    /// 原来那份怎么对应到新列表，指着那份的位图按段平移；别的指着这个目录旧列表的（读的过程中显示的
    /// 半截列表）和按路径记的才逐个找，它们通常很少。
    pub(crate) fn follow_replacement(
        &mut self,
        directory: &Path,
        entries: &DirectoryEntrySnapshot,
        replacement: Option<&EntryEdit>,
    ) {
        let before = self.len;
        // 整份换掉的，没有「同一路径换了条目」要记：只平移位图，不看新来的那些（可能有十万个）。
        if let Some(edit) = replacement {
            let mut listings = self.listings.iter_mut();
            if let Some(listing) =
                listings.find(|listing| listing.entries.revision() == edit.old_revision)
            {
                *listing = listing.moved(entries, &edit.runs);
            }
            self.listings.retain(|listing| listing.count > 0);
        }
        let stale = |listing: &ListingSelection| {
            listing.entries.directory() == Some(directory)
                && listing.entries.revision() != entries.revision()
        };
        let mut kept = Vec::new();
        for listing in self.listings.iter().filter(|listing| stale(listing)) {
            kept.extend(
                listing
                    .selected_indices()
                    .filter_map(|index| entries.position(listing.entries[index].path())),
            );
        }
        self.listings.retain(|listing| !stale(listing));
        let loose_here = self
            .loose_under(directory)
            .into_iter()
            .filter(|path| path.parent() == Some(directory));
        for path in loose_here {
            self.loose.remove(&path);
            kept.extend(entries.position(&path));
        }
        if !kept.is_empty() {
            let listing = self.listing_for(entries);
            for position in kept {
                self.listings[listing].set(position, true);
            }
        }
        self.recount();
        if self.len != before {
            self.open_new_ledger();
        }
    }

    /// 只筛不在 `shown` 里的选中项；`shown` 里的整份留着。
    pub(crate) fn retain_outside(
        &mut self,
        shown: &DirectoryEntrySnapshot,
        keep: impl FnMut(&Path) -> bool,
    ) {
        let revision = shown.revision();
        self.retain_listed(|listing| listing.entries.revision() == revision, keep);
    }

    /// 拿掉 `directory` 里面选中的，它自己选着的话照旧。
    pub(crate) fn forget_inside(&mut self, directory: &Path) {
        let listed_elsewhere = |listing: &ListingSelection| {
            let listed = listing.entries.directory();
            listed.is_some_and(|listed| !listed.starts_with(directory))
        };
        self.retain_listed(listed_elsewhere, |path| {
            path == directory || !path.starts_with(directory)
        });
    }

    /// 按 `keep` 筛选中项；`kept_whole` 说的那几份位图不看、整份留着。
    fn retain_listed(
        &mut self,
        kept_whole: impl Fn(&ListingSelection) -> bool,
        mut keep: impl FnMut(&Path) -> bool,
    ) {
        let before = self.len;
        for listing in self
            .listings
            .iter_mut()
            .filter(|listing| !kept_whole(listing))
        {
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
        self.recount();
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

    fn record_added(&mut self, entries: &DirectoryEntrySnapshot, indices: Vec<u32>) {
        if indices.is_empty() {
            return;
        }
        let items = indices.len();
        let entries = entries.clone();
        self.record(SelectionChange::AddedIndices { entries, indices }, items);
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
