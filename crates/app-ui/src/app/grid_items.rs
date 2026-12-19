//! Tondo 画的图标网格一格一个根层条目（不展开、不画传入中的占位）。分组开启、分组键算好了时格子按和列表同一份分好
//! 的组排（`RootGroupKeys::partition`）：文件夹置顶，各组一截，组名和索引栏的短名也是那一份的；不然格子就是条目的
//! 顺序。格子和条目的下标在这里互换。

use std::ops::Range;
use std::rc::Rc;

use super::FileBrowser;
use crate::model::{BrowserPaneId, ListSelection};
use crate::transfer_placeholder_view::root_grouping::RootGrouping;
use crate::transfer_placeholders::PlaceholderPlacement;

pub(crate) struct GridItems {
    order: GridOrder,
    /// 各组（组名、几格），加起来是全部格子；不分组时是空的。置顶的文件夹那段没有组名。
    groups: Vec<(Option<String>, usize)>,
    /// 索引栏上的各格（第几组、短名）：置顶的文件夹那段没有。
    rail: Vec<(usize, String)>,
}

enum GridOrder {
    /// 第几格就是第几个条目。
    Entries,
    /// 第几格是第几个条目（`order`），第几个条目在第几格（`positions`）。
    Grouped {
        order: Rc<[u32]>,
        positions: Rc<[u32]>,
    },
}

impl GridItems {
    /// 第 `item` 格是第几个条目。
    pub(crate) fn entry(&self, item: usize) -> usize {
        match &self.order {
            GridOrder::Entries => item,
            GridOrder::Grouped { order, .. } => order[item] as usize,
        }
    }

    /// 第 `entry` 个条目在第几格。
    pub(crate) fn item(&self, entry: usize) -> usize {
        match &self.order {
            GridOrder::Entries => entry,
            GridOrder::Grouped { positions, .. } => positions[entry] as usize,
        }
    }

    /// 各组（组名、几格）；置顶的文件夹那段叫 `folders`。
    pub(crate) fn groups(&self, folders: &str) -> Vec<(String, usize)> {
        self.groups
            .iter()
            .map(|(title, count)| (title.as_deref().unwrap_or(folders).to_owned(), *count))
            .collect()
    }

    pub(crate) fn rail(&self) -> &[(usize, String)] {
        &self.rail
    }

    /// 选中的条目（`entries` 里的几段）换成格子的几段；不分组时就是它们。
    fn items_of(&self, entries: Vec<Range<usize>>) -> Vec<Range<usize>> {
        match &self.order {
            GridOrder::Entries => entries,
            GridOrder::Grouped { positions, .. } => {
                let mut items: Vec<usize> = entries
                    .into_iter()
                    .flatten()
                    .map(|entry| positions[entry] as usize)
                    .collect();
                items.sort_unstable();
                joined(items)
            }
        }
    }

    /// 选中的格子（几段）换成条目的几段；不分组时就是它们。
    fn entries_of(&self, items: Vec<Range<usize>>) -> Vec<Range<usize>> {
        match &self.order {
            GridOrder::Entries => items,
            GridOrder::Grouped { order, .. } => {
                let mut entries: Vec<usize> = items
                    .into_iter()
                    .flatten()
                    .map(|item| order[item] as usize)
                    .collect();
                entries.sort_unstable();
                joined(entries)
            }
        }
    }
}

/// 排好的下标连成一段段。
fn joined(sorted: Vec<usize>) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for index in sorted {
        match ranges.last_mut() {
            Some(last) if last.end == index => last.end += 1,
            Some(_) | None => ranges.push(index..index + 1),
        }
    }
    ranges
}

impl FileBrowser {
    /// 这个窗格的图标网格怎么排。
    pub(crate) fn grid_items(&self, pane_id: BrowserPaneId) -> Rc<GridItems> {
        let pane = self.pane_view(pane_id).expect("画的窗格都是现在有的");
        let flat = GridItems {
            order: GridOrder::Entries,
            groups: Vec::new(),
            rail: Vec::new(),
        };
        // 不分组（关着、在搜索里），或者分组键还在后台算：先平铺，算好了状态机让界面重画。
        let Some(grouping) = RootGrouping::for_pane_root(self, pane.location) else {
            return Rc::new(flat);
        };
        let Some(keys) = pane.root_groups.keys_for(pane.entries) else {
            return Rc::new(flat);
        };
        let grouped = keys.partition(
            &PlaceholderPlacement::default(),
            grouping.direction,
            grouping.language,
        );
        let mut groups = Vec::new();
        let mut rail = Vec::new();
        for section in &grouped.sections {
            match &section.descriptor {
                // 没有文件夹时这一段是空的，不占一组。
                None if section.members.is_empty() => {}
                None => groups.push((None, section.members.len())),
                Some(descriptor) => {
                    rail.push((groups.len(), descriptor.index_label.clone()));
                    groups.push((Some(descriptor.title.clone()), section.members.len()));
                }
            }
        }
        Rc::new(GridItems {
            order: GridOrder::Grouped {
                order: Rc::clone(&grouped.order),
                positions: Rc::clone(&grouped.positions),
            },
            groups,
            rail,
        })
    }

    /// 图标网格选中了哪几格，按网格认的样子给。
    pub(crate) fn grid_selection_in(
        &self,
        pane_id: BrowserPaneId,
        items: &GridItems,
    ) -> ListSelection {
        let tab = self.pane_tab(pane_id);
        let position = |path: Option<&std::path::PathBuf>| {
            path.and_then(|path| tab.entries.position(path))
                .map(|entry| items.item(entry))
        };
        ListSelection {
            ranges: items.items_of(tab.selected_paths.ranges_in(&tab.entries)),
            anchor: position(tab.selection_anchor.as_ref()),
            cursor: position(tab.selected.as_ref()),
        }
    }

    /// 网格交回的选中（格子的几段）换成条目的几段。
    pub(super) fn grid_choice_in_entries(
        &self,
        pane_id: BrowserPaneId,
        chosen: ListSelection,
    ) -> ListSelection {
        let items = self.grid_items(pane_id);
        ListSelection {
            ranges: items.entries_of(chosen.ranges),
            anchor: chosen.anchor.map(|item| items.entry(item)),
            cursor: chosen.cursor.map(|item| items.entry(item)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 分组后格子的顺序是条目 2、0、1：选中的格子换成条目、条目再换回格子，是同一批，连着的连成段。
    #[test]
    fn chosen_cells_and_selected_entries_map_through_the_grouped_order() {
        let items = GridItems {
            order: GridOrder::Grouped {
                order: Rc::from([2, 0, 1]),
                positions: Rc::from([1, 2, 0]),
            },
            groups: Vec::new(),
            rail: Vec::new(),
        };
        // 第 0、2 格是条目 2、1，连成一段。
        let entries = items.entries_of(vec![0..1, 2..3]);
        assert_eq!(entries, vec![1..3]);
        assert_eq!(items.items_of(entries), vec![0..1, 2..3]);
        assert_eq!(items.entry(0), 2);
        assert_eq!(items.item(2), 0);
    }
}
