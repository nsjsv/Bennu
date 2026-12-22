//! 图标网格、分栏的一栏排的一项一项：条目，和正在传进来、还没落地的占位（只给人看，不能选；已经有同名条目的不另占
//! 一项，进度叠在那个条目上）。图标网格分组开启、分组键算好了时条目按和列表同一份分好的组排
//! （`RootGroupKeys::partition`）：文件夹置顶，各组一截，组名和索引栏的短名也是那一份的；不然就是条目的顺序。
//! 项和条目的下标在这里互换。

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::FileBrowser;
use crate::model::{BrowserPaneId, DirectoryEntrySnapshot, ListSelection};
use crate::transfer_placeholder_view::root_grouping::RootGrouping;
use crate::transfer_placeholder_view::transfer_sort_in;
use crate::transfer_placeholders::{
    IncomingPlaceholders, PlaceholderPlacement, TransferPlaceholder,
};

pub(crate) struct PlacedItems {
    order: EntryOrder,
    count: usize,
    /// 占位按输入记着的那一份：挂在同名条目上的从这里找。
    placement: Rc<PlaceholderPlacement>,
    /// 自己占一项的占位：（前面有几个条目, 占位），按先后。
    placeholders: Vec<(usize, TransferPlaceholder)>,
    /// 各组（组名、几项），加起来是全部；不分组时是空的。置顶的文件夹那段没有组名。
    groups: Vec<(Option<String>, usize)>,
    /// 索引栏上的各格（第几组、短名）：置顶的文件夹那段没有。
    rail: Vec<(usize, String)>,
}

/// 条目排的先后。
enum EntryOrder {
    /// 第几个就是第几个条目。
    AsListed,
    /// 第几个是第几个条目（`order`），第几个条目排在第几个（`positions`）。
    Grouped {
        order: Rc<[u32]>,
        positions: Rc<[u32]>,
    },
}

