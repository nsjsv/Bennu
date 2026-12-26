//! 分栏的一栏排的一项一项：条目，和正在传进来、还没落地的占位（只给人看，不能选；已经有同名条目的不另占一项，进度
//! 画在那个条目上）。项和条目的下标在这里互换。

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use file_operations::{IncomingMember, TransferEntrySnapshotState};

use super::FileBrowser;
use crate::model::{BrowserPaneId, DirectoryEntrySnapshot, ListSelection, OperationTargets};
use crate::transfer_placeholder_view::transfer_sort_in;
use crate::transfer_placeholders::{ring_fraction, PlaceholderPlacement, WaitingRun};

pub(crate) struct PlacedItems {
    entries: usize,
    placement: Rc<PlaceholderPlacement>,
}

/// 一项是什么。
pub(crate) enum PlacedItem<'a> {
    /// 第几个条目。
    Entry(usize),
    Placeholder(&'a IncomingMember),
}

/// 条目图标上那圈传输进度。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum TransferRing {
    /// 正在写着，画这么满。
    Writing(f32),
    /// 写完了的，或者同一个文件夹里别的东西传进来过：淡完了的一圈。
    Done,
    /// 看着这个文件夹以来没有东西传进来过。
    Never,
}

/// 这段占位从第几项起：前面的条目和占位各占一项。
fn first_item(run: &WaitingRun) -> usize {
    run.before_entry + run.ranks.start
}

impl PlacedItems {
    pub(crate) fn count(&self) -> usize {
        self.entries + self.placement.waiting.len()
    }

    pub(crate) fn get(&self, item: usize) -> PlacedItem<'_> {
        let runs = &self.placement.runs;
        let Some(run) = runs[..runs.partition_point(|run| first_item(run) <= item)].last() else {
            return PlacedItem::Entry(item);
        };
        let rank = item - run.before_entry;
        match rank < run.ranks.end {
            true => PlacedItem::Placeholder(self.placement.waiting.member(rank)),
            false => PlacedItem::Entry(item - run.ranks.end),
        }
    }

    /// 第 `item` 项是第几个条目：能选、能点开、能拖走的都是条目，占位列表不交上来。
    pub(crate) fn entry(&self, item: usize) -> usize {
        match self.get(item) {
            PlacedItem::Entry(entry) => entry,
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
            PlacedItem::Entry(entry) => Some(entries[entry].path()),
            PlacedItem::Placeholder(_) => None,
        }
    }

    /// 第 `entry` 个条目是第几项。
    pub(crate) fn item(&self, entry: usize) -> usize {
        let runs = &self.placement.runs;
        let before = runs.partition_point(|run| run.before_entry <= entry);
        entry + runs[..before].last().map_or(0, |run| run.ranks.end)
    }

    /// 占位是哪几项。
    pub(crate) fn placeholder_items(&self) -> Vec<Range<usize>> {
        (self.placement.runs.iter())
            .map(|run| first_item(run)..first_item(run) + run.ranks.len())
            .collect()
    }

    /// 落到 `target` 的那个占位是第几项。
    pub(crate) fn placeholder_item(&self, target: &Path) -> Option<usize> {
        let rank = self.placement.waiting.rank_of(target)?;
        let runs = &self.placement.runs;
        let run = &runs[runs.partition_point(|run| run.ranks.end <= rank)];
        Some(run.before_entry + rank)
    }

    /// 选中的条目（几段）换成项的几段：中间插着占位的在那里断开。
    fn items_of(&self, entries: Vec<Range<usize>>) -> Vec<Range<usize>> {
        let runs = &self.placement.runs;
        let mut items = Vec::new();
        for range in entries {
            let mut start = range.start;
            let inside = runs.partition_point(|run| run.before_entry <= start);
            for run in (runs[inside..].iter()).take_while(|run| run.before_entry < range.end) {
                items.push(self.item(start)..first_item(run));
                start = run.before_entry;
            }
            items.push(self.item(start)..self.item(range.end - 1) + 1);
        }
        items
    }

    /// 选中的项（几段，不含占位）换成条目的几段。
    fn entries_of(&self, items: &[Range<usize>]) -> Vec<Range<usize>> {
        (items.iter())
            .map(|range| self.entry(range.start)..self.entry(range.end - 1) + 1)
            .collect()
    }

    /// 选中的项（几段，不含占位）是 `entries` 里的哪几个。
    pub(crate) fn targets(
        &self,
        entries: &DirectoryEntrySnapshot,
        items: &[Range<usize>],
    ) -> OperationTargets {
        let mut targets = OperationTargets::default();
        for range in self.entries_of(items) {
            targets.push(entries, range);
        }
        targets
    }

    /// 一栏交回的选中（项的几段）换成条目的。
    pub(super) fn choice_in_entries(&self, chosen: ListSelection) -> ListSelection {
        ListSelection {
            ranges: self.entries_of(&chosen.ranges),
            anchor: chosen.anchor.map(|item| self.entry(item)),
            cursor: chosen.cursor.map(|item| self.entry(item)),
        }
    }
}

impl FileBrowser {
    /// 分栏里 `directory` 那一栏怎么排；还没读到它时是空的。
    pub(crate) fn column_items(&self, pane_id: BrowserPaneId, directory: &Path) -> PlacedItems {
        let Some(entries) = self.column_listing(pane_id, directory) else {
            return PlacedItems {
                entries: 0,
                placement: Rc::default(),
            };
        };
        let incoming = self.operation_queue.incoming(directory);
        let placement = incoming.map_or_else(Rc::default, |incoming| {
            let pane = self.pane_view(pane_id).expect("画的窗格都是现在有的");
            self.incoming_orders.placement(
                directory,
                incoming,
                entries,
                self.entry_metadata_revision,
                transfer_sort_in(self, pane, directory),
            )
        });
        PlacedItems {
            entries: entries.len(),
            placement,
        }
    }

