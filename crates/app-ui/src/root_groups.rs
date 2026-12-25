//! 根层分组（按首字母、类型、大小、日期）的分组键和分好的顺序。
//!
//! 分组是纯视图概念，不动条目的顺序：每个条目的分组键按下标记在一份数组里，排行流、格子时按键把
//! 下标分到各组（只是整数搬动）。键整份算一遍要逐个看 10 万个条目的名字、大小，放在后台：读目录时
//! 顺带算好（`PrebuiltDirectoryDiscovery`），文件信息补到了、换了分组方式在后台重算；目录有变化、
//! 整表重排时按编辑平移，只给新来的条目算键。原来每次重排行流都把全部条目分一遍组，10 万项的目录
//! 里每个文件变化要三四十毫秒（2026-12-04 实测）。

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;
use std::time::SystemTime;

use file_core::{DirectoryEntry, FileKind, SortDirection};
use file_operations::IncomingMember;

use crate::config::UiLanguage;
use crate::model::{
    date_group_key, dynamic_size_buckets, kind_category_group_key, name_initial_group_key,
    next_content_revision, size_group_bucket_index, DirectoryEntrySnapshot, EntryEdit,
    FileGroupDescriptor, FileGroupKey, FileGroupingMode,
};
use crate::transfer_placeholders::{PlaceholderPlacement, WaitingItems, WaitingRun};

/// 文件夹不分组，置顶。
const DIRECTORY: u8 = u8::MAX;

/// 算键的依据：分组方式，日期分组另看今天是哪天（过了零点组就变了）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct GroupKeySpec {
    pub(crate) mode: FileGroupingMode,
    pub(crate) day: Option<chrono::NaiveDate>,
}

impl GroupKeySpec {
    pub(crate) fn new(mode: FileGroupingMode, now: SystemTime) -> Self {
        Self {
            mode,
            day: mode
                .reads_timestamps()
                .then(|| crate::formatting::local_date(now)),
        }
    }

    /// 键要读条目的文件信息（大小、时间）：补到信息后要重算。
    pub(crate) fn reads_entry_metadata(self) -> bool {
        matches!(self.mode, FileGroupingMode::Size) || self.mode.reads_timestamps()
    }
}

/// 要按什么算分组键：依据、此刻（日期分组按它分桶）、文件信息版本。读目录时交给后台一起算。
#[derive(Debug, Clone, Copy)]
pub(crate) struct RootGroupsRequest {
    pub(crate) spec: GroupKeySpec,
    pub(crate) now: SystemTime,
    pub(crate) metadata_revision: u64,
}

impl RootGroupsRequest {
    pub(crate) fn compute(&self, entries: &DirectoryEntrySnapshot) -> RootGroupKeys {
        RootGroupKeys::compute(entries, self.spec, self.now, self.metadata_revision)
    }
}

/// 一份根层列表每个条目的分组键（按下标）。
#[derive(Debug, Clone)]
pub(crate) struct RootGroupKeys {
    /// 和哪份条目快照对得上。
    revision: u64,
    spec: GroupKeySpec,
    /// 读文件信息的键是在哪个文件信息版本上算的。
    metadata_revision: u64,
    /// 换一次（重算、跟着编辑改）一个号：排好的行流、格子按它判断要不要重排。
    version: u64,
    now: SystemTime,
    /// 大小分组的桶（算键时按全部文件的大小定，之后新来的文件按它归组）。
    buckets: Vec<(u64, u64)>,
    /// 出现过的键。
    table: Vec<FileGroupKey>,
    /// 每个条目的键在 `table` 里的位置；文件夹是 `DIRECTORY`。
    slots: Vec<u8>,
}

