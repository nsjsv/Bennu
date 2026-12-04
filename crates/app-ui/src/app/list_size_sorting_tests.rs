use std::collections::HashSet;
use std::path::PathBuf;

use file_core::{DirectoryEntry, EntryMetadata, FileKind, SortDirection, SortField};

use super::FileBrowser;
use crate::config;
use crate::model::{
    BrowserPane, BrowserPaneId, BrowserPaneLayout, BrowserTab, BrowserViewMode, ExpandedDirectory,
    ExpandedDirectoryStatus, ListDirectorySizeDisplayMode, ListDirectorySummary, SplitAxis,
};

fn test_entry(path: PathBuf, kind: FileKind) -> DirectoryEntry {
    DirectoryEntry::new(path, kind, EntryMetadata::default(), false, false, false)
}

fn loaded_directory(entries: Vec<DirectoryEntry>) -> ExpandedDirectory {
    ExpandedDirectory {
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

fn pane_from_tab_for_test(pane_id: BrowserPaneId, mut tab: BrowserTab) -> BrowserPane {
    tab.directory_collection_phase = crate::model::DirectoryCollectionPhase::Ready;
    BrowserPane::new(pane_id, tab)
}

#[test]
fn recursive_size_sort_reorders_expanded_entries_and_inactive_pane() {
    let active_root = PathBuf::from("/workspace/active");
    let parent = active_root.join("parent");
    let child_large = parent.join("large");
    let child_small = parent.join("small");
    let inactive_root = PathBuf::from("/workspace/inactive");
    let inactive_large = inactive_root.join("wide");
    let inactive_small = inactive_root.join("narrow");
    let (mut browser, _) = FileBrowser::new(config::default_user_config());

    browser.user_config.list_directory_size_display_mode =
        ListDirectorySizeDisplayMode::RecursiveTotalSize;
    browser.options.sort_field = SortField::Size;
    browser.options.sort_direction = SortDirection::Ascending;

    let mut active_tab = BrowserTab::directory(0, active_root);
    active_tab.choose_view_mode(BrowserViewMode::List);
    active_tab.entries = vec![test_entry(parent.clone(), FileKind::Directory)].into();
    active_tab.expanded_directories.insert(
        parent.clone(),
        loaded_directory(vec![
            test_entry(child_large.clone(), FileKind::Directory),
            test_entry(child_small.clone(), FileKind::Directory),
        ]),
    );
    let mut inactive_tab = BrowserTab::directory(1, inactive_root.clone());
    inactive_tab.choose_view_mode(BrowserViewMode::List);
    inactive_tab.entries = vec![
        test_entry(inactive_large.clone(), FileKind::Directory),
        test_entry(inactive_small.clone(), FileKind::Directory),
    ]
    .into();
    inactive_tab.selected_paths.replace(HashSet::new());
    browser.pane_layout = BrowserPaneLayout::Split {
        axis: SplitAxis::Horizontal,
        first: BrowserPaneId::PRIMARY,
        second: BrowserPaneId(1),
        active: BrowserPaneId::PRIMARY,
        first_portion: 500,
    };
    browser.panes = vec![
        pane_from_tab_for_test(BrowserPaneId::PRIMARY, active_tab),
        pane_from_tab_for_test(BrowserPaneId(1), inactive_tab),
    ];

    for (path, size) in [
        (child_large.clone(), 200u64),
        (child_small.clone(), 100u64),
        (inactive_large.clone(), 300u64),
        (inactive_small.clone(), 50u64),
    ] {
        let request = browser
            .list_directory_summary_cache
            .start_request(path, true)
            .expect("summary request");
        drop(browser.accept_list_directory_summary(
            request,
            Ok(ListDirectorySummary {
                direct_child_count: 0,
                recursive_total_size: Some(crate::model::RecursiveTotalSize {
                    bytes: size,
                    complete: true,
                }),
            }),
        ));
    }

    assert_eq!(
        browser.tab().expanded_directories[&parent]
            .entries
            .iter()
            .map(|entry| entry.path().to_path_buf())
            .collect::<Vec<_>>(),
        vec![child_small, child_large]
    );
    assert_eq!(
        browser
            .pane_by_id(BrowserPaneId(1))
            .expect("inactive pane")
            .tab()
            .entries
            .iter()
            .map(|entry| entry.path().to_path_buf())
            .collect::<Vec<_>>(),
        vec![inactive_small, inactive_large]
    );
}

/// 文件夹大小一个个算出来时只挪那一个文件夹：每一步之后的顺序和按显示的大小整表重排一样（大小相同的、
/// 还不知道的都有，文件夹在文件前面）。
#[test]
fn folders_moved_one_by_one_match_a_full_resort() {
    let root = PathBuf::from("/workspace/folders");
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.user_config.list_directory_size_display_mode =
        ListDirectorySizeDisplayMode::RecursiveTotalSize;
    browser.options.sort_field = SortField::Size;
    browser.options.sort_direction = SortDirection::Descending;
    let mut tab = BrowserTab::directory(0, root.clone());
    tab.choose_view_mode(BrowserViewMode::List);
    let mut entries = (0..40)
        .map(|index| test_entry(root.join(format!("folder-{index:02}")), FileKind::Directory))
        .collect::<Vec<_>>();
    entries
        .extend((0..5).map(|index| test_entry(root.join(format!("file-{index}")), FileKind::File)));
    tab.entries = entries.into();
    browser.panes = vec![pane_from_tab_for_test(BrowserPaneId::PRIMARY, tab)];
    browser.resort_all_by_folder_sizes_now();

    let order = |browser: &FileBrowser| {
        browser
            .tab()
            .entries
            .iter()
            .map(|entry| entry.path().to_path_buf())
            .collect::<Vec<_>>()
    };
    let mut seed = 0x1234_5678_9ABC_DEF1_u64;
    let mut random = |bound: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % bound
    };
    for _ in 0..80 {
        let folder = root.join(format!("folder-{:02}", random(40)));
        // 同一个文件夹再算一次（里面有了变化）。
        browser.invalidate_list_directory_summary(&folder);
        let request = browser
            .list_directory_summary_cache
            .start_request(folder, true)
            .expect("summary request");
        drop(browser.accept_list_directory_summary(
            request,
            Ok(ListDirectorySummary {
                direct_child_count: 0,
                recursive_total_size: Some(crate::model::RecursiveTotalSize {
                    bytes: random(6) * 100,
                    complete: true,
                }),
            }),
        ));
        let moved = order(&browser);
        browser.resort_all_by_folder_sizes_now();
        assert_eq!(moved, order(&browser));
    }
}
