use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use bennu_state::{
    StoredBrowserLocation, StoredBrowserPane, StoredBrowserPaneLayout, StoredBrowserSession,
    StoredBrowserTab, StoredBrowserViewMode, StoredColumnBrowserViewport, StoredColumnViewport,
    StoredListViewport, StoredPath, StoredSplitAxis,
};

use crate::model::{
    BrowserLocation, BrowserPane, BrowserPaneId, BrowserPaneLayout, BrowserTab, BrowserViewMode,
    ColumnBrowserViewport, ExpandedDirectory, ExpandedDirectoryStatus, HistoryEntry, SplitAxis,
};
use crate::thumbnail_cache::ColumnViewport;

#[derive(Debug, Clone)]
pub(crate) struct BrowserSessionSnapshot {
    pub(crate) panes: Vec<BrowserPaneSession>,
    pub(crate) layout: BrowserPaneLayout,
}

/// 启动时读到的上次会话。没存过与存了读不懂要分开：前者提示一句，后者
/// 只记日志、安静地打开主目录，下次保存会话时覆盖。
#[derive(Debug, Clone)]
pub(crate) enum SavedBrowserSession {
    Missing,
    Unreadable,
    Restorable(BrowserSessionSnapshot),
}

#[derive(Debug, Clone)]
pub(crate) struct BrowserPaneSession {
    pub(crate) id: BrowserPaneId,
    pub(crate) tabs: Vec<BrowserTabSession>,
    pub(crate) active_tab_id: usize,
    pub(crate) column_browser_viewport: ColumnBrowserViewport,
    pub(crate) column_viewports: HashMap<PathBuf, ColumnViewport>,
    pub(crate) list_viewport: Option<ColumnViewport>,
}

#[derive(Debug, Clone)]
pub(crate) struct BrowserTabSession {
    pub(crate) id: usize,
    pub(crate) location: BrowserLocation,
    pub(crate) selected: Option<PathBuf>,
    pub(crate) selected_paths: HashSet<PathBuf>,
    pub(crate) deepest_open_column_directory: Option<PathBuf>,
    pub(crate) expanded_directories: Vec<PathBuf>,
    pub(crate) view_mode: BrowserViewMode,
    pub(crate) back_stack: Vec<PathBuf>,
    pub(crate) forward_stack: Vec<PathBuf>,
}

impl BrowserTabSession {
    pub(crate) fn to_browser_tab(&self) -> BrowserTab {
        let mut tab = BrowserTab::at(self.id, self.location.clone());
        tab.selected = self.selected.clone();
        tab.selected_paths.replace(self.selected_paths.clone());
        tab.selection_anchor = self.selected.clone();
        tab.deepest_open_column_directory = self.deepest_open_column_directory.clone();
        // 恢复出来的栏链是用户上次开着的路：途经隐藏目录时上一级栏里也得列出它。没有栏链时是选中的那个：
        // 从命令行点名的可以是隐藏文件。
        tab.revealed_path = self
            .deepest_open_column_directory
            .clone()
            .or_else(|| self.selected.clone());
        tab.expanded_directories = self.restored_expanded_directories();
        tab.choose_view_mode(self.view_mode);
        tab.back_stack = history_from_session(&self.back_stack);
        tab.forward_stack = history_from_session(&self.forward_stack);
        tab
    }

    pub(crate) fn restored_expanded_directories(&self) -> HashMap<PathBuf, ExpandedDirectory> {
        let mut directories = self.expanded_directories.clone();
        if self.view_mode == BrowserViewMode::Columns {
            if let (Some(directory), Some(open_directory)) = (
                self.location.directory(),
                &self.deepest_open_column_directory,
            ) {
                directories.extend(restored_column_chain_directories(
                    directory,
                    open_directory.as_path(),
                ));
            }
        }

        // 只有目录位置能展开子目录；回收站的展开记录一律丢掉。
        let Some(directory) = self.location.directory() else {
            return HashMap::new();
        };
        directories
            .into_iter()
            .filter(|path| path != directory && path.starts_with(directory))
            .map(|path| (path, restored_expanded_directory()))
            .collect()
    }
}

pub(crate) fn snapshot_from_stored(stored: StoredBrowserSession) -> Option<BrowserSessionSnapshot> {
    let panes = stored
        .panes
        .into_iter()
        .filter_map(pane_from_stored)
        .collect::<Vec<_>>();
    if panes.is_empty() {
        return None;
    }
    Some(BrowserSessionSnapshot {
        panes,
        layout: layout_from_stored(stored.layout),
    })
}