impl RootGroupKeys {
    /// 整份算一遍（后台线程里）。
    pub(crate) fn compute(
        entries: &DirectoryEntrySnapshot,
        spec: GroupKeySpec,
        now: SystemTime,
        metadata_revision: u64,
    ) -> Self {
        let buckets = if spec.mode == FileGroupingMode::Size {
            let mut sizes = entries
                .iter()
                .filter(|entry| entry.kind() != FileKind::Directory)
                .map(DirectoryEntry::size)
                .collect::<Vec<_>>();
            sizes.sort_unstable();
            dynamic_size_buckets(&sizes)
        } else {
            Vec::new()
        };
        let mut keys = Self {
            revision: entries.revision(),
            spec,
            metadata_revision,
            version: next_content_revision(),
            now,
            buckets,
            table: Vec::new(),
            slots: Vec::with_capacity(entries.len()),
        };
        for entry in entries.iter() {
            let slot = keys.slot_of(entry);
            keys.slots.push(slot);
        }
        keys
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    pub(crate) fn version(&self) -> u64 {
        self.version
    }

    /// 对得上 `spec` 和文件信息版本（不读文件信息的键不看版本）。
    pub(crate) fn is_current(&self, spec: GroupKeySpec, metadata_revision: u64) -> bool {
        self.spec == spec
            && (!spec.reads_entry_metadata() || self.metadata_revision == metadata_revision)
    }

    fn slot_of(&mut self, entry: &DirectoryEntry) -> u8 {
        if entry.kind() == FileKind::Directory {
            return DIRECTORY;
        }
        let key = self.key_of_entry(entry);
        self.slot_for_key(key)
    }

    fn slot_for_key(&mut self, key: FileGroupKey) -> u8 {
        match self.table.iter().position(|known| *known == key) {
            Some(slot) => slot as u8,
            None => {
                self.table.push(key);
                (self.table.len() - 1) as u8
            }
        }
    }

    fn key_of_entry(&self, entry: &DirectoryEntry) -> FileGroupKey {
        let name = entry.name().to_str().unwrap_or("");
        match self.spec.mode {
            FileGroupingMode::NameInitial => {
                FileGroupKey::NameInitial(name_initial_group_key(name))
            }
            FileGroupingMode::Kind => FileGroupKey::Kind(kind_category_group_key(name)),
            FileGroupingMode::Size => self.size_key(entry.size()),
            FileGroupingMode::ModifiedTime => {
                FileGroupKey::Date(date_group_key(entry.modified(), self.now))
            }
            FileGroupingMode::CreatedTime => {
                FileGroupKey::Date(date_group_key(entry.created(), self.now))
            }
            FileGroupingMode::AccessedTime => {
                FileGroupKey::Date(date_group_key(entry.accessed(), self.now))
            }
            // 不分组时不会算键。
            FileGroupingMode::None => FileGroupKey::NameInitial('#'),
        }
    }

    /// 传输占位的键：大小未知归最末一组，日期按排队时间。
    fn key_of_placeholder(&self, placeholder: &IncomingMember) -> FileGroupKey {
        let name = placeholder.name().to_str().unwrap_or("");
        match self.spec.mode {
            FileGroupingMode::NameInitial => {
                FileGroupKey::NameInitial(name_initial_group_key(name))
            }
            FileGroupingMode::Kind => FileGroupKey::Kind(kind_category_group_key(name)),
            FileGroupingMode::Size => self.size_key(placeholder.total_bytes.unwrap_or(u64::MAX)),
            FileGroupingMode::ModifiedTime => {
                FileGroupKey::Date(date_group_key(Some(placeholder.enqueued_at), self.now))
            }
            FileGroupingMode::CreatedTime | FileGroupingMode::AccessedTime => {
                FileGroupKey::Date(date_group_key(None, self.now))
            }
            FileGroupingMode::None => FileGroupKey::NameInitial('#'),
        }
    }

    fn size_key(&self, size_bytes: u64) -> FileGroupKey {
        let bucket_index = size_group_bucket_index(&self.buckets, size_bytes);
        // 桶集为空(文件段全部尺寸未知)时按条目自身值自成一组。
        let (min_bytes, max_bytes) = self
            .buckets
            .get(bucket_index)
            .copied()
            .unwrap_or((size_bytes, size_bytes));
        FileGroupKey::Size {
            bucket_index,
            bucket_count: self.buckets.len().max(1),
            min_bytes,
            max_bytes,
        }
    }

    /// 列表编辑之后：留下来的条目的键按段平移，新来的现算（大小分组按原来的桶）。只在键依据的正是
    /// 编辑前那份列表时这样做，否则作废等后台重算。
    pub(crate) fn follow_edit(&mut self, entries: &DirectoryEntrySnapshot, edit: &EntryEdit) {
        let mut slots = vec![DIRECTORY; entries.len()];
        for (old, new, len) in edit.runs.iter() {
            slots[new..new + len].copy_from_slice(&self.slots[old..old + len]);
        }
        for entry in &edit.inserted {
            if let Some(position) = entries.position(entry.path()) {
                slots[position] = self.slot_of(entry);
            }
        }
        self.slots = slots;
        self.revision = edit.new_revision;
        self.version = next_content_revision();
    }

    /// 读目录时列表末尾又来了 `appended` 个：只给它们算键（大小分组按原来的桶）。
    pub(crate) fn follow_append(&mut self, entries: &DirectoryEntrySnapshot, appended: usize) {
        for entry in &entries[entries.len() - appended..] {
            let slot = self.slot_of(entry);
            self.slots.push(slot);
        }
        self.revision = entries.revision();
        self.version = next_content_revision();
    }

    /// 整表重排之后：键跟着条目换位置。
    pub(crate) fn follow_reorder(&mut self, new_revision: u64, new_to_old: &[u32]) {
        self.slots = new_to_old
            .iter()
            .map(|old| self.slots[*old as usize])
            .collect();
        self.revision = new_revision;
        self.version = next_content_revision();
    }

    /// 按键把根层条目和传输占位分组：文件夹（含文件夹占位）置顶，其余按组；组内照原来的顺序，组按
    /// 秩排，降序时组的先后反过来。只搬下标，不看条目。
    pub(crate) fn partition(
        &self,
        placement: &PlaceholderPlacement,
        direction: SortDirection,
        language: UiLanguage,
    ) -> GroupedRoot {
        let mut table = self.table.clone();
        let mut slot_for = |key: FileGroupKey| match table.iter().position(|known| *known == key) {
            Some(slot) => slot,
            None => {
                table.push(key);
                table.len() - 1
            }
        };
        // 各组（文件夹另放）的占位：（插在第几个条目前, 原来的名次）。
        let mut waiting_directories = Vec::new();
        let mut waiting_files: Vec<Vec<(usize, u32)>> = Vec::new();
        for run in &placement.runs {
            for rank in run.ranks.clone() {
                let placeholder = placement.waiting.member(rank);
                let own = match placeholder.is_directory {
                    true => &mut waiting_directories,
                    false => {
                        let slot = slot_for(self.key_of_placeholder(placeholder));
                        if waiting_files.len() <= slot {
                            waiting_files.resize_with(slot + 1, Vec::new);
                        }
                        &mut waiting_files[slot]
                    }
                };
                own.push((run.before_entry, rank as u32));
            }
        }
        waiting_files.resize_with(table.len(), Vec::new);
        let mut group_order = (0..table.len()).collect::<Vec<_>>();
        group_order.sort_by_key(|slot| table[*slot].rank());
        if direction == SortDirection::Descending {
            group_order.reverse();
        }

        // 数每组几个，排出各组在 `order` 里的起点，再按原来的顺序放进去。
        let mut counts = vec![0usize; table.len()];
        let mut directories = 0;
        for slot in &self.slots {
            match *slot {
                DIRECTORY => directories += 1,
                slot => counts[slot as usize] += 1,
            }
        }
        let mut starts = vec![0usize; table.len()];
        let mut next = directories;
        for slot in &group_order {
            starts[*slot] = next;
            next += counts[*slot];
        }
        let mut cursor = starts.clone();
        let mut directory_cursor = 0;
        let mut order = vec![0u32; self.slots.len()];
        let mut positions = vec![0u32; self.slots.len()];
        for (index, slot) in self.slots.iter().enumerate() {
            let position = match *slot {
                DIRECTORY => {
                    directory_cursor += 1;
                    directory_cursor - 1
                }
                slot => {
                    cursor[slot as usize] += 1;
                    cursor[slot as usize] - 1
                }
            };
            order[position] = index as u32;
            positions[index] = position as u32;
        }

        let mut ranks = Vec::with_capacity(placement.waiting.len());
        let mut section_of =
            |members: Range<usize>, key: Option<FileGroupKey>, waiting: Vec<(usize, u32)>| {
                let mut runs: Vec<WaitingRun> = Vec::new();
                for run in waiting.chunk_by(|(left, _), (right, _)| left == right) {
                    let before = run[0].0;
                    let own = &order[members.clone()];
                    let position =
                        members.start + own.partition_point(|index| (*index as usize) < before);
                    let start = ranks.len();
                    ranks.extend(run.iter().map(|(_, rank)| *rank));
                    match runs.last_mut() {
                        Some(last) if last.before_entry == position => last.ranks.end = ranks.len(),
                        _ => runs.push(WaitingRun {
                            before_entry: position,
                            ranks: start..ranks.len(),
                        }),
                    }
                }
                GroupedSection {
                    descriptor: key.map(|key| key.descriptor(language)),
                    members,
                    waiting: runs,
                }
            };
        let mut sections = vec![section_of(0..directories, None, waiting_directories)];
        for slot in group_order {
            sections.push(section_of(
                starts[slot]..starts[slot] + counts[slot],
                Some(table[slot]),
                std::mem::take(&mut waiting_files[slot]),
            ));
        }
        sections.retain(|section| {
            section.descriptor.is_none()
                || !section.members.is_empty()
                || !section.waiting.is_empty()
        });
        GroupedRoot {
            waiting: placement.waiting.reordered(ranks.into_iter()),
            order: order.into(),
            positions: positions.into(),
            sections,
        }
    }
}

/// 分好组的根层：条目按显示顺序的下标（`order`），每个下标在 `order` 里的位置（`positions`），和各段。
#[derive(Debug)]
pub(crate) struct GroupedRoot {
    pub(crate) order: Rc<[u32]>,
    pub(crate) positions: Rc<[u32]>,
    /// 占位也按组排过了。
    pub(crate) waiting: WaitingItems,
    /// 第一段是置顶的文件夹（没有组头），之后每组一段。
    pub(crate) sections: Vec<GroupedSection>,
}

#[derive(Debug)]
pub(crate) struct GroupedSection {
    /// 组头；置顶的文件夹那段没有。
    pub(crate) descriptor: Option<FileGroupDescriptor>,
    /// 这段的条目在 `order` 里的范围。
    pub(crate) members: Range<usize>,
    /// 这段的占位插在 `order` 里哪几个位置前。
    pub(crate) waiting: Vec<WaitingRun>,
}

/// 标签根层列表的分组键，和正在后台算的那份依据。
#[derive(Debug, Default, Clone)]
pub(crate) struct RootGroupsCache {
    keys: RefCell<Option<RootGroupKeys>>,
    computing: Cell<Option<(u64, GroupKeySpec, u64)>>,
}

impl RootGroupsCache {
    /// 对得上 `entries` 这份列表的键（分组方式、文件信息版本可以是旧的：先按旧的分，后台在重算）。
    pub(crate) fn keys_for(
        &self,
        entries: &DirectoryEntrySnapshot,
    ) -> Option<std::cell::Ref<'_, RootGroupKeys>> {
        std::cell::Ref::filter_map(self.keys.borrow(), |keys| {
            keys.as_ref()
                .filter(|keys| keys.revision == entries.revision())
        })
        .ok()
    }

