use crate::config::ViewDensityLevel;
use std::path::{Path, PathBuf};

use crate::app::panes::{BrowserPaneView};
use crate::app::FileBrowser;
use bennu_theme::virtual_range::{
    virtual_range_for_viewport, VirtualRange,
};

pub(crate) const COLUMN_RESIZE_DIVIDER_WIDTH: f32 = 5.0;
use bennu_theme::column_geometry::COLUMN_OVERSCAN_ROWS;

// 多栏条目几何的唯一实现在 bennu-theme（共享单源）；本文件只保留
// app-ui 私有的图标密度附加字段与虚拟范围换算。常量原样再导出，
// 既有调用点的 `COLUMN_*` 路径保持不变。
pub(crate) use bennu_theme::column_geometry::{
    ColumnEntryGeometry, COLUMN_PADDING,
};

/// 多栏条目几何按当前档位比例缩放；列宽、列间距和面板外层留白固定。
/// 第 i 行顶边恒为 `entries_top_padding + i * entry_scroll_height`。
#[derive(Debug, Clone, Copy)]
pub(crate) struct ColumnGeometry {
    pub(crate) entry_height: f32,
    pub(crate) entry_scroll_height: f32,
    pub(crate) entries_top_padding: f32,
}

impl ColumnGeometry {
    pub(crate) fn for_level(level: ViewDensityLevel) -> Self {
        // 共享几何按档位 scale 换算；icon_density 是 app-ui 私有附加字段。
        let base = ColumnEntryGeometry::for_scale(level.scale());
        Self {
            entry_height: base.entry_height,
            entry_scroll_height: base.entry_scroll_height,
            entries_top_padding: base.entries_top_padding,
        }
    }

    /// 一栏 `item_count` 行的内容总高：上下 padding + 行槽。`virtual_column_content`
    /// 排出来的高度恒等于它，与当前切出哪一段行无关；视口重钉按它算最大偏移，
    /// 与 iced 实际能滚到的底部一致。
    pub(crate) fn content_height(&self, item_count: usize) -> f32 {
        2.0 * f32::from(COLUMN_PADDING[0]) + item_count as f32 * self.entry_scroll_height
    }
}

pub(crate) fn column_initial_rows(window_height: f32, level: ViewDensityLevel) -> usize {
    let geometry = ColumnGeometry::for_level(level);
    bennu_theme::virtual_range::initial_rows_for_height(
        window_height - geometry.entries_top_padding,
        geometry.entry_scroll_height,
        COLUMN_OVERSCAN_ROWS,
    )
}
pub(crate) fn column_virtual_range_for_viewport(
    total_rows: usize,
    viewport_offset: f32,
    viewport_height: f32,
    overscan_rows: usize,
    geometry: ColumnGeometry,
) -> VirtualRange {
    let viewport_top = viewport_offset.max(0.0);
    let entry_viewport_top = (viewport_top - geometry.entries_top_padding).max(0.0);
    let entry_viewport_bottom =
        (viewport_top + viewport_height - geometry.entries_top_padding).max(0.0);
    virtual_range_for_viewport(
        total_rows,
        geometry.entry_scroll_height,
        entry_viewport_top,
        entry_viewport_bottom - entry_viewport_top,
        overscan_rows,
    )
}

pub(crate) fn column_directories(browser: &FileBrowser) -> Vec<PathBuf> {
    let Some(pane) = browser.pane_view(browser.active_pane_id()) else {
        return Vec::new();
    };
    column_directories_for_pane(pane)
}

/// 分栏显示的目录链；不是目录的位置没有。
pub(crate) fn column_directories_for_pane(pane: BrowserPaneView<'_>) -> Vec<PathBuf> {
    let Some(current_directory) = pane.current_directory() else {
        return Vec::new();
    };

    if let Some(directories) = pane
        .file_drag
        .and_then(|drag| drag.source_column_directories(pane.id, pane.active_tab_id))
    {
        return directories.to_vec();
    }
    let mut directories = vec![current_directory.to_path_buf()];
    if let Some(open_directory) = pane.deepest_open_column_directory {
        append_column_directory_chain(&mut directories, current_directory, open_directory);
    }
    directories
}