pub(crate) fn snapshot_to_stored(snapshot: BrowserSessionSnapshot) -> Option<StoredBrowserSession> {
    let panes = snapshot
        .panes
        .into_iter()
        .map(pane_to_stored)
        .collect::<Option<Vec<_>>>()?;
    Some(StoredBrowserSession {
        panes,
        layout: layout_to_stored(snapshot.layout),
    })
}

pub(crate) fn pane_session_from_live(pane: &BrowserPane) -> BrowserPaneSession {
    BrowserPaneSession {
        id: pane.id,
        tabs: pane.tabs.iter().map(tab_session_from_live).collect(),
        active_tab_id: pane.active_tab_id,
        column_browser_viewport: pane.column_browser_viewport,
        column_viewports: pane.column_viewports.clone(),
        list_viewport: pane.list_viewport,
    }
}

/// 在搜索结果里的标签存成发起搜索的文件夹：下次打开回到那里，不重搜；结果里的选择
/// 不跟过去。
pub(crate) fn tab_session_from_live(tab: &BrowserTab) -> BrowserTabSession {
    let session_history = |history: &[HistoryEntry]| {
        history
            .iter()
            .filter_map(|entry| entry.session_directory().map(Path::to_path_buf))
            .collect()
    };
    let back_stack = session_history(&tab.back_stack);
    let forward_stack = session_history(&tab.forward_stack);
    let view_mode = tab.chosen_view_mode();
    match &tab.location {
        // 以管理员身份看的存成普通文件夹，见 HistoryEntry::session_directory。
        BrowserLocation::Administrator(directory) => BrowserTabSession {
            id: tab.id,
            location: BrowserLocation::Directory(directory.clone()),
            selected: None,
            selected_paths: HashSet::new(),
            deepest_open_column_directory: None,
            expanded_directories: Vec::new(),
            view_mode,
            back_stack,
            forward_stack,
        },
        BrowserLocation::Search(search) => BrowserTabSession {
            id: tab.id,
            location: BrowserLocation::Directory(search.origin().to_path_buf()),
            selected: None,
            selected_paths: HashSet::new(),
            deepest_open_column_directory: None,
            expanded_directories: Vec::new(),
            view_mode,
            back_stack,
            forward_stack,
        },
        location @ (BrowserLocation::Directory(_)
        | BrowserLocation::Trash
        | BrowserLocation::Network(_)) => BrowserTabSession {
            id: tab.id,
            location: location.clone(),
            selected: tab.selected.clone(),
            selected_paths: tab.selected_paths.to_path_set(),
            deepest_open_column_directory: tab.deepest_open_column_directory.clone(),
            expanded_directories: tab.expanded_directories.keys().cloned().collect(),
            view_mode,
            back_stack,
            forward_stack,
        },
    }
}

fn history_from_session(directories: &[PathBuf]) -> Vec<HistoryEntry> {
    directories
        .iter()
        .cloned()
        .map(HistoryEntry::Directory)
        .collect()
}

fn pane_from_stored(stored: StoredBrowserPane) -> Option<BrowserPaneSession> {
    let id = BrowserPaneId(stored.id);
    let active_tab_id = usize::try_from(stored.active_tab_id).ok()?;
    let tabs = stored
        .tabs
        .into_iter()
        .filter_map(tab_from_stored)
        .collect::<Vec<_>>();
    if tabs.is_empty() {
        return None;
    }
    let column_viewports = stored
        .column_viewports
        .into_iter()
        .map(|viewport| {
            (
                viewport.directory.to_path_buf(),
                ColumnViewport {
                    offset_y: viewport.offset_y,
                    height: viewport.height,
                },
            )
        })
        .collect();
    Some(BrowserPaneSession {
        id,
        tabs,
        active_tab_id,
        column_browser_viewport: ColumnBrowserViewport {
            offset_x: stored.column_browser_viewport.offset_x,
            width: stored.column_browser_viewport.width,
        },
        column_viewports,
        list_viewport: stored.list_viewport.map(|viewport| ColumnViewport {
            offset_y: viewport.offset_y,
            height: viewport.height,
        }),
    })
}

