//! 选择按什么顺序走：移动键、Shift 范围、打字跳转、框选、操作的先后。都从显示用的数据里取（条目
//! 快照、排好的行流、网格），按路径找位置、按位置找路径都不把全部路径复制一遍——原来每按一次键、
//! 每次单击都把整个目录的路径复制一份再逐个比，10 万项时几毫秒到几十毫秒。

use std::path::Path;
use std::rc::Rc;

use crate::app::panes::BrowserPaneView;
use crate::app::placed_items::PlacedItems;
use crate::app::FileBrowser;
use crate::model::{BrowserViewMode, DirectoryEntrySnapshot};
use crate::transfer_placeholder_view::ListRowLayout;

/// 列表、图标视图里能选的那一串项，按屏幕上的顺序（分组、展开的子项都算在内）。
pub(crate) enum ItemSequence<'a> {
    Rows {
        pane: Box<BrowserPaneView<'a>>,
        rows: Rc<ListRowLayout>,
    },
    Grid {
        entries: &'a DirectoryEntrySnapshot,
        items: Rc<PlacedItems>,
    },
}

impl<'a> ItemSequence<'a> {
    pub(crate) fn len(&self) -> usize {
        match self {
            Self::Rows { rows, .. } => rows.selectable_len(),
            Self::Grid { entries, .. } => entries.len(),
        }
    }

    pub(crate) fn path(&self, position: usize) -> Option<&'a Path> {
        match self {
            Self::Rows { pane, rows } => rows.selectable_path(**pane, position),
            Self::Grid { entries, items } => {
                (position < entries.len()).then(|| entries[items.nth_entry(position)].path())
            }
        }
    }

    /// 第 `position` 项在哪份条目快照的第几项。
    pub(crate) fn entry(&self, position: usize) -> Option<(&'a DirectoryEntrySnapshot, usize)> {
        match self {
            Self::Rows { pane, rows } => rows.selectable_entry(**pane, position),
            Self::Grid { entries, items } => {
                (position < entries.len()).then(|| (*entries, items.nth_entry(position)))
            }
        }
    }

    pub(crate) fn position(&self, path: &Path) -> Option<usize> {
        match self {
            Self::Rows { pane, rows } => rows.selectable_position(**pane, path),
            Self::Grid { entries, items } => {
                entries.position(path).map(|entry| items.order_of(entry))
            }
        }
    }
}

/// 条目在视图里的先后，看不见的没有：列表、图标是那一串里的位置；多栏是从根层到它的每一级下标
/// （根层条目，每个打开的文件夹后面跟着它的条目）。
pub(crate) enum DisplayOrder<'a> {
    Sequence(ItemSequence<'a>),
    Columns(Box<BrowserPaneView<'a>>),
}

/// 可比较的先后。同一次比较里的键来自同一个 `DisplayOrder`，变体都一样。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum DisplayOrderKey {
    Position(usize),
    Chain(Vec<usize>),
}

impl DisplayOrder<'_> {
    /// 看不见时没有。
    pub(crate) fn key(&self, path: &Path) -> Option<DisplayOrderKey> {
        match self {
            Self::Sequence(sequence) => sequence.position(path).map(DisplayOrderKey::Position),
            Self::Columns(pane) => column_chain_key(**pane, path).map(DisplayOrderKey::Chain),
        }
    }
}

/// 多栏里 `path` 从根层往下每一级的下标：根层条目，或者展开着（不在收起）、条目完整的文件夹里的条目。
fn column_chain_key(pane: BrowserPaneView<'_>, path: &Path) -> Option<Vec<usize>> {
    if let Some(index) = pane.entries.position(path) {
        return Some(vec![index]);
    }
    let parent = path.parent()?;
    let index = pane
        .expanded_directories
        .get(parent)
        .filter(|expanded| {
            expanded.is_expanded && !expanded.is_collapsing && expanded.status.has_listing()
        })?
        .entries
        .position(path)?;
    let mut key = column_chain_key(pane, parent)?;
    key.push(index);
    Some(key)
}

