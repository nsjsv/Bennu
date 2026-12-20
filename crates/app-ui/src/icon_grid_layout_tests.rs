use std::path::PathBuf;

use super::*;
use crate::model::{
    BrowserPaneId, ExpandedDirectory, ExpandedDirectoryStatus, IconGridExpansionAnchor,
    IconGridExpansionContext, IconGridExpansionSessionId,
};
use crate::transfer_placeholder_view::root_grouping;
use file_core::{EntryMetadata, FileKind};
use tokio_util::sync::CancellationToken;

pub(super) fn entry(path: impl Into<PathBuf>, kind: FileKind) -> DirectoryEntry {
    DirectoryEntry::new(path.into(), kind, EntryMetadata::default(), false)
}

impl<'a> IconGridLayout<'a> {
    /// 无占位、未分组的布局构造:测试夹具统一入口(生产路径统一走
    /// with_root_transfer_placeholders,空占位且分组关闭时行为一致)。
    pub(crate) fn new(
        root_directory: &'a Path,
        root_entries: &'a [DirectoryEntry],
        viewport_width: f32,
        height_bound: f32,
        icon_edge: u32,
        expansion: Option<&'a IconGridExpansionState>,
    ) -> Self {
        Self::with_root_transfer_placeholders(
            Some(root_directory),
            root_entries,
            &[],
            TransferSortOptions {
                field: file_core::SortField::Name,
                direction: file_core::SortDirection::Ascending,
                directories_first: true,
            },
            &ExpandedTransferPlaceholderIndex::new(),
            viewport_width,
            height_bound,
            icon_edge,
            expansion,
            None,
        )
    }

    /// 分组开启的布局构造:按名字首字母划分根文件段(测试统一入口)。
    pub(crate) fn new_grouped_by_name_initial(
        root_directory: &'a Path,
        root_entries: &'a [DirectoryEntry],
        root_placeholders: &[TransferPlaceholder],
        direction: file_core::SortDirection,
        viewport_width: f32,
        height_bound: f32,
        icon_edge: u32,
        expansion: Option<&'a IconGridExpansionState>,
    ) -> Self {
        // 大小/日期维度才依赖元数据;名字维度用缺省元数据即可,划分键确定。
        let grouping = root_grouping::RootGrouping {
            mode: crate::model::FileGroupingMode::NameInitial,
            direction,
            language: crate::config::UiLanguage::English,
            now: std::time::SystemTime::UNIX_EPOCH,
        };
        Self::with_root_transfer_placeholders(
            Some(root_directory),
            root_entries,
            root_placeholders,
            TransferSortOptions {
                field: file_core::SortField::Name,
                direction,
                directories_first: true,
            },
            &ExpandedTransferPlaceholderIndex::new(),
            viewport_width,
            height_bound,
            icon_edge,
            expansion,
            Some(&grouping),
        )
    }
}

pub(super) fn files(directory: &str, count: usize) -> Vec<DirectoryEntry> {
    (0..count)
        .map(|index| entry(format!("{directory}/item-{index:03}"), FileKind::File))
        .collect()
}

pub(super) fn loaded(entries: Vec<DirectoryEntry>) -> ExpandedDirectory {
    ExpandedDirectory {
        entries: entries.into(),
        listing_source: None,
        status: ExpandedDirectoryStatus::Loaded,
        is_expanded: true,
        is_collapsing: false,
        animation_progress: 1.0,
        load_generation: 0,
        load_context: None,
        load_cancel: Some(CancellationToken::new()),
        directory_order_phase: crate::model::DirectoryOrderPhase::Ready {
            field: file_core::SortField::Name,
            direction: file_core::SortDirection::Ascending,
        },
    }
}

pub(super) fn anchor(parent: &str, path: &str, index: usize) -> IconGridExpansionAnchor {
    IconGridExpansionAnchor {
        parent_directory: PathBuf::from(parent),
        path: PathBuf::from(path),
        index,
    }
}