/// 从 current_dir 向 deepest 逐级展开祖先链;拖拽扩链(spring_open)
/// 复用同一规则,保证快照写回与渲染链一致。
pub(crate) fn append_column_directory_chain(
    directories: &mut Vec<PathBuf>,
    current_dir: &Path,
    selected_directory: &Path,
) {
    if selected_directory == current_dir || !selected_directory.starts_with(current_dir) {
        return;
    }

    let mut ancestors = Vec::new();
    let mut cursor = Some(selected_directory);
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
    directories.extend(ancestors);
}

#[cfg(test)]
#[path = "three_column_view/directory_content_tests.rs"]
mod directory_content_tests;

#[cfg(test)]
mod tests {
    use crate::model::BrowserPaneId;
    use crate::model::ExpandedDirectoryStatus;
    use std::collections::{HashMap, HashSet};

    use file_core::{DirectoryEntry, EntryMetadata, FileKind};

    use super::*;
    use crate::model::BrowserLocation;
    // 回归锚点引用的共享基准常量（生产代码已不再直接使用）。
    

    fn test_entry(path: PathBuf, kind: FileKind) -> DirectoryEntry {
        DirectoryEntry::new(
            path,
            kind,
            EntryMetadata {
                len: 0,
                modified: None,
                ..EntryMetadata::default()
            },
            false,
        )
    }

    fn loaded_expanded_directory(entries: Vec<DirectoryEntry>) -> crate::model::ExpandedDirectory {
        crate::model::ExpandedDirectory {
            entries: entries.into(),
            listing_source: None,
            status: ExpandedDirectoryStatus::Loaded,
            is_expanded: true,
            is_collapsing: false,
            animation_progress: 1.0,
            load_generation: 0,
            load_context: None,
            load_cancel: None,
            directory_order_phase: crate::model::DirectoryOrderPhase::Ready {
                field: file_core::SortField::Name,
                direction: file_core::SortDirection::Ascending,
            },
        }
    }

