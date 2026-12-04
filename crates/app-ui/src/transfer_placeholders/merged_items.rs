//! 占位合入条目流。目录可能有几万个条目，占位通常没有或只有几个：只算占位落在哪，条目原样借用，
//! 按下标取的时候再换算。原来每次都把整个目录复制成一份合并流，多栏每帧每栏一份。

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;

use file_core::DirectoryEntry;

use super::{
    compare_placeholder_with_entry, compare_placeholder_with_placeholder, TransferPlaceholder,
    TransferSortOptions,
};
use crate::model::DirectoryEntrySnapshot;

/// 占位落在一个目录的条目流里的哪里。
#[derive(Debug, Default)]
pub(crate) struct PlaceholderPlacement {
    /// 没有同名条目、单独成行的占位，按合并后的顺序。
    inserted: Vec<InsertedPlaceholder>,
    /// 有同名条目的占位不单独成行，挂在那个条目上：(条目下标, 占位)，按下标排好。
    decorations: Vec<(usize, TransferPlaceholder)>,
}

#[derive(Debug)]
struct InsertedPlaceholder {
    /// 插在第几个条目前面（等于条目数时在最后）。
    before_entry: usize,
    /// 合并后在第几行。
    merged_index: usize,
    placeholder: TransferPlaceholder,
}

impl PlaceholderPlacement {
    /// 把占位按排序放进条目流。
    ///
    /// 与真实条目同名的占位不再单独成行——目录复制期间目标目录从创建起就与占位同名并存，独立占位行
    /// 会让整个复制过程出现两行同名；改为挂到真实行上（图标叠加进度环），同名的占位以最后一个为准。
    /// 其余占位来自多个队列任务、彼此无序，先按同一比较器排好，再二分出各自插在哪个条目前：条目
    /// 按同一排序排好，二分与逐个比较的结果相同；同名平局真实条目在前。
    pub(crate) fn new(
        entries: &DirectoryEntrySnapshot,
        placeholders: &[TransferPlaceholder],
        sort: TransferSortOptions,
    ) -> Self {
        if placeholders.is_empty() {
            return Self::default();
        }
        let last_by_target: HashMap<&Path, &TransferPlaceholder> = placeholders
            .iter()
            .map(|placeholder| (placeholder.target.as_path(), placeholder))
            .collect();
        let mut decorations: Vec<(usize, TransferPlaceholder)> = last_by_target
            .into_iter()
            .filter_map(|(target, placeholder)| {
                Some((entries.position(target)?, placeholder.clone()))
            })
            .collect();
        decorations.sort_by_key(|(index, _)| *index);
        let decorated: HashSet<&Path> = decorations
            .iter()
            .map(|(_, placeholder)| placeholder.target.as_path())
            .collect();
        let mut standalone: Vec<&TransferPlaceholder> = placeholders
            .iter()
            .filter(|placeholder| !decorated.contains(placeholder.target.as_path()))
            .collect();
        standalone.sort_by(|left, right| compare_placeholder_with_placeholder(left, right, sort));
        let mut floor = 0;
        let inserted = standalone
            .into_iter()
            .enumerate()
            .map(|(rank, placeholder)| {
                // 从上一个占位的位置往后找：排好的占位不会插到前一个前面。
                floor += entries[floor..].partition_point(|entry| {
                    compare_placeholder_with_entry(placeholder, entry, sort) != Ordering::Less
                });
                InsertedPlaceholder {
                    before_entry: floor,
                    merged_index: floor + rank,
                    placeholder: placeholder.clone(),
                }
            })
            .collect();
        Self {
            inserted,
            decorations,
        }
    }
}

impl PlaceholderPlacement {
    /// 单独成行的占位：（插在第几个条目前, 占位），按合并后的顺序。
    pub(crate) fn standalone(&self) -> impl Iterator<Item = (usize, &TransferPlaceholder)> + '_ {
        self.inserted
            .iter()
            .map(|inserted| (inserted.before_entry, &inserted.placeholder))
    }

    /// 挂在同名条目上的占位：（条目下标, 占位），按下标排好。
    pub(crate) fn decorations(&self) -> &[(usize, TransferPlaceholder)] {
        &self.decorations
    }
}

/// 一个目录的条目合入占位以后的流：按下标取、遍历、由条目下标换算行号。
#[derive(Debug, Clone)]
pub(crate) struct MergedTransferItems<'a> {
    entries: &'a [DirectoryEntry],
    placement: Rc<PlaceholderPlacement>,
}

impl<'a> MergedTransferItems<'a> {
    /// `placement` 必须是由同一份 `entries` 算出来的。
    pub(crate) fn new(entries: &'a [DirectoryEntry], placement: Rc<PlaceholderPlacement>) -> Self {
        Self { entries, placement }
    }

    pub(crate) fn len(&self) -> usize {
        self.entries.len() + self.placement.inserted.len()
    }