fn tab_from_stored(stored: StoredBrowserTab) -> Option<BrowserTabSession> {
    Some(BrowserTabSession {
        id: usize::try_from(stored.id).ok()?,
        location: match stored.location {
            StoredBrowserLocation::Directory { path } => {
                BrowserLocation::Directory(path.to_path_buf())
            }
            StoredBrowserLocation::Trash => BrowserLocation::Trash,
            StoredBrowserLocation::Network { uri, name } => BrowserLocation::Network(
                desktop_linux::NetworkNeighborhood::parse(&uri)?.with_name(name),
            ),
        },
        selected: stored.selected.map(|path| path.to_path_buf()),
        selected_paths: stored
            .selected_paths
            .into_iter()
            .map(|path| path.to_path_buf())
            .collect(),
        deepest_open_column_directory: stored
            .deepest_open_column_directory
            .map(|path| path.to_path_buf()),
        expanded_directories: stored
            .expanded_directories
            .into_iter()
            .map(|path| path.to_path_buf())
            .collect(),
        view_mode: view_mode_from_stored(stored.view_mode),
        back_stack: stored
            .back_stack
            .into_iter()
            .map(|path| path.to_path_buf())
            .collect(),
        forward_stack: stored
            .forward_stack
            .into_iter()
            .map(|path| path.to_path_buf())
            .collect(),
    })
}

fn pane_to_stored(pane: BrowserPaneSession) -> Option<StoredBrowserPane> {
    Some(StoredBrowserPane {
        id: pane.id.key(),
        tabs: pane
            .tabs
            .into_iter()
            .map(tab_to_stored)
            .collect::<Option<Vec<_>>>()?,
        active_tab_id: u64::try_from(pane.active_tab_id).ok()?,
        column_browser_viewport: StoredColumnBrowserViewport {
            offset_x: pane.column_browser_viewport.offset_x,
            width: pane.column_browser_viewport.width,
        },
        column_viewports: pane
            .column_viewports
            .into_iter()
            .map(|(directory, viewport)| StoredColumnViewport {
                directory: StoredPath::from_path(&directory),
                offset_y: viewport.offset_y,
                height: viewport.height,
            })
            .collect(),
        list_viewport: pane.list_viewport.map(|viewport| StoredListViewport {
            offset_y: viewport.offset_y,
            height: viewport.height,
        }),
    })
}

fn tab_to_stored(tab: BrowserTabSession) -> Option<StoredBrowserTab> {
    Some(StoredBrowserTab {
        id: u64::try_from(tab.id).ok()?,
        location: match &tab.location {
            BrowserLocation::Directory(directory) => StoredBrowserLocation::Directory {
                path: StoredPath::from_path(directory),
            },
            BrowserLocation::Trash => StoredBrowserLocation::Trash,
            BrowserLocation::Network(place) => StoredBrowserLocation::Network {
                uri: place.uri().to_owned(),
                name: place.name().map(ToOwned::to_owned),
            },
            // 快照里的搜索、管理员标签已换成文件夹（见 tab_session_from_live）。
            BrowserLocation::Search(search) => StoredBrowserLocation::Directory {
                path: StoredPath::from_path(search.origin()),
            },
            BrowserLocation::Administrator(directory) => StoredBrowserLocation::Directory {
                path: StoredPath::from_path(directory),
            },
        },
        selected: tab.selected.as_deref().map(StoredPath::from_path),
        selected_paths: tab
            .selected_paths
            .iter()
            .map(|path| StoredPath::from_path(path))
            .collect(),
        deepest_open_column_directory: tab
            .deepest_open_column_directory
            .as_deref()
            .map(StoredPath::from_path),
        expanded_directories: tab
            .expanded_directories
            .iter()
            .map(|path| StoredPath::from_path(path))
            .collect(),
        view_mode: view_mode_to_stored(tab.view_mode),
        back_stack: tab
            .back_stack
            .iter()
            .map(|path| StoredPath::from_path(path))
            .collect(),
        forward_stack: tab
            .forward_stack
            .iter()
            .map(|path| StoredPath::from_path(path))
            .collect(),
    })
}

fn layout_from_stored(layout: StoredBrowserPaneLayout) -> BrowserPaneLayout {
    match layout {
        StoredBrowserPaneLayout::Single { active } => BrowserPaneLayout::Single {
            active: BrowserPaneId(active),
        },
        StoredBrowserPaneLayout::Split {
            axis,
            first,
            second,
            active,
            first_portion,
        } => BrowserPaneLayout::Split {
            axis: match axis {
                StoredSplitAxis::Horizontal => SplitAxis::Horizontal,
                StoredSplitAxis::Vertical => SplitAxis::Vertical,
            },
            first: BrowserPaneId(first),
            second: BrowserPaneId(second),
            active: BrowserPaneId(active),
            first_portion: super::split_layout::normalized_split_portion(first_portion),
        },
    }
}

fn layout_to_stored(layout: BrowserPaneLayout) -> StoredBrowserPaneLayout {
    match layout {
        BrowserPaneLayout::Single { active } => StoredBrowserPaneLayout::Single {
            active: active.key(),
        },
        BrowserPaneLayout::Split {
            axis,
            first,
            second,
            active,
            first_portion,
        } => StoredBrowserPaneLayout::Split {
            axis: match axis {
                SplitAxis::Horizontal => StoredSplitAxis::Horizontal,
                SplitAxis::Vertical => StoredSplitAxis::Vertical,
            },
            first: first.key(),
            second: second.key(),
            active: active.key(),
            first_portion,
        },
    }
}

