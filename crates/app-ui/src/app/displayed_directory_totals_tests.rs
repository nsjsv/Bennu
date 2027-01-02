//! 状态栏的当前目录统计由显示着的条目求和：文件信息补齐前显示 "-"，补齐后是可见文件的总大小；
//! 不显示隐藏文件时隐藏条目数取扫描时见到的；多栏取最深那一栏；目录变化后只在内存里重算。

use std::path::Path;

use file_core::{
    discover_directory_with_progress, resolve_directory_metadata, DirectoryDiscovery,
    DirectoryEntry, DirectoryMetadataRequest, DirectoryMetadataRequirement, EntryMetadata,
    FileKind, ScanOptions,
};
use tokio_util::sync::CancellationToken;

use super::FileBrowser;
use crate::model::{
    BrowserLocation, BrowserViewMode, DirectoryOrderPhase, ExpandedDirectory,
    ExpandedDirectoryStatus,
};

async fn discover(path: &Path) -> DirectoryDiscovery {
    discover_directory_with_progress(
        path,
        ScanOptions::default(),
        CancellationToken::new(),
        |_| {},
    )
    .await
    .unwrap()
}

async fn resolve_all(discovery: &DirectoryDiscovery) {
    resolve_directory_metadata(
        discovery.metadata_resolver.clone(),
        DirectoryMetadataRequest {
            request_generation: 0,
            requirement: DirectoryMetadataRequirement::Filesystem,
            targets: discovery
                .entries
                .iter()
                .map(file_core::DiscoveredDirectoryEntry::display_entry)
                .collect(),
        },
        CancellationToken::new(),
    )
    .await
    .unwrap();
}

/// 一个目录：a.txt（3 字节）、b.txt（5 字节）、文件夹 sub、隐藏文件 .h（7 字节）。
fn write_fixture(path: &Path) {
    std::fs::write(path.join("a.txt"), b"aaa").unwrap();
    std::fs::write(path.join("b.txt"), b"bbbbb").unwrap();
    std::fs::create_dir(path.join("sub")).unwrap();
    std::fs::write(path.join(".h"), b"hhhhhhh").unwrap();
}

fn browser_showing(path: &Path, discovery: DirectoryDiscovery) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.tab_mut().choose_view_mode(BrowserViewMode::Icons);
    browser.tab_mut().location = BrowserLocation::Directory(path.to_path_buf());
    let request = browser.next_directory_load_request(path.to_path_buf());
    drop(browser.accept_directory_discovery(
        request,
        crate::model::PrebuiltDirectoryDiscovery::build(discovery),
    ));
    browser
}

/// 展开 `folder`（多栏里是打开它那一栏），已经读完了。
fn unfold(browser: &mut FileBrowser, folder: &Path, discovery: DirectoryDiscovery) {
    let listing = crate::model::PrebuiltDirectoryDiscovery::build(discovery);
    browser.tab_mut().expanded_directories.insert(
        folder.to_path_buf(),
        ExpandedDirectory {
            entries: listing.display_entries,
            listing_source: Some(listing.source),
            status: ExpandedDirectoryStatus::Loaded,
            load_generation: 0,
            load_cancel: None,
            directory_order_phase: DirectoryOrderPhase::Ready {
                field: file_core::SortField::Name,
                direction: file_core::SortDirection::Ascending,
            },
        },
    );
}

/// 状态栏显示的（统计在后台数，这里当场数完再看）。
fn status(browser: &mut FileBrowser) -> (Option<u64>, Option<usize>) {
    browser.count_directory_totals_now();
    let entry = browser.pane_status_strip_entries()[0];
    (
        entry.visible_files_total_size_bytes,
        entry.hidden_entry_count,
    )
}

#[tokio::test]
async fn totals_wait_for_every_file_size_then_sum_the_visible_files() {
    let directory = tempfile::tempdir().unwrap();
    write_fixture(directory.path());
    let discovery = discover(directory.path()).await;
    let mut browser = browser_showing(directory.path(), discovery.clone());

    // 文件信息还在补：总大小未知；隐藏文件不显示，个数是扫描时见到的。
    assert_eq!(status(&mut browser), (None, Some(1)));

    resolve_all(&discovery).await;
    // 补信息的结果作为消息到达时文件信息版本号加一（`accept_directory_metadata_resolution`）。
    browser.entry_metadata_revision += 1;
    assert_eq!(status(&mut browser), (Some(3 + 5), Some(1)));
}

/// 多栏里选中一个压缩包，最深的那一栏是它里面；列表里有展开的文件夹，选中的可能在它里面：一共多大和选中的比不着，
/// 不写。
#[tokio::test]
async fn the_total_is_left_out_when_what_is_chosen_lies_outside_the_folder_shown() {
    let directory = tempfile::tempdir().unwrap();
    write_fixture(directory.path());
    let discovery = discover(directory.path()).await;
    resolve_all(&discovery).await;
    let mut browser = browser_showing(directory.path(), discovery);
    browser
        .tab_mut()
        .selected_paths
        .extend([directory.path().join("a.txt")]);
    assert_eq!(status(&mut browser).0, Some(3 + 5));
    browser.tab_mut().selected_paths = [directory.path().to_path_buf()].into_iter().collect();
    assert_eq!(status(&mut browser).0, None);

    let sub = directory.path().join("sub");
    std::fs::write(sub.join("large.bin"), [0; 50]).unwrap();
    let inside = discover(&sub).await;
    resolve_all(&inside).await;
    let tab = browser.tab_mut();
    tab.choose_view_mode(BrowserViewMode::List);
    tab.selected_paths = [sub.join("large.bin")].into_iter().collect();
    unfold(&mut browser, &sub, inside);
    assert_eq!(status(&mut browser).0, None);
    browser.tab_mut().selected_paths.clear();
    assert_eq!(status(&mut browser).0, Some(3 + 5), "没选时照样写一共多大");
}