    pub(crate) fn get(&self, index: usize) -> Option<MergedTransferItem<'a>> {
        let inserted = &self.placement.inserted;
        match inserted.binary_search_by_key(&index, |inserted| inserted.merged_index) {
            Ok(rank) => Some(MergedTransferItem::Placeholder(
                inserted[rank].placeholder.clone(),
            )),
            Err(placeholders_before) => {
                let entry_index = index - placeholders_before;
                let entry = self.entries.get(entry_index)?;
                let decorations = &self.placement.decorations;
                let transfer = decorations
                    .binary_search_by_key(&entry_index, |(decorated, _)| *decorated)
                    .ok()
                    .map(|position| decorations[position].1.clone());
                Some(MergedTransferItem::Entry {
                    entry,
                    index: entry_index,
                    transfer,
                })
            }
        }
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = MergedTransferItem<'a>> + '_ {
        (0..self.len()).filter_map(|index| self.get(index))
    }

    /// 按块走一遍：连着的、没有挂传输的条目给下标范围，不逐个给。开销和占位、挂着的传输个数有关，
    /// 和条目数无关（行流、格子按段排就靠它）。
    pub(crate) fn chunks(&self) -> Vec<MergedChunk> {
        let placement = &self.placement;
        let mut chunks = Vec::new();
        let mut next = 0;
        let mut inserted = placement.inserted.iter().peekable();
        let mut decorations = placement.decorations.iter().peekable();
        loop {
            let before_placeholder = inserted.peek().map(|inserted| inserted.before_entry);
            let decorated = decorations.peek().map(|(index, _)| *index);
            // 插在第 i 个条目前的占位排在第 i 个条目（可能挂着传输）前面。
            let stop = match (before_placeholder, decorated) {
                (Some(placeholder), Some(decorated)) => placeholder.min(decorated),
                (Some(stop), None) | (None, Some(stop)) => stop,
                (None, None) => break,
            };
            if next < stop {
                chunks.push(MergedChunk::Entries(next..stop));
                next = stop;
            }
            if before_placeholder == Some(stop) {
                let placeholder = inserted.next().expect("peeked");
                chunks.push(MergedChunk::Placeholder(placeholder.placeholder.clone()));
            } else {
                let (index, transfer) = decorations.next().expect("peeked");
                chunks.push(MergedChunk::Decorated {
                    index: *index,
                    transfer: transfer.clone(),
                });
                next = index + 1;
            }
        }
        if next < self.entries.len() {
            chunks.push(MergedChunk::Entries(next..self.entries.len()));
        }
        chunks
    }

    /// 第 `entry_index` 个条目合并后在第几行。
    pub(crate) fn merged_index_of_entry(&self, entry_index: usize) -> usize {
        entry_index
            + self
                .placement
                .inserted
                .partition_point(|inserted| inserted.before_entry <= entry_index)
    }
}

/// 不缓存的调用方：现算一份位置。排好的行流、格子只在输入变了时重排，多栏按栏记住（见
/// `column_merged_items`）。
pub(crate) fn merge_entries_with_placeholders<'a>(
    entries: &'a DirectoryEntrySnapshot,
    placeholders: &[TransferPlaceholder],
    sort: TransferSortOptions,
) -> MergedTransferItems<'a> {
    MergedTransferItems::new(
        entries,
        Rc::new(PlaceholderPlacement::new(entries, placeholders, sort)),
    )
}

/// 合并流里的一块（见 `MergedTransferItems::chunks`）。
#[derive(Debug, Clone)]
pub(crate) enum MergedChunk {
    /// 连着的条目，中间没有单独成行的占位，也都没挂传输。
    Entries(std::ops::Range<usize>),
    /// 挂着同名传输的条目。
    Decorated {
        index: usize,
        transfer: TransferPlaceholder,
    },
    Placeholder(TransferPlaceholder),
}

