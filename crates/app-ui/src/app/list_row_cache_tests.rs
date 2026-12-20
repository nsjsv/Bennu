//! 列表行流按输入复用的不变量：输入没变拿到的是同一份；任何一项输入变了都重排，
//! 而且与清掉缓存从头排的一模一样。

use std::path::PathBuf;
use std::rc::Rc;

use file_core::{DirectoryEntry, EntryMetadata, FileKind, SortDirection, SortField};

use super::FileBrowser;
use crate::config;
use crate::model::{
    BrowserLocation, BrowserPaneId, DirectoryOrderPhase, ExpandedDirectory,
    ExpandedDirectoryStatus, FileGroupingMode,
};
use crate::thumbnail_cache::ColumnViewport;
use crate::transfer_placeholder_view::{list_row_layout, ListRowLayout};

const ROW_HEIGHT: f32 = 40.0;

fn entry(path: &str, kind: FileKind) -> DirectoryEntry {
    DirectoryEntry::new(PathBuf::from(path), kind, EntryMetadata::default(), false)
}

fn expanded(entries: Vec<DirectoryEntry>, animation_progress: f32) -> ExpandedDirectory {
    ExpandedDirectory {
        entries: entries.into(),
        listing_source: None,
        status: ExpandedDirectoryStatus::Loaded,
        is_expanded: true,
        is_collapsing: false,
        animation_progress,
        load_generation: 0,
        load_context: None,
        load_cancel: None,
        directory_order_phase: DirectoryOrderPhase::Ready {
            field: SortField::Name,
            direction: SortDirection::Ascending,
        },
    }
}

/// /workspace：project（展开到一半）、a.txt、m.txt。
fn browser() -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/workspace"));
    browser
        .tab_mut()
        .choose_view_mode(crate::model::BrowserViewMode::List);
    browser.tab_mut().entries = vec![
        entry("/workspace/project", FileKind::Directory),
        entry("/workspace/a.txt", FileKind::File),
        entry("/workspace/m.txt", FileKind::File),
    ]
    .into();
    browser.tab_mut().directory_collection_phase = crate::model::DirectoryCollectionPhase::Ready;
    browser.tab_mut().expanded_directories.insert(
        PathBuf::from("/workspace/project"),
        expanded(
            vec![entry("/workspace/project/main.rs", FileKind::File)],
            0.5,
        ),
    );
    browser
}

fn layout(browser: &FileBrowser) -> Rc<ListRowLayout> {
    list_row_layout(
        browser,
        browser.pane_view(BrowserPaneId::PRIMARY).unwrap(),
        ROW_HEIGHT,
    )
}

#[test]
fn unchanged_inputs_reuse_the_rows_already_laid_out() {
    let mut browser = browser();
    let before = layout(&browser);

    // 滚动、悬停、选中、可见行补上文件信息（没按大小、日期分组）都不改行流。
    browser.pane_mut().list_viewport = Some(ColumnViewport {
        offset_y: 120.0,
        height: 300.0,
    });
    let a = PathBuf::from("/workspace/a.txt");
    browser.hovered_entry = Some(a.clone());
    browser.tab_mut().selected_paths.insert(a.clone());
    browser.tab_mut().selected = Some(a);
    browser.entry_metadata_revision += 1;

    assert!(Rc::ptr_eq(&before, &layout(&browser)));
}

#[test]
fn entry_metadata_counts_only_when_grouping_reads_it() {
    // 按大小分组读条目里的大小：补上文件信息（快照不变）后分组键重算，换了键就重排；按名字分组的
    // 键不读文件信息，不重算也不重排。
    let mut browser = browser();
    browser.user_config.file_grouping = FileGroupingMode::Size;
    browser.compute_root_groups_now();
    let before = layout(&browser);

    browser.entry_metadata_revision += 1;
    browser.compute_root_groups_now();

    assert!(!Rc::ptr_eq(&before, &layout(&browser)));

    browser.user_config.file_grouping = FileGroupingMode::NameInitial;
    browser.compute_root_groups_now();
    let before = layout(&browser);
    browser.entry_metadata_revision += 1;
    browser.compute_root_groups_now();
    assert!(Rc::ptr_eq(&before, &layout(&browser)));
}

#[test]
fn row_height_change_lays_out_again() {
    let browser = browser();
    let pane = browser.pane_view(BrowserPaneId::PRIMARY).unwrap();
    let before = list_row_layout(&browser, pane, ROW_HEIGHT);

    let taller = list_row_layout(&browser, pane, ROW_HEIGHT + 10.0);

    assert!(!Rc::ptr_eq(&before, &taller));
    assert!(taller.content_height() > before.content_height());
}