/// 一项是什么。
pub(crate) enum PlacedItem<'a> {
    /// 第几个条目，和正在写进它的传输。
    Entry(usize, Option<&'a TransferPlaceholder>),
    Placeholder(&'a TransferPlaceholder),
}

impl PlacedItems {
    fn as_listed(entries: usize, placement: Rc<PlaceholderPlacement>) -> Self {
        let placeholders: Vec<_> = placement
            .standalone()
            .map(|(before, placeholder)| (before, placeholder.clone()))
            .collect();
        Self {
            order: EntryOrder::AsListed,
            count: entries + placeholders.len(),
            placement,
            placeholders,
            groups: Vec::new(),
            rail: Vec::new(),
        }
    }

    pub(crate) fn count(&self) -> usize {
        self.count
    }

    pub(crate) fn get(&self, item: usize) -> PlacedItem<'_> {
        let before = self.placeholders_before_item(item);
        match self.placeholders.get(before) {
            Some((entries, placeholder)) if entries + before == item => {
                PlacedItem::Placeholder(placeholder)
            }
            Some(_) | None => {
                let entry = self.nth_entry(item - before);
                PlacedItem::Entry(entry, self.placement.transfer_onto(entry))
            }
        }
    }

    /// 第 `item` 项是第几个条目：能选、能点开、能拖走的都是条目，占位列表不交上来。
    pub(crate) fn entry(&self, item: usize) -> usize {
        match self.get(item) {
            PlacedItem::Entry(entry, _) => entry,
            PlacedItem::Placeholder(_) => unreachable!("占位只给人看"),
        }
    }

    /// 第 `item` 项是条目时它的路径（`entries` 是排成这样的那份）。
    pub(crate) fn path<'e>(
        &self,
        entries: &'e DirectoryEntrySnapshot,
        item: usize,
    ) -> Option<&'e Path> {
        match self.get(item) {
            PlacedItem::Entry(entry, _) => Some(entries[entry].path()),
            PlacedItem::Placeholder(_) => None,
        }
    }

    /// 第 `entry` 个条目是第几项。
    pub(crate) fn item(&self, entry: usize) -> usize {
        let position = self.order_of(entry);
        position + self.placeholders_before_entry(position)
    }

    /// 不算占位，排在第 `position` 个的是第几个条目。
    pub(crate) fn nth_entry(&self, position: usize) -> usize {
        match &self.order {
            EntryOrder::AsListed => position,
            EntryOrder::Grouped { order, .. } => order[position] as usize,
        }
    }

    /// 不算占位，第 `entry` 个条目排在第几个。
    pub(crate) fn order_of(&self, entry: usize) -> usize {
        match &self.order {
            EntryOrder::AsListed => entry,
            EntryOrder::Grouped { positions, .. } => positions[entry] as usize,
        }
    }

    /// 占位是第几项。
    pub(crate) fn placeholder_items(&self) -> Vec<usize> {
        self.placeholders
            .iter()
            .enumerate()
            .map(|(rank, (entries, _))| entries + rank)
            .collect()
    }

    /// 落到 `target` 的那个占位是第几项。
    pub(crate) fn placeholder_item(&self, target: &Path) -> Option<usize> {
        self.placeholders
            .iter()
            .position(|(_, placeholder)| placeholder.target == target)
            .map(|rank| self.placeholders[rank].0 + rank)
    }

    /// 各组（组名、几项）；置顶的文件夹那段叫 `folders`。
    pub(crate) fn groups(&self, folders: &str) -> Vec<(String, usize)> {
        self.groups
            .iter()
            .map(|(title, count)| (title.as_deref().unwrap_or(folders).to_owned(), *count))
            .collect()
    }

    pub(crate) fn rail(&self) -> &[(usize, String)] {
        &self.rail
    }

    /// 第 `item` 项前面有几个占位。
    fn placeholders_before_item(&self, item: usize) -> usize {
        // 占位是第几项从小到大（前面的条目不减，每个占位自己又占一项），能二分。
        let mut ranks = 0..self.placeholders.len();
        while !ranks.is_empty() {
            let middle = ranks.start + ranks.len() / 2;
            match self.placeholders[middle].0 + middle < item {
                true => ranks.start = middle + 1,
                false => ranks.end = middle,
            }
        }
        ranks.start
    }

    /// 排在第 `position` 个的条目前面有几个占位。
    fn placeholders_before_entry(&self, position: usize) -> usize {
        self.placeholders
            .partition_point(|(entries, _)| *entries <= position)
    }

    /// 选中的条目（几段）换成项的几段；没有占位、不分组时就是它们。
    fn items_of(&self, entries: Vec<Range<usize>>) -> Vec<Range<usize>> {
        let positions = match &self.order {
            EntryOrder::AsListed => entries,
            EntryOrder::Grouped { positions, .. } => renumbered(entries, positions),
        };
        if self.placeholders.is_empty() {
            return positions;
        }
        let mut items = Vec::new();
        for range in positions {
            // 一段中间插着占位：在那里断开。
            let mut start = range.start;
            let mut before = self.placeholders_before_entry(start);
            while let Some((entries, _)) = self
                .placeholders
                .get(before)
                .filter(|(entries, _)| *entries < range.end)
            {
                if start < *entries {
                    items.push(start + before..entries + before);
                }
                start = *entries;
                before += 1;
            }
            items.push(start + before..range.end + before);
        }
        items
    }

    /// 选中的项（几段，不含占位）换成条目的几段；没有占位、不分组时就是它们。
    fn entries_of(&self, items: Vec<Range<usize>>) -> Vec<Range<usize>> {
        let positions = match self.placeholders.is_empty() {
            true => items,
            false => items
                .into_iter()
                .map(|range| {
                    let before = self.placeholders_before_item(range.start);
                    range.start - before..range.end - before
                })
                .collect(),
        };
        match &self.order {
            EntryOrder::AsListed => positions,
            EntryOrder::Grouped { order, .. } => renumbered(positions, order),
        }
    }

    /// 网格、一栏交回的选中（项的几段）换成条目的。
    pub(super) fn choice_in_entries(&self, chosen: ListSelection) -> ListSelection {
        ListSelection {
            ranges: self.entries_of(chosen.ranges),
            anchor: chosen.anchor.map(|item| self.entry(item)),
            cursor: chosen.cursor.map(|item| self.entry(item)),
        }
    }
}