fn view_mode_from_stored(view_mode: StoredBrowserViewMode) -> BrowserViewMode {
    match view_mode {
        StoredBrowserViewMode::Columns => BrowserViewMode::Columns,
        StoredBrowserViewMode::List => BrowserViewMode::List,
        StoredBrowserViewMode::Icons => BrowserViewMode::Icons,
        StoredBrowserViewMode::Gallery => BrowserViewMode::Gallery,
        StoredBrowserViewMode::Compact => BrowserViewMode::Compact,
        StoredBrowserViewMode::Tiles => BrowserViewMode::Tiles,
        StoredBrowserViewMode::Content => BrowserViewMode::Content,
    }
}

fn view_mode_to_stored(view_mode: BrowserViewMode) -> StoredBrowserViewMode {
    match view_mode {
        BrowserViewMode::Columns => StoredBrowserViewMode::Columns,
        BrowserViewMode::List => StoredBrowserViewMode::List,
        BrowserViewMode::Icons => StoredBrowserViewMode::Icons,
        BrowserViewMode::Gallery => StoredBrowserViewMode::Gallery,
        BrowserViewMode::Compact => StoredBrowserViewMode::Compact,
        BrowserViewMode::Tiles => StoredBrowserViewMode::Tiles,
        BrowserViewMode::Content => StoredBrowserViewMode::Content,
    }
}

fn restored_column_chain_directories(current_dir: &Path, open_directory: &Path) -> Vec<PathBuf> {
    if open_directory == current_dir || !open_directory.starts_with(current_dir) {
        return Vec::new();
    }

    let mut ancestors = Vec::new();
    let mut cursor = Some(open_directory);
    while let Some(path) = cursor {
        if path == current_dir {
            break;
        }
        if !path.starts_with(current_dir) {
            break;
        }
        ancestors.push(path.to_path_buf());
        cursor = path.parent();
    }
    ancestors.reverse();
    ancestors
}

fn restored_expanded_directory() -> ExpandedDirectory {
    ExpandedDirectory {
        entries: Default::default(),
        listing_source: None,
        status: ExpandedDirectoryStatus::Loading,
        load_generation: 0,
        load_cancel: None,
        directory_order_phase: crate::model::DirectoryOrderPhase::Ready {
            field: file_core::SortField::Name,
            direction: file_core::SortDirection::Ascending,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_view_mode_round_trips_through_stored_session_value() {
        for view_mode in BrowserViewMode::ALL {
            let stored = view_mode_to_stored(view_mode);
            assert_eq!(view_mode_from_stored(stored), view_mode);
        }
    }

    #[test]
    fn split_portion_round_trips_through_stored_session_value() {
        let layout = BrowserPaneLayout::Split {
            axis: SplitAxis::Vertical,
            first: BrowserPaneId::PRIMARY,
            second: BrowserPaneId(1),
            active: BrowserPaneId(1),
            first_portion: 731,
        };

        assert_eq!(layout_from_stored(layout_to_stored(layout)), layout);
    }

    #[test]
    fn a_tab_in_the_local_network_comes_back_there_without_network_history() {
        let nas = desktop_linux::NetworkNeighborhood::parse("smb://192.168.1.5")
            .unwrap()
            .with_name(Some("NAS".to_owned()));
        let mut tab = BrowserTab::at(1, BrowserLocation::Network(nas.clone()));
        tab.back_stack = vec![
            HistoryEntry::Directory(PathBuf::from("/srv")),
            HistoryEntry::Network(desktop_linux::NetworkNeighborhood::whole_network()),
        ];

        let restored =
            tab_from_stored(tab_to_stored(tab_session_from_live(&tab)).unwrap()).unwrap();

        let BrowserLocation::Network(restored_place) = &restored.location else {
            panic!("restored in the local network");
        };
        assert_eq!(restored_place, &nas);
        assert_eq!(restored_place.name(), Some("NAS"));
        assert_eq!(restored.back_stack, vec![PathBuf::from("/srv")]);
    }

    #[test]
    fn stored_split_portion_is_normalized_at_restore_boundary() {
        let layout = layout_from_stored(StoredBrowserPaneLayout::Split {
            axis: StoredSplitAxis::Horizontal,
            first: 0,
            second: 1,
            active: 0,
            first_portion: u16::MAX,
        });

        assert_eq!(layout.first_portion(), 999);
    }
}
