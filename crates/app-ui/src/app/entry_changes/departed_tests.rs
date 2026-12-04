//! 监听到的删除、改名：没了的文件夹在标签里的一切（选择、多栏链也就是面包屑、它下面的展开目录）
//! 跟着没了，和自己的移动任务完成时一样。

use std::path::{Path, PathBuf};

use file_core::{
    discover_directory_with_progress, DirectoryDiscovery, ResolvedEntryChange, ScanOptions,
};
use tokio_util::sync::CancellationToken;

use super::super::FileBrowser;
use crate::config;
use crate::model::{BrowserLocation, DirectoryCollectionPhase, ExpandedDirectory};

async fn discovery_for(path: &Path) -> DirectoryDiscovery {
    discover_directory_with_progress(
        path,
        ScanOptions::default(),
        CancellationToken::new(),
        |_| {},
    )
    .await
    .unwrap()
}

async fn loaded(path: &Path) -> ExpandedDirectory {
    let discovery = discovery_for(path).await;
    ExpandedDirectory {
        entries: crate::model::PrebuiltDirectoryDiscovery::build(discovery.clone()).display_entries,
        listing_source: Some(crate::model::PrebuiltDirectoryDiscovery::build(discovery).source),
        status: crate::model::ExpandedDirectoryStatus::Loaded,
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

/// 多栏：根 → photos → trip 三栏都开着，选中 trip（面包屑停在 trip）。
async fn columns_open_down_to_trip(root: &Path) -> FileBrowser {
    let photos = root.join("photos");
    let trip = photos.join("trip");
    std::fs::create_dir_all(trip.join("day1")).unwrap();
    std::fs::write(root.join("notes.txt"), b"n").unwrap();
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let tab = browser.tab_mut();
    tab.location = BrowserLocation::Directory(root.to_path_buf());
    let listing = crate::model::PrebuiltDirectoryDiscovery::build(discovery_for(root).await);
    tab.listing_source = Some(listing.source);
    tab.directory_collection_phase = DirectoryCollectionPhase::Ready;
    tab.entries = listing.display_entries.into();
    tab.expanded_directories
        .insert(photos.clone(), loaded(&photos).await);
    tab.expanded_directories
        .insert(trip.clone(), loaded(&trip).await);
    tab.deepest_open_column_directory = Some(trip.clone());
    tab.selected = Some(trip.clone());
    tab.selected_paths.insert(trip);
    browser
}

fn expanded_paths(browser: &FileBrowser) -> Vec<PathBuf> {
    let mut paths = browser
        .tab()
        .expanded_directories
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    paths.sort();
    paths
}

#[tokio::test]
async fn a_folder_deleted_from_the_first_column_closes_its_columns() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    let mut browser = columns_open_down_to_trip(root).await;

    std::fs::remove_dir_all(root.join("photos")).unwrap();
    let change = ResolvedEntryChange::Removed {
        path: root.join("photos"),
    };
    assert!(browser.apply_entry_changes(root, &[change]).is_some());

    let tab = browser.tab();
    assert_eq!(tab.deepest_open_column_directory, None);
    assert!(expanded_paths(&browser).is_empty());
    assert_eq!(tab.selected, None);
    assert!(tab.selected_paths.is_empty());
}

#[tokio::test]
async fn a_folder_renamed_away_in_a_parent_column_takes_the_breadcrumb_back() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    let photos = root.join("photos");
    let mut browser = columns_open_down_to_trip(root).await;

    std::fs::rename(photos.join("trip"), photos.join("holiday")).unwrap();
    let renamed_to = discovery_for(&photos)
        .await
        .entries
        .iter()
        .find(|entry| entry.path() == photos.join("holiday"))
        .cloned()
        .unwrap();
    let change = ResolvedEntryChange::Renamed {
        from: photos.join("trip"),
        to: renamed_to,
    };
    assert!(browser.apply_entry_changes(&photos, &[change]).is_some());

    let tab = browser.tab();
    assert_eq!(tab.deepest_open_column_directory, Some(photos.clone()));
    assert_eq!(expanded_paths(&browser), [photos]);
    assert_eq!(tab.selected, None);
    assert!(tab.selected_paths.is_empty());
}