    /// 有没有东西正在传进这个文件夹。
    pub(crate) fn has_incoming(&self, directory: &Path) -> bool {
        self.operation_queue.incoming(directory).is_some()
    }

    /// `path` 这个条目的图标上那圈进度。
    pub(crate) fn transfer_ring(&self, path: &Path) -> TransferRing {
        let Some(directory) = path.parent() else {
            return TransferRing::Never;
        };
        let incoming = self.operation_queue.incoming(directory);
        match incoming.and_then(|incoming| incoming.entry(path)) {
            Some((member, progress)) if progress.state != TransferEntrySnapshotState::Completed => {
                TransferRing::Writing(ring_fraction(member, progress))
            }
            Some(_) | None if self.incoming_orders.received_into(directory) => TransferRing::Done,
            Some(_) | None => TransferRing::Never,
        }
    }

    /// 占位那圈进度画多满。落地了、列表还没跟上的是满的一圈。
    pub(crate) fn placeholder_fraction(&self, placeholder: &IncomingMember) -> f32 {
        let directory = placeholder.target.parent().expect("占位都落在一个目录里");
        let incoming = self.operation_queue.incoming(directory);
        let entry = incoming.and_then(|incoming| incoming.entry(&placeholder.target));
        entry.map_or(1.0, |(member, progress)| ring_fraction(member, progress))
    }

    /// `entries` 排成 `items` 这样时选中了哪几项，按列表认的样子给。
    pub(crate) fn placed_selection(
        &self,
        pane_id: BrowserPaneId,
        entries: &DirectoryEntrySnapshot,
        items: &PlacedItems,
    ) -> ListSelection {
        let choice = self.shown_choice(pane_id);
        let position = |path: Option<&PathBuf>| {
            path.and_then(|path| entries.position(path))
                .map(|entry| items.item(entry))
        };
        ListSelection {
            ranges: items.items_of(choice.paths.ranges_in(entries)),
            anchor: position(choice.anchor),
            cursor: position(choice.focus),
        }
    }

    /// `entries` 里右键菜单对着、又没选中的那几项。
    pub(crate) fn placed_menu_target(
        &self,
        pane_id: BrowserPaneId,
        entries: &DirectoryEntrySnapshot,
        items: &PlacedItems,
    ) -> ListSelection {
        match self.unselected_menu_target(pane_id) {
            Some(target) => ListSelection {
                ranges: items.items_of(target.ranges_in(entries)),
                ..ListSelection::default()
            },
            None => ListSelection::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use file_operations::{FileOperationFinish, FileOperationQueue};

    use super::*;
    use crate::model::BrowserLocation;
    use crate::transfer_placeholders::{announce_copies, waiting_among};

    /// 那圈进度在任务结束后还描述着，才来得及淡掉；没有东西传进来过的文件夹不多画一层。
    #[test]
    fn a_finished_ring_stays_long_enough_to_fade() {
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/t"));
        let landed = Path::new("/t/a");
        assert_eq!(browser.transfer_ring(landed), TransferRing::Never);

        let task = announce_copies(&mut browser.operation_queue, &["/t/a"]);
        let items = browser.list_items(BrowserPaneId::PRIMARY);
        assert_eq!(items.item_count(), 1);
        assert_eq!(browser.transfer_ring(landed), TransferRing::Writing(0.0));

        let finish = FileOperationFinish::Canceled;
        browser.operation_queue.finish(task, finish);
        browser
            .incoming_orders
            .forget_finished(&browser.operation_queue);
        assert_eq!(browser.transfer_ring(landed), TransferRing::Done);
        let elsewhere = Path::new("/elsewhere/a");
        assert_eq!(browser.transfer_ring(elsewhere), TransferRing::Never);
    }

    /// 占位插在最前面、中间（挨着两个）、最后面：条目的下标跳过它们，选中的一段在它们那里断开。
    #[test]
    fn placeholders_take_their_own_items_and_never_count_as_entries() {
        let mut queue = FileOperationQueue::new();
        announce_copies(&mut queue, &["/t/0", "/t/2a", "/t/2b", "/t/9"]);
        let items = PlacedItems {
            entries: 4,
            placement: waiting_among(&queue, &["/t/1", "/t/2", "/t/3", "/t/4"]),
        };
        assert_eq!(items.placeholder_items(), [0..1, 3..5, 7..8]);
        let entries: Vec<usize> = (0..items.count())
            .filter_map(|item| match items.get(item) {
                PlacedItem::Entry(entry) => Some(entry),
                PlacedItem::Placeholder(_) => None,
            })
            .collect();
        assert_eq!(entries, [0, 1, 2, 3]);
        assert_eq!([1, 2, 5, 6], [0, 1, 2, 3].map(|entry| items.item(entry)));
        let chosen = items.items_of(vec![0..4]);
        assert_eq!(chosen, [1..3, 5..7]);
        assert_eq!(items.entries_of(&chosen), [0..2, 2..4]);
        assert_eq!(items.items_of(vec![2..3]), [5..6]);
        assert_eq!(items.placeholder_item(Path::new("/t/2b")), Some(4));
        assert_eq!(items.placeholder_item(Path::new("/t/9")), Some(7));
        assert_eq!(items.placeholder_item(Path::new("/t/1")), None);
    }
}