impl FileBrowser {
    /// 一个目录在当前视图里显示着的条目：当前目录是标签的条目，列表、多栏里还有展开着、有完整条目的
    /// 子目录（图标视图只有一层）。多栏的移动键、全选都在它上面。
    pub(crate) fn directory_listing(&self, directory: &Path) -> Option<&DirectoryEntrySnapshot> {
        let tab = self.tab();
        if tab.current_directory() == Some(directory) {
            return Some(&tab.entries);
        }
        tab.expanded_directories
            .get(directory)
            .filter(|_| tab.view_mode() != BrowserViewMode::Icons)
            .filter(|expanded| expanded.is_expanded && expanded.status.has_listing())
            .map(|expanded| &expanded.entries)
    }

    /// 列表、图标视图能选的那一串项；多栏没有（移动键在一栏里走，见 `directory_listing`）。
    pub(crate) fn item_sequence(&self) -> Option<ItemSequence<'_>> {
        let pane = self.pane_view(self.active_pane_id())?;
        match pane.view_mode {
            BrowserViewMode::List => {
                let row_height =
                    crate::list_view::ListGeometry::for_level(self.user_config.list_view_density)
                        .row_height;
                Some(ItemSequence::Rows {
                    pane: Box::new(pane),
                    rows: crate::transfer_placeholder_view::list_row_layout(self, pane, row_height),
                })
            }
            BrowserViewMode::Icons => Some(ItemSequence::Grid {
                entries: pane.entries,
                items: self.grid_items(pane.id),
            }),
            BrowserViewMode::Columns => None,
        }
    }

    pub(crate) fn display_order(&self) -> Option<DisplayOrder<'_>> {
        match self.item_sequence() {
            Some(sequence) => Some(DisplayOrder::Sequence(sequence)),
            None => Some(DisplayOrder::Columns(Box::new(
                self.pane_view(self.active_pane_id())?,
            ))),
        }
    }
}

/// 全选、反选、打字跳转走的那一串：一个目录的条目，或列表、图标的整串可见项。
pub(super) enum RangeSource<'a> {
    Listing(&'a DirectoryEntrySnapshot),
    Sequence(ItemSequence<'a>),
}

impl<'a> RangeSource<'a> {
    pub(super) fn len(&self) -> usize {
        match self {
            Self::Listing(entries) => entries.len(),
            Self::Sequence(sequence) => sequence.len(),
        }
    }

    pub(super) fn position(&self, path: &Path) -> Option<usize> {
        match self {
            Self::Listing(entries) => entries.position(path),
            Self::Sequence(sequence) => sequence.position(path),
        }
    }

    pub(super) fn path(&self, position: usize) -> Option<&'a Path> {
        match self {
            Self::Listing(entries) => entries.get(position).map(|entry| entry.path()),
            Self::Sequence(sequence) => sequence.path(position),
        }
    }

    /// 第 `position` 项在哪份条目快照的第几项。
    pub(super) fn entry(&self, position: usize) -> Option<(&'a DirectoryEntrySnapshot, usize)> {
        match self {
            Self::Listing(entries) => (position < entries.len()).then_some((*entries, position)),
            Self::Sequence(sequence) => sequence.entry(position),
        }
    }

    /// 这些位置上的项按所在的条目快照分批（相邻同一份的并成一批）：选中按下标记，不复制路径。
    pub(super) fn index_batches(
        &self,
        positions: impl IntoIterator<Item = usize>,
    ) -> Vec<(DirectoryEntrySnapshot, Vec<usize>)> {
        let mut batches: Vec<(DirectoryEntrySnapshot, Vec<usize>)> = Vec::new();
        for position in positions {
            let Some((entries, index)) = self.entry(position) else {
                continue;
            };
            match batches.last_mut() {
                Some((current, indices)) if current.revision() == entries.revision() => {
                    indices.push(index)
                }
                _ => batches.push((entries.clone(), vec![index])),
            }
        }
        batches
    }
}