/// `chosen` 里的每个下标换成 `to` 里对应的那个，排好、连着的并成一段。全选十万个时每画一帧都走这里：
/// 打标记扫一遍，不排序。
fn renumbered(chosen: Vec<Range<usize>>, to: &[u32]) -> Vec<Range<usize>> {
    let mut marked = vec![false; to.len()];
    for index in chosen.into_iter().flatten() {
        marked[to[index] as usize] = true;
    }
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for (index, _) in marked.iter().enumerate().filter(|(_, marked)| **marked) {
        match ranges.last_mut() {
            Some(last) if last.end == index => last.end += 1,
            Some(_) | None => ranges.push(index..index + 1),
        }
    }
    ranges
}

impl FileBrowser {
    /// 这个窗格的图标网格怎么排。
    pub(crate) fn grid_items(&self, pane_id: BrowserPaneId) -> Rc<PlacedItems> {
        let pane = self.pane_view(pane_id).expect("画的窗格都是现在有的");
        // 传输只会落进真实的文件夹：回收站、搜索结果里没有占位。
        let placement = match pane.current_directory() {
            Some(directory) => self.placement_in(pane_id, directory, pane.entries),
            None => Rc::default(),
        };
        // 不分组（关着、在搜索里），或者分组键还在后台算：先平铺，算好了状态机让界面重画。
        let grouping = RootGrouping::for_pane_root(self, pane.location);
        let keys = pane.root_groups.keys_for(pane.entries);
        let (Some(grouping), Some(keys)) = (grouping, keys) else {
            return Rc::new(PlacedItems::as_listed(pane.entries.len(), placement));
        };
        let grouped = keys.partition(&placement, grouping.direction, grouping.language);
        let mut groups = Vec::new();
        let mut rail = Vec::new();
        let mut placeholders = Vec::new();
        for section in &grouped.sections {
            let count = section.members.len() + section.placeholders.len();
            placeholders.extend(section.placeholders.iter().map(|(before, placeholder)| {
                (section.members.start + before, placeholder.clone())
            }));
            match &section.descriptor {
                // 没有文件夹时这一段是空的，不占一组。
                None if count == 0 => {}
                None => groups.push((None, count)),
                Some(descriptor) => {
                    rail.push((groups.len(), descriptor.index_label.clone()));
                    groups.push((Some(descriptor.title.clone()), count));
                }
            }
        }
        Rc::new(PlacedItems {
            order: EntryOrder::Grouped {
                order: Rc::clone(&grouped.order),
                positions: Rc::clone(&grouped.positions),
            },
            count: pane.entries.len() + placeholders.len(),
            placement,
            placeholders,
            groups,
            rail,
        })
    }

    /// 分栏里 `directory` 那一栏怎么排；还没读到它时是空的。
    pub(crate) fn column_items(&self, pane_id: BrowserPaneId, directory: &Path) -> PlacedItems {
        match self.column_listing(pane_id, directory) {
            Some(entries) => PlacedItems::as_listed(
                entries.len(),
                self.placement_in(pane_id, directory, entries),
            ),
            None => PlacedItems::as_listed(0, Rc::default()),
        }
    }

    /// 有没有东西正在传进这个文件夹。
    pub(crate) fn has_incoming(&self, directory: &Path) -> bool {
        !IncomingPlaceholders::of(&self.operation_queue, directory).is_empty()
    }

    /// 正在传进 `directory` 的占位落在 `entries` 的哪里。按输入记着：一次粘贴上万个文件时，每描述一次都重算要
    /// 好几毫秒。没有东西传进来的文件夹不记，传完了也不留着。
    fn placement_in(
        &self,
        pane_id: BrowserPaneId,
        directory: &Path,
        entries: &DirectoryEntrySnapshot,
    ) -> Rc<PlaceholderPlacement> {
        let incoming = IncomingPlaceholders::of(&self.operation_queue, directory);
        if incoming.is_empty() {
            return Rc::default();
        }
        let pane = self.pane_view(pane_id).expect("画的窗格都是现在有的");
        let sort = transfer_sort_in(self, pane, directory);
        let mut hasher = DefaultHasher::new();
        (
            entries.revision(),
            incoming.revision(),
            sort,
            // 按大小、时间比位置时读文件信息。
            self.entry_metadata_revision,
        )
            .hash(&mut hasher);
        let fingerprint = hasher.finish();
        let mut placements = self.incoming_placements.borrow_mut();
        placements.retain(|directory, _| self.has_incoming(directory));
        match placements.get(directory) {
            Some((known, placement)) if *known == fingerprint => Rc::clone(placement),
            Some(_) | None => {
                let placement = Rc::new(PlaceholderPlacement::new(
                    entries,
                    &incoming.placeholders(),
                    sort,
                ));
                placements.insert(
                    directory.to_path_buf(),
                    (fingerprint, Rc::clone(&placement)),
                );
                placement
            }
        }
    }