#[derive(Debug, Clone)]
pub(crate) enum MergedTransferItem<'a> {
    /// 真实条目;`transfer` 为正在写入该条目的同名传输占位,行渲染时在
    /// 图标槽叠加进度环。
    Entry {
        entry: &'a DirectoryEntry,
        /// 在所属目录条目里的下标：分组会打乱顺序，展开锚点、缓存的行流都按它找回条目。
        index: usize,
        transfer: Option<TransferPlaceholder>,
    },
    /// 占位按值携带:条目借用视图数据,占位来自队列派生的临时集合。
    Placeholder(TransferPlaceholder),
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, SystemTime};

    use file_core::{
        sort_entries, DirectoryEntry, EntryMetadata, FileKind, ScanOptions, SortDirection,
        SortField,
    };

    use super::*;

    /// 原来的写法：同名按名字逐个比，其余占位排好后与条目两指针归并。对照用。
    fn reference_labels(
        entries: &[DirectoryEntry],
        placeholders: &[TransferPlaceholder],
        sort: TransferSortOptions,
    ) -> Vec<String> {
        let mut wanted: HashMap<&str, &TransferPlaceholder> = placeholders
            .iter()
            .map(|placeholder| (placeholder.name.as_str(), placeholder))
            .collect();
        let mut matched = HashSet::new();
        let mut decorations = HashMap::new();
        for (index, entry) in entries.iter().enumerate() {
            let name = entry.name().to_str().unwrap();
            if let Some(placeholder) = wanted.remove(name) {
                matched.insert(placeholder.name.as_str());
                decorations.insert(index, placeholder);
            }
        }
        let mut unmatched: Vec<&TransferPlaceholder> = placeholders
            .iter()
            .filter(|placeholder| !matched.contains(placeholder.name.as_str()))
            .collect();
        unmatched.sort_by(|left, right| compare_placeholder_with_placeholder(left, right, sort));
        let mut labels = Vec::new();
        let mut pending = unmatched.into_iter().peekable();
        for (index, entry) in entries.iter().enumerate() {
            while let Some(placeholder) = pending.next_if(|placeholder| {
                compare_placeholder_with_entry(placeholder, entry, sort) == Ordering::Less
            }) {
                labels.push(format!("+{}", placeholder.name));
            }
            labels.push(match decorations.get(&index) {
                Some(placeholder) => format!(
                    "{}~{:?}",
                    entry.name().to_str().unwrap(),
                    placeholder.progress
                ),
                None => entry.name().to_str().unwrap().to_owned(),
            });
        }
        labels.extend(pending.map(|placeholder| format!("+{}", placeholder.name)));
        labels
    }

    fn labels(items: &MergedTransferItems<'_>) -> Vec<String> {
        items
            .iter()
            .map(|item| match item {
                MergedTransferItem::Entry {
                    entry,
                    transfer: Some(placeholder),
                    ..
                } => format!(
                    "{}~{:?}",
                    entry.name().to_str().unwrap(),
                    placeholder.progress
                ),
                MergedTransferItem::Entry { entry, .. } => {
                    entry.name().to_str().unwrap().to_owned()
                }
                MergedTransferItem::Placeholder(placeholder) => format!("+{}", placeholder.name),
            })
            .collect()
    }

    /// 线性同余，够打乱测试数据。
    struct Shuffle(u64);

    impl Shuffle {
        fn next(&mut self, below: u64) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 33) % below
        }
    }

    fn name(shuffle: &mut Shuffle) -> String {
        let stem = ["a", "B", "c10", "c9", "d", "file", "File", "z"][shuffle.next(8) as usize];
        format!("{stem}{}", shuffle.next(6))
    }

    #[test]
    fn placement_matches_the_two_pointer_merge_on_sorted_entries() {
        let directory = Path::new("/target");
        let mut shuffle = Shuffle(7);
        for case in 0..400 {
            let options = ScanOptions {
                include_hidden: false,
                revealed_path: None,
                sort_field: [
                    SortField::Name,
                    SortField::Size,
                    SortField::Kind,
                    SortField::Modified,
                ][shuffle.next(4) as usize],
                sort_direction: if shuffle.next(2) == 0 {
                    SortDirection::Ascending
                } else {
                    SortDirection::Descending
                },
                directories_first: shuffle.next(2) == 0,
            };
            let sort = TransferSortOptions {
                field: options.sort_field,
                direction: options.sort_direction,
                directories_first: options.directories_first,
            };
            let mut names = HashSet::new();
            let mut entries: Vec<DirectoryEntry> = (0..shuffle.next(40))
                .filter_map(|_| {
                    let name = name(&mut shuffle);
                    names.insert(name.clone()).then(|| {
                        DirectoryEntry::new(
                            directory.join(&name),
                            if shuffle.next(3) == 0 {
                                FileKind::Directory
                            } else {
                                FileKind::File
                            },
                            EntryMetadata {
                                len: shuffle.next(5),
                                modified: Some(
                                    SystemTime::UNIX_EPOCH + Duration::from_secs(shuffle.next(5)),
                                ),
                                ..EntryMetadata::default()
                            },
                            false,
                            false,
                            false,
                        )
                    })
                })
                .collect();
            sort_entries(&mut entries, &options);
            let placeholders: Vec<TransferPlaceholder> = (0..shuffle.next(6))
                .map(|_| {
                    let name = name(&mut shuffle);
                    TransferPlaceholder {
                        target: PathBuf::from(directory).join(&name),
                        name,
                        is_directory: shuffle.next(3) == 0,
                        progress: Some(shuffle.next(10) as f32 / 10.0),
                        total_bytes: Some(shuffle.next(5)),
                        enqueued_at: SystemTime::UNIX_EPOCH + Duration::from_secs(shuffle.next(5)),
                    }
                })
                .collect();
            let expected = reference_labels(&entries, &placeholders, sort);
            let snapshot: DirectoryEntrySnapshot = entries.into();
            let merged = merge_entries_with_placeholders(&snapshot, &placeholders, sort);
            assert_eq!(
                labels(&merged),
                expected,
                "case {case}: {sort:?} {placeholders:?}"
            );
            assert_eq!(merged.len(), expected.len());
            for (entry_index, entry) in snapshot.iter().enumerate() {
                let row = merged.merged_index_of_entry(entry_index);
                assert!(
                    matches!(merged.get(row), Some(MergedTransferItem::Entry { entry: found, .. }) if found.path() == entry.path()),
                    "case {case}: entry {entry_index} not at row {row}"
                );
            }
        }
    }
}