    fn test_pane_view<'a>(
        location: &'a BrowserLocation,
        entries: &'a crate::model::DirectoryEntrySnapshot,
        _selected: Option<&'a PathBuf>,
        selected_paths: &'a crate::model::SelectedPaths,
        deepest_open_column_directory: Option<&'a PathBuf>,
        expanded_directories: &'a HashMap<PathBuf, crate::model::ExpandedDirectory>,
        column_viewports: &'a HashMap<PathBuf, crate::thumbnail_cache::ColumnViewport>,
    ) -> BrowserPaneView<'a> {
        BrowserPaneView {
            id: BrowserPaneId::PRIMARY,
            location,
            entries,
            listing_source: None,
            selected_paths,
            deepest_open_column_directory,
            expanded_directories,
            column_viewports,
            list_viewport: None,
            // 这些测试不排列表行流、图标格子，借一份不回收的空缓存就够。
            list_rows: Box::leak(Box::default()),
            icon_cells: Box::leak(Box::default()),
            column_placements: Box::leak(Box::default()),
            selection_summary: Box::leak(Box::default()),
            root_groups: Box::leak(Box::default()),
            icon_grid_viewport: crate::model::IconGridViewport::default(),
            view_mode: crate::model::BrowserViewMode::Columns,
            tabs: &[],
            active_tab_id: 0,
            address_editing: None,
            directory_collection_phase: crate::model::DirectoryCollectionPhase::Ready,
            file_drag: None,
        }
    }

    #[test]
    fn column_virtual_range_starts_rows_after_the_top_padding() {
        let geometry = ColumnGeometry::for_level(crate::config::ViewDensityLevel::DEFAULT);
        // 回归锚点：第 0 行紧贴上 padding，间隙在每个行槽底部。
        assert_eq!(geometry.entries_top_padding, 5.0);

        let first = column_virtual_range_for_viewport(
            10,
            geometry.entries_top_padding,
            geometry.entry_height,
            0,
            geometry,
        );
        assert_eq!((first.start, first.end), (0, 1));

        let second = column_virtual_range_for_viewport(
            10,
            geometry.entries_top_padding + geometry.entry_scroll_height,
            geometry.entry_height,
            0,
            geometry,
        );
        assert_eq!((second.start, second.end), (1, 2));
    }

    #[test]
    fn open_column_context_opens_child_column() {
        let current_dir = PathBuf::from("/workspace");
        let directory = current_dir.join("alpha");
        let entries = crate::model::DirectoryEntrySnapshot::from(vec![test_entry(
            directory.clone(),
            FileKind::Directory,
        )]);
        let selected_paths = crate::model::SelectedPaths::from(HashSet::from([directory.clone()]));
        let expanded_directories = HashMap::new();
        let column_viewports = HashMap::new();
        let location = BrowserLocation::Directory(current_dir.clone());
        let pane = test_pane_view(
            &location,
            &entries,
            Some(&directory),
            &selected_paths,
            Some(&directory),
            &expanded_directories,
            &column_viewports,
        );

        assert_eq!(
            column_directories_for_pane(pane),
            vec![current_dir, directory]
        );
    }

    #[test]
    fn selected_directory_without_open_column_context_does_not_open_child_column() {
        let current_dir = PathBuf::from("/workspace");
        let directory = current_dir.join("alpha");
        let entries = crate::model::DirectoryEntrySnapshot::from(vec![test_entry(
            directory.clone(),
            FileKind::Directory,
        )]);
        let selected_paths = crate::model::SelectedPaths::from(HashSet::from([directory.clone()]));
        let expanded_directories = HashMap::new();
        let column_viewports = HashMap::new();
        let location = BrowserLocation::Directory(current_dir.clone());
        let pane = test_pane_view(
            &location,
            &entries,
            Some(&directory),
            &selected_paths,
            None,
            &expanded_directories,
            &column_viewports,
        );

        assert_eq!(column_directories_for_pane(pane), vec![current_dir]);
    }

    #[test]
    fn multiple_selected_directories_do_not_open_child_column() {
        let current_dir = PathBuf::from("/workspace");
        let first = current_dir.join("alpha");
        let second = current_dir.join("beta");
        let entries = crate::model::DirectoryEntrySnapshot::from(vec![
            test_entry(first.clone(), FileKind::Directory),
            test_entry(second.clone(), FileKind::Directory),
        ]);
        let selected_paths =
            crate::model::SelectedPaths::from(HashSet::from([first, second.clone()]));
        let expanded_directories = HashMap::new();
        let column_viewports = HashMap::new();
        let location = BrowserLocation::Directory(current_dir.clone());
        let pane = test_pane_view(
            &location,
            &entries,
            Some(&second),
            &selected_paths,
            None,
            &expanded_directories,
            &column_viewports,
        );

        assert_eq!(column_directories_for_pane(pane), vec![current_dir]);
    }

    #[test]
    fn multi_selection_preserves_open_child_column() {
        let current_dir = PathBuf::from("/workspace");
        let open_directory = current_dir.join("project");
        let selected_file = current_dir.join("notes.txt");
        let entries = crate::model::DirectoryEntrySnapshot::from(vec![
            test_entry(open_directory.clone(), FileKind::Directory),
            test_entry(selected_file.clone(), FileKind::File),
        ]);
        let selected_paths = crate::model::SelectedPaths::from(HashSet::from([
            open_directory.clone(),
            selected_file.clone(),
        ]));
        let expanded_directories = HashMap::from([(
            open_directory.clone(),
            loaded_expanded_directory(Vec::new()),
        )]);
        let column_viewports = HashMap::new();
        let location = BrowserLocation::Directory(current_dir.clone());
        let pane = test_pane_view(
            &location,
            &entries,
            Some(&selected_file),
            &selected_paths,
            Some(&open_directory),
            &expanded_directories,
            &column_viewports,
        );

        assert_eq!(
            column_directories_for_pane(pane),
            vec![current_dir, open_directory]
        );
    }

    #[test]
    fn a_location_that_is_not_a_directory_has_no_column_chain() {
        let entries = crate::model::DirectoryEntrySnapshot::from(vec![test_entry(
            PathBuf::from("/origin/report.txt"),
            FileKind::File,
        )]);
        let selected_paths = crate::model::SelectedPaths::from(HashSet::new());
        let expanded_directories = HashMap::new();
        let column_viewports = HashMap::new();
        let pane = test_pane_view(
            &BrowserLocation::Trash,
            &entries,
            None,
            &selected_paths,
            None,
            &expanded_directories,
            &column_viewports,
        );

        assert!(column_directories_for_pane(pane).is_empty());
    }
}