pub(super) fn expansion(root_entries: Vec<DirectoryEntry>) -> IconGridExpansionState {
    IconGridExpansionState::new(
        IconGridExpansionContext {
            pane_id: BrowserPaneId(1),
            current_dir: PathBuf::from("/workspace"),
            session_id: IconGridExpansionSessionId::new(1),
        },
        anchor("/workspace", "/workspace/root", 0),
        loaded(root_entries),
    )
}

#[test]
fn opening_band_does_not_schedule_thumbnail_entries() {
    let child = entry("/workspace/root/child.png", FileKind::File);
    let mut opening = loaded(vec![child.clone()]);
    opening.animation_progress = 0.5;
    let state = IconGridExpansionState::new(
        IconGridExpansionContext {
            pane_id: BrowserPaneId(1),
            current_dir: PathBuf::from("/workspace"),
            session_id: IconGridExpansionSessionId::new(1),
        },
        anchor("/workspace", "/workspace/root", 0),
        opening,
    );
    let root_entries = vec![entry("/workspace/root", FileKind::Directory)];
    let layout = IconGridLayout::new(
        Path::new("/workspace"),
        &root_entries,
        500.0,
        800.0,
        96,
        Some(&state),
    );
    let visible = layout.visible_entries(IconGridViewport {
        offset_y: 0.0,
        width: 500.0,
        height: 800.0,
    });

    assert!(visible
        .iter()
        .all(|visible| visible.entry.path() != child.path()));
}

#[test]
fn keyboard_navigation_crosses_from_root_row_into_expansion_panel() {
    let root_entries = vec![entry("/workspace/root", FileKind::Directory)];
    let state = expansion(vec![
        entry("/workspace/root/a", FileKind::File),
        entry("/workspace/root/b", FileKind::File),
    ]);
    let layout = IconGridLayout::new(
        Path::new("/workspace"),
        &root_entries,
        500.0,
        800.0,
        96,
        Some(&state),
    );

    let down = layout
        .keyboard_target(Some(Path::new("/workspace/root")), IconGridDirection::Down)
        .unwrap();
    assert_eq!(down.entry.path(), Path::new("/workspace/root/a"));
    assert_eq!(down.directory, Some(Path::new("/workspace/root")));
    let left = layout
        .keyboard_target(Some(down.entry.path()), IconGridDirection::Left)
        .unwrap();
    assert_eq!(left.entry.path(), Path::new("/workspace/root"));
}

#[test]
fn flat_layout_paths_and_membership_preserve_entry_identity() {
    let entries = files("/workspace", 4);
    let layout = IconGridLayout::new(Path::new("/workspace"), &entries, 500.0, 800.0, 96, None);

    assert_eq!(
        layout.interactive_entry_paths(),
        entries
            .iter()
            .map(|entry| entry.path().to_path_buf())
            .collect::<Vec<_>>()
    );
    let matching = layout.interactive_paths_matching(&[
        entries[1].path().to_path_buf(),
        entries[3].path().to_path_buf(),
        PathBuf::from("/workspace/missing"),
    ]);
    assert_eq!(matching.len(), 2);
    assert!(matching.contains(entries[1].path()));
    assert!(matching.contains(entries[3].path()));
}

#[test]
fn unmeasured_viewport_fallback_covers_window_bound() {
    // 未测量 viewport（从未滚动）时，初始窗口必须由窗口高度上界推导，
    // 而不是固定行数：30 条目目录在 600px 上界下只渲染可见窗口，
    // 上界足够覆盖全部内容时最后一行也必须出现。
    let entries = files("/workspace", 30);
    let layout = IconGridLayout::new(Path::new("/workspace"), &entries, 500.0, 600.0, 96, None);
    let visible = layout.visible_entries(IconGridViewport {
        offset_y: 0.0,
        width: 0.0,
        height: 0.0,
    });
    assert_eq!(visible.len(), 21);

    let full = IconGridLayout::new(Path::new("/workspace"), &entries, 500.0, 2600.0, 96, None);
    let all = full.visible_entries(IconGridViewport {
        offset_y: 0.0,
        width: 0.0,
        height: 0.0,
    });
    assert_eq!(all.len(), 30);
    assert_eq!(all.last().unwrap().entry.path(), entries[29].path());
}