/// 底栏的选中统计按输入记住：选中文件的大小还没补齐时跟着文件信息版本号重算。
#[tokio::test]
async fn the_selection_total_follows_sizes_as_they_arrive() {
    let directory = tempfile::tempdir().unwrap();
    write_fixture(directory.path());
    let discovery = discover(directory.path()).await;
    let mut browser = browser_showing(directory.path(), discovery.clone());
    browser.tab_mut().selected_paths.extend([
        directory.path().join("a.txt"),
        directory.path().join("b.txt"),
    ]);
    let selected_bytes = |browser: &FileBrowser| {
        browser.pane_status_strip_entries()[0]
            .selection
            .map(|selection| selection.file_total_bytes)
    };
    assert_eq!(selected_bytes(&browser), Some(0));

    resolve_all(&discovery).await;
    browser.entry_metadata_revision += 1;
    assert_eq!(selected_bytes(&browser), Some(3 + 5));
}

#[tokio::test]
async fn shown_hidden_files_count_in_the_total() {
    let directory = tempfile::tempdir().unwrap();
    write_fixture(directory.path());
    let discovery = discover_directory_with_progress(
        directory.path(),
        ScanOptions {
            include_hidden: true,
            ..ScanOptions::default()
        },
        CancellationToken::new(),
        |_| {},
    )
    .await
    .unwrap();
    resolve_all(&discovery).await;
    let mut browser = browser_showing(directory.path(), discovery);
    browser.user_config.show_hidden_files = true;

    assert_eq!(status(&mut browser), (Some(3 + 5 + 7), Some(1)));
}

/// 目录里新增文件（监视到的条目自带文件信息）：总大小跟着变，不用再读盘。
#[tokio::test]
async fn an_added_file_changes_the_total_without_reading_the_directory_again() {
    let directory = tempfile::tempdir().unwrap();
    write_fixture(directory.path());
    let discovery = discover(directory.path()).await;
    resolve_all(&discovery).await;
    let mut browser = browser_showing(directory.path(), discovery);
    assert_eq!(status(&mut browser).0, Some(8));

    browser
        .tab_mut()
        .entries
        .make_mut()
        .push(DirectoryEntry::new(
            directory.path().join("c.txt"),
            FileKind::File,
            EntryMetadata {
                len: 100,
                ..EntryMetadata::default()
            },
            false,
        ));

    assert_eq!(status(&mut browser).0, Some(108));
}

/// 多栏模式下「当前目录」与地址栏同源：最深打开的那一栏，而非栏浏览根。
#[tokio::test]
async fn columns_report_the_deepest_open_column() {
    let root = tempfile::tempdir().unwrap();
    write_fixture(root.path());
    let column = root.path().join("sub");
    std::fs::write(column.join("inner.bin"), [0_u8; 256]).unwrap();
    let root_discovery = discover(root.path()).await;
    let column_discovery = discover(&column).await;
    resolve_all(&root_discovery).await;
    resolve_all(&column_discovery).await;
    let mut browser = browser_showing(root.path(), root_discovery);
    browser.tab_mut().choose_view_mode(BrowserViewMode::Columns);
    browser.tab_mut().deepest_open_column_directory = Some(column.clone());
    unfold(&mut browser, &column, column_discovery);

    assert_eq!(status(&mut browser), (Some(256), Some(0)));
}

/// 按大小、修改时间排序要等全部条目（文件夹也算）的文件信息：图标、分栏视图也得有人去要，
/// 原来只有列表视图要，别的视图顺序一直停在「等文件信息」。
#[tokio::test]
async fn size_order_in_icon_view_demands_every_entry() {
    let directory = tempfile::tempdir().unwrap();
    write_fixture(directory.path());
    let options = ScanOptions {
        sort_field: file_core::SortField::Size,
        ..ScanOptions::default()
    };
    let discovery = discover_directory_with_progress(
        directory.path(),
        options.clone(),
        CancellationToken::new(),
        |_| {},
    )
    .await
    .unwrap();
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.options = options;
    browser.tab_mut().choose_view_mode(BrowserViewMode::Icons);
    browser.tab_mut().location = BrowserLocation::Directory(directory.path().to_path_buf());
    let request = browser.next_directory_load_request(directory.path().to_path_buf());
    drop(browser.accept_directory_discovery(
        request,
        crate::model::PrebuiltDirectoryDiscovery::build(discovery.clone()),
    ));

    let demanded = browser
        .directory_metadata_in_flight
        .whole_listings()
        .map(|(_, requirement, scope)| (requirement, scope))
        .collect::<Vec<_>>();
    assert_eq!(
        demanded,
        [(
            DirectoryMetadataRequirement::Filesystem,
            crate::commands::ListingScope::Everything
        )]
    );
}