    /// 要不要为这份列表、这种分组在后台重算：没有对得上的，也没在算。记下开始算。
    pub(crate) fn start_compute(
        &self,
        entries: &DirectoryEntrySnapshot,
        spec: GroupKeySpec,
        metadata_revision: u64,
    ) -> bool {
        let current = self.keys.borrow().as_ref().is_some_and(|keys| {
            keys.revision == entries.revision() && keys.is_current(spec, metadata_revision)
        });
        let target = (entries.revision(), spec, metadata_revision);
        if current || self.computing.get() == Some(target) {
            return false;
        }
        self.computing.set(Some(target));
        true
    }

    /// 算好了：比手上的新（同一份列表，或手上的已经对不上列表）就换上。
    pub(crate) fn accept(&self, computed: RootGroupKeys) {
        if self
            .computing
            .get()
            .is_some_and(|(revision, spec, metadata)| {
                (revision, spec, metadata)
                    == (computed.revision, computed.spec, computed.metadata_revision)
            })
        {
            self.computing.set(None);
        }
        *self.keys.borrow_mut() = Some(computed);
    }

    pub(crate) fn follow_edit(&self, entries: &DirectoryEntrySnapshot, edit: &EntryEdit) {
        if let Some(keys) = self
            .keys
            .borrow_mut()
            .as_mut()
            .filter(|keys| keys.revision == edit.old_revision)
        {
            keys.follow_edit(entries, edit);
        }
    }

    pub(crate) fn follow_append(
        &self,
        entries: &DirectoryEntrySnapshot,
        old_revision: u64,
        appended: usize,
    ) {
        if let Some(keys) = self
            .keys
            .borrow_mut()
            .as_mut()
            .filter(|keys| keys.revision == old_revision)
        {
            keys.follow_append(entries, appended);
        }
    }

    pub(crate) fn follow_reorder(&self, old_revision: u64, new_revision: u64, new_to_old: &[u32]) {
        if let Some(keys) = self
            .keys
            .borrow_mut()
            .as_mut()
            .filter(|keys| keys.revision == old_revision)
        {
            keys.follow_reorder(new_revision, new_to_old);
        }
    }
}