    /// `entries` 排成 `items` 这样时选中了哪几项，按列表认的样子给。
    pub(crate) fn placed_selection(
        &self,
        pane_id: BrowserPaneId,
        entries: &DirectoryEntrySnapshot,
        items: &PlacedItems,
    ) -> ListSelection {
        let tab = self.pane_tab(pane_id);
        let position = |path: Option<&PathBuf>| {
            path.and_then(|path| entries.position(path))
                .map(|entry| items.item(entry))
        };
        ListSelection {
            ranges: items.items_of(tab.selected_paths.ranges_in(entries)),
            anchor: position(tab.selection_anchor.as_ref()),
            cursor: position(tab.selected.as_ref()),
        }
    }
}

/// 各文件夹上次算的占位位置（输入的指纹、位置）。
pub(super) type IncomingPlacements = HashMap<PathBuf, (u64, Rc<PlaceholderPlacement>)>;

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use super::*;

    fn incoming(name: &str) -> TransferPlaceholder {
        TransferPlaceholder {
            name: name.to_owned(),
            target: PathBuf::from("/target").join(name),
            is_directory: false,
            progress: None,
            total_bytes: None,
            enqueued_at: SystemTime::UNIX_EPOCH,
        }
    }

    fn items(order: EntryOrder, entries: usize, placeholders: &[usize]) -> PlacedItems {
        PlacedItems {
            order,
            count: entries + placeholders.len(),
            placement: Rc::default(),
            placeholders: placeholders
                .iter()
                .map(|before| (*before, incoming(&before.to_string())))
                .collect(),
            groups: Vec::new(),
            rail: Vec::new(),
        }
    }

    /// 分组后条目的先后是 2、0、1：选中的项换成条目、条目再换回项，是同一批，连着的连成段。
    #[test]
    fn chosen_items_and_selected_entries_map_through_the_grouped_order() {
        let grouped = EntryOrder::Grouped {
            order: Rc::from([2, 0, 1]),
            positions: Rc::from([1, 2, 0]),
        };
        let items = items(grouped, 3, &[]);
        // 第 0、2 项是条目 2、1，连成一段。
        let entries = items.entries_of(vec![0..1, 2..3]);
        assert_eq!(entries, vec![1..3]);
        assert_eq!(items.items_of(entries), vec![0..1, 2..3]);
        assert_eq!(items.entry(0), 2);
        assert_eq!(items.item(2), 0);
    }

    /// 占位插在最前面、中间（挨着两个）、最后面：条目的下标跳过它们，选中的一段在它们那里断开。
    #[test]
    fn placeholders_take_their_own_items_and_never_count_as_entries() {
        let items = items(EntryOrder::AsListed, 4, &[0, 2, 2, 4]);
        assert_eq!(items.placeholder_items(), [0, 3, 4, 7]);
        let entries: Vec<usize> = (0..items.count())
            .filter_map(|item| match items.get(item) {
                PlacedItem::Entry(entry, _) => Some(entry),
                PlacedItem::Placeholder(_) => None,
            })
            .collect();
        assert_eq!(entries, [0, 1, 2, 3]);
        assert_eq!([1, 2, 5, 6], [0, 1, 2, 3].map(|entry| items.item(entry)));
        let chosen = items.items_of(vec![0..4]);
        assert_eq!(chosen, [1..3, 5..7]);
        assert_eq!(items.entries_of(chosen), [0..2, 2..4]);
        assert_eq!(items.placeholder_item(Path::new("/target/4")), Some(7));
    }
}
