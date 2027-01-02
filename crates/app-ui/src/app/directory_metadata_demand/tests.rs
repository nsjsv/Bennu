use std::path::PathBuf;

use crate::model::BrowserLocation;
use file_core::{
    discover_directory_with_progress, resolve_directory_metadata, DirectoryMetadataRequest,
    ScanOptions, SortDirection, SortField,
};
use tokio_util::sync::CancellationToken;

use super::*;

/// 后台重排在测试里当场做：和真的一样先问要不要排，排好再交回去。
fn finish_resort(
    browser: &mut FileBrowser,
    context: &DirectoryMetadataLoadContext,
    request_generation: u64,
) {
    let (request, entries, order) = browser
        .metadata_resort(context, request_generation)
        .expect("the listing waits for this request");
    drop(browser.accept_listing_resorted(
        request.clone(),
        crate::commands::resorted_listing(&entries, &order, request.reason),
    ));
}

/// 扫描结果里这几个下标的条目（补信息请求直接带条目）。
fn scanned_entries(
    discovery: &file_core::DirectoryDiscovery,
    ids: &[usize],
) -> Vec<DirectoryEntry> {
    ids.iter()
        .map(|id| discovery.entries[*id].display_entry())
        .collect()
}

/// 根层列表里编号是这些的条目。
fn root_entries_numbered(browser: &FileBrowser, ids: &[usize]) -> Vec<DirectoryEntry> {
    ids.iter()
        .filter_map(|id| {
            browser
                .tab()
                .entries
                .iter()
                .find(|entry| entry.discovery_index() == Some(*id))
                .cloned()
        })
        .collect()
}

async fn discovered_fixture(
    entry_count: usize,
    options: ScanOptions,
) -> (tempfile::TempDir, file_core::DirectoryDiscovery) {
    let directory = tempfile::tempdir().unwrap();
    for index in 0..entry_count {
        std::fs::write(directory.path().join(format!("file-{index:04}.dat")), []).unwrap();
    }
    let discovery = discover_directory_with_progress(
        directory.path(),
        options,
        CancellationToken::new(),
        |_| {},
    )
    .await
    .unwrap();
    (directory, discovery)
}

/// 全是子文件夹的目录：状态栏的总大小只要文件，这里只剩按可见行的请求，测得到它的规则。
async fn discovered_folders_fixture(
    entry_count: usize,
    options: ScanOptions,
) -> (tempfile::TempDir, file_core::DirectoryDiscovery) {
    let directory = tempfile::tempdir().unwrap();
    for index in 0..entry_count {
        std::fs::create_dir(directory.path().join(format!("folder-{index:04}"))).unwrap();
    }
    let discovery = discover_directory_with_progress(
        directory.path(),
        options,
        CancellationToken::new(),
        |_| {},
    )
    .await
    .unwrap();
    (directory, discovery)
}

#[tokio::test]
async fn visible_metadata_demand_is_bounded_and_deduplicated() {
    let options = ScanOptions::default();
    let (directory, discovery) = discovered_folders_fixture(300, options.clone()).await;
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.tab_mut().choose_view_mode(BrowserViewMode::List);
    browser.options = options;
    browser.tab_mut().location = BrowserLocation::Directory(directory.path().to_path_buf());
    let request = browser.next_directory_load_request(directory.path().to_path_buf());

    drop(browser.accept_directory_discovery(
        request,
        crate::model::PrebuiltDirectoryDiscovery::build(discovery),
    ));
    let first_demand_count = browser.directory_metadata_in_flight.len();
    assert!(first_demand_count > 0);
    assert!(first_demand_count < 300);

    drop(browser.schedule_visible_directory_metadata(BrowserPaneId::PRIMARY, None));
    assert_eq!(
        browser.directory_metadata_in_flight.len(),
        first_demand_count
    );
}

/// 状态栏的总大小要当前目录每个文件的大小：整份列表一起要一次（缺哪些在后台挑），之后不重复要，
/// 也不给每个条目记在补。
#[tokio::test]
async fn every_file_size_of_the_displayed_directory_is_demanded_once() {
    let options = ScanOptions::default();
    let (directory, discovery) = discovered_fixture(300, options.clone()).await;
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.tab_mut().choose_view_mode(BrowserViewMode::Icons);
    browser.options = options;
    browser.tab_mut().location = BrowserLocation::Directory(directory.path().to_path_buf());
    let request = browser.next_directory_load_request(directory.path().to_path_buf());

    drop(browser.accept_directory_discovery(
        request,
        crate::model::PrebuiltDirectoryDiscovery::build(discovery),
    ));
    // 状态栏统计在后台数；数出来还有文件大小不知道才要整份列表。
    browser.count_directory_totals_now();
    let whole_listings = |browser: &FileBrowser| {
        browser
            .directory_metadata_in_flight
            .whole_listings()
            .map(|(_, requirement, scope)| (requirement, scope))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        whole_listings(&browser),
        [(
            DirectoryMetadataRequirement::Filesystem,
            ListingScope::Files
        )]
    );
    assert_eq!(browser.directory_metadata_in_flight.len(), 0);

    drop(browser.schedule_visible_directory_metadata(BrowserPaneId::PRIMARY, None));
    assert_eq!(whole_listings(&browser).len(), 1);
}

#[tokio::test]
async fn size_sort_demands_every_discovered_entry_once() {
    let options = ScanOptions {
        sort_field: SortField::Size,
        sort_direction: SortDirection::Ascending,
        ..ScanOptions::default()
    };
    let (directory, discovery) = discovered_fixture(300, options.clone()).await;
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.tab_mut().choose_view_mode(BrowserViewMode::List);
    browser.options = options;
    browser.tab_mut().location = BrowserLocation::Directory(directory.path().to_path_buf());
    let request = browser.next_directory_load_request(directory.path().to_path_buf());

    drop(browser.accept_directory_discovery(
        request,
        crate::model::PrebuiltDirectoryDiscovery::build(discovery),
    ));

    let whole_listings = browser
        .directory_metadata_in_flight
        .whole_listings()
        .collect::<Vec<_>>();
    assert_eq!(whole_listings.len(), 1);
    let (context, requirement, scope) = whole_listings[0];
    assert_eq!(requirement, DirectoryMetadataRequirement::Filesystem);
    assert_eq!(scope, ListingScope::Everything);
    assert!(matches!(
        context,
        DirectoryMetadataLoadContext::Root {
            collection_generation,
            ..
        } if *collection_generation == browser.pane().directory_load_generation
    ));
}

#[tokio::test]
async fn empty_size_sort_is_ready_without_metadata_request() {
    let options = ScanOptions {
        sort_field: SortField::Size,
        sort_direction: SortDirection::Ascending,
        ..ScanOptions::default()
    };
    let (directory, discovery) = discovered_fixture(0, options.clone()).await;
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.tab_mut().choose_view_mode(BrowserViewMode::List);
    browser.options = options;
    browser.tab_mut().location = BrowserLocation::Directory(directory.path().to_path_buf());
    let request = browser.next_directory_load_request(directory.path().to_path_buf());

    drop(browser.accept_directory_discovery(
        request,
        crate::model::PrebuiltDirectoryDiscovery::build(discovery),
    ));

    assert_eq!(
        browser.tab().directory_collection_phase,
        crate::model::DirectoryCollectionPhase::Ready
    );
    assert!(browser.tab().directory_order_phase.is_ready());
    assert!(browser.directory_metadata_in_flight.is_empty());
}

#[tokio::test]
async fn size_sort_waits_for_metadata_before_committing_order() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("a-large.dat"), vec![0_u8; 100]).unwrap();
    std::fs::write(directory.path().join("z-small.dat"), [0_u8]).unwrap();
    let options = ScanOptions {
        sort_field: SortField::Size,
        sort_direction: SortDirection::Ascending,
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
    let resolver = discovery.metadata_resolver.clone();
    resolve_directory_metadata(
        resolver.clone(),
        DirectoryMetadataRequest {
            request_generation: 98,
            requirement: DirectoryMetadataRequirement::Filesystem,
            targets: scanned_entries(&discovery, &[0]),
        },
        CancellationToken::new(),
    )
    .await
    .unwrap();
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.tab_mut().choose_view_mode(BrowserViewMode::List);
    browser.options = options;
    browser.tab_mut().location = BrowserLocation::Directory(directory.path().to_path_buf());
    let load_request = browser.next_directory_load_request(directory.path().to_path_buf());
    let collection_generation = load_request.generation;

    drop(browser.accept_directory_discovery(
        load_request,
        crate::model::PrebuiltDirectoryDiscovery::build(discovery),
    ));
    assert_eq!(
        browser.tab().directory_collection_phase,
        crate::model::DirectoryCollectionPhase::Ready
    );
    let crate::model::DirectoryOrderPhase::WaitingForMetadata {
        request_generation, ..
    } = browser.tab().directory_order_phase
    else {
        panic!("size order must wait for metadata");
    };
    let targets = vec![0, 1];
    let stale_request_generation = request_generation + 1;
    let stale_resolution = resolve_directory_metadata(
        resolver.clone(),
        DirectoryMetadataRequest {
            request_generation: stale_request_generation,
            requirement: DirectoryMetadataRequirement::Filesystem,
            targets: root_entries_numbered(&browser, &targets),
        },
        CancellationToken::new(),
    )
    .await
    .unwrap();
    drop(browser.accept_directory_metadata_resolution(
        DirectoryMetadataLoadRequest {
            context: DirectoryMetadataLoadContext::Root {
                pane_id: BrowserPaneId::PRIMARY,
                path: directory.path().to_path_buf(),
                collection_generation,
            },
            request_generation: stale_request_generation,
            requirement: DirectoryMetadataRequirement::Filesystem,
            targets: targets.clone(),
        },
        Ok(stale_resolution),
    ));
    assert!(matches!(
        browser.tab().directory_order_phase,
        crate::model::DirectoryOrderPhase::WaitingForMetadata {
            request_generation: expected,
            ..
        } if expected == request_generation
    ));

    let resolution = resolve_directory_metadata(
        resolver,
        DirectoryMetadataRequest {
            request_generation,
            requirement: DirectoryMetadataRequirement::Filesystem,
            targets: root_entries_numbered(&browser, &targets),
        },
        CancellationToken::new(),
    )
    .await
    .unwrap();

    drop(browser.accept_directory_metadata_resolution(
        DirectoryMetadataLoadRequest {
            context: DirectoryMetadataLoadContext::Root {
                pane_id: BrowserPaneId::PRIMARY,
                path: directory.path().to_path_buf(),
                collection_generation,
            },
            request_generation,
            requirement: DirectoryMetadataRequirement::Filesystem,
            targets,
        },
        Ok(resolution),
    ));
    finish_resort(
        &mut browser,
        &DirectoryMetadataLoadContext::Root {
            pane_id: BrowserPaneId::PRIMARY,
            path: directory.path().to_path_buf(),
            collection_generation,
        },
        request_generation,
    );

    assert!(browser.tab().directory_order_phase.is_ready());
    assert_eq!(
        browser
            .tab()
            .entries
            .iter()
            .map(|entry| entry.name().to_string_lossy().into_owned())
            .collect::<Vec<_>>(),
        ["z-small.dat", "a-large.dat"]
    );
}

#[tokio::test]
async fn stale_metadata_completion_cannot_change_new_collection_phase() {
    let options = ScanOptions::default();
    let (directory, discovery) = discovered_fixture(1, options.clone()).await;
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.tab_mut().choose_view_mode(BrowserViewMode::List);
    browser.options = options;
    browser.tab_mut().location = BrowserLocation::Directory(directory.path().to_path_buf());
    let load_request = browser.next_directory_load_request(directory.path().to_path_buf());
    let stale_collection_generation = load_request.generation;
    drop(browser.accept_directory_discovery(
        load_request,
        crate::model::PrebuiltDirectoryDiscovery::build(discovery),
    ));

    let replacement = directory.path().join("replacement");
    std::fs::create_dir(&replacement).unwrap();
    browser.tab_mut().location = BrowserLocation::Directory(replacement.clone());
    browser.tab_mut().directory_collection_phase =
        crate::model::DirectoryCollectionPhase::Discovering;
    let _ = browser.next_directory_load_request(replacement);
    drop(browser.accept_directory_metadata_resolution(
        DirectoryMetadataLoadRequest {
            context: DirectoryMetadataLoadContext::Root {
                pane_id: BrowserPaneId::PRIMARY,
                path: directory.path().to_path_buf(),
                collection_generation: stale_collection_generation,
            },
            request_generation: 1,
            requirement: DirectoryMetadataRequirement::Filesystem,
            targets: vec![0],
        },
        Ok(file_core::DirectoryMetadataResolution {
            request_generation: 1,
            requirement: DirectoryMetadataRequirement::Filesystem,
            requested_targets: 1,
            resolved_targets: 1,
            warnings: Vec::new(),
            filesystem_calls: 1,
            user_name_lookups: 0,
            group_name_lookups: 0,
            identity_worker_runs: 0,
        }),
    ));

    assert_eq!(
        browser.tab().directory_collection_phase,
        crate::model::DirectoryCollectionPhase::Discovering
    );
    assert!(browser.tab().listing_source.is_none());
}

#[tokio::test]
async fn owner_column_requests_identity_names_without_offscreen_filesystem_demand() {
    let options = ScanOptions::default();
    let (directory, discovery) = discovered_folders_fixture(2, options.clone()).await;
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.tab_mut().choose_view_mode(BrowserViewMode::List);
    browser.options = options;
    browser.tab_mut().location = BrowserLocation::Directory(directory.path().to_path_buf());
    for column in [
        ListColumnKind::Modified,
        ListColumnKind::Size,
        ListColumnKind::Permissions,
        ListColumnKind::Accessed,
        ListColumnKind::Created,
    ] {
        browser
            .user_config
            .list_view_preferences
            .set_column_visible(column, false);
    }
    browser
        .user_config
        .list_view_preferences
        .set_column_visible(ListColumnKind::Owner, true);
    let load_request = browser.next_directory_load_request(directory.path().to_path_buf());
    drop(browser.accept_directory_discovery(
        load_request,
        crate::model::PrebuiltDirectoryDiscovery::build(discovery),
    ));

    drop(browser.schedule_visible_directory_metadata(BrowserPaneId::PRIMARY, None));

    assert!(!browser
        .directory_metadata_in_flight
        .iter()
        .any(|key| key.requirement == DirectoryMetadataRequirement::Filesystem));
    assert!(browser
        .directory_metadata_in_flight
        .iter()
        .any(|key| key.requirement == DirectoryMetadataRequirement::IdentityNames));
}

#[tokio::test]
async fn switching_to_list_demands_visible_rows_despite_stale_shared_viewport() {
    let options = ScanOptions::default();
    let (directory, discovery) = discovered_folders_fixture(2, options.clone()).await;
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.tab_mut().choose_view_mode(BrowserViewMode::Columns);
    browser.options = options;
    browser.tab_mut().location = BrowserLocation::Directory(directory.path().to_path_buf());
    let load_request = browser.next_directory_load_request(directory.path().to_path_buf());
    drop(browser.accept_directory_discovery(
        load_request,
        crate::model::PrebuiltDirectoryDiscovery::build(discovery),
    ));
    // Columns 模式下目录加载不产生 List filesystem demand
    assert!(!browser
        .directory_metadata_in_flight
        .iter()
        .any(|key| key.requirement == DirectoryMetadataRequirement::Filesystem));

    // 列表与多栏共用 column_viewports 键位:这里预置多栏当前列滚到
    // 很深处的旧记录。切换后列表从顶部开始,demand 必须按列表真实
    // 起始视口取范围,而不是沿用该记录(否则首屏行日期一直显示 "-")。
    browser.pane_mut().column_viewports.insert(
        directory.path().to_path_buf(),
        ColumnViewport {
            offset_y: 100_000.0,
            height: 600.0,
        },
    );

    drop(browser.select_browser_view_mode(BrowserPaneId::PRIMARY, BrowserViewMode::List));

    assert!(browser.directory_metadata_in_flight.iter().any(|key| {
        key.requirement == DirectoryMetadataRequirement::Filesystem
            && matches!(key.context, DirectoryMetadataLoadContext::Root { .. })
            && key.index == 0
    }));
}

#[tokio::test]
async fn expanded_metadata_uses_its_own_discovery_owner() {
    let root = tempfile::tempdir().unwrap();
    let expanded_path = root.path().join("expanded");
    std::fs::create_dir(&expanded_path).unwrap();
    std::fs::write(expanded_path.join("child.dat"), vec![0_u8; 100]).unwrap();
    let root_discovery = discover_directory_with_progress(
        root.path(),
        ScanOptions::default(),
        CancellationToken::new(),
        |_| {},
    )
    .await
    .unwrap();
    let expanded_discovery = discover_directory_with_progress(
        &expanded_path,
        ScanOptions::default(),
        CancellationToken::new(),
        |_| {},
    )
    .await
    .unwrap();
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.tab_mut().choose_view_mode(BrowserViewMode::List);
    browser.tab_mut().location = BrowserLocation::Directory(root.path().to_path_buf());
    let load_request = browser.next_directory_load_request(root.path().to_path_buf());
    drop(browser.accept_directory_discovery(
        load_request,
        crate::model::PrebuiltDirectoryDiscovery::build(root_discovery),
    ));
    let expanded_listing =
        crate::model::PrebuiltDirectoryDiscovery::build(expanded_discovery.clone());
    browser.tab_mut().expanded_directories.insert(
        expanded_path.clone(),
        crate::model::ExpandedDirectory {
            entries: expanded_listing.display_entries,
            listing_source: Some(expanded_listing.source),
            status: ExpandedDirectoryStatus::Loaded,
            load_generation: 7,
            load_cancel: Some(CancellationToken::new()),
            directory_order_phase: crate::model::DirectoryOrderPhase::Ready {
                field: SortField::Name,
                direction: SortDirection::Ascending,
            },
        },
    );
    browser.directory_metadata_in_flight.clear();

    drop(browser.schedule_visible_directory_metadata(BrowserPaneId::PRIMARY, None));

    assert!(browser
        .directory_metadata_in_flight
        .iter()
        .any(|key| { matches!(key.context, DirectoryMetadataLoadContext::Root { .. }) }));
    assert!(browser.directory_metadata_in_flight.iter().any(|key| {
        matches!(
            &key.context,
            DirectoryMetadataLoadContext::Expanded { path, .. } if path == &expanded_path
        )
    }));
    resolve_directory_metadata(
        expanded_discovery.metadata_resolver.clone(),
        DirectoryMetadataRequest {
            request_generation: 99,
            requirement: DirectoryMetadataRequirement::Filesystem,
            targets: scanned_entries(&expanded_discovery, &[0]),
        },
        CancellationToken::new(),
    )
    .await
    .unwrap();
    let pane = browser.pane_view(BrowserPaneId::PRIMARY).unwrap();
    let child_entry = &pane.expanded_directories[&expanded_path].entries[0];

    assert_eq!(child_entry.discovery_index(), Some(0));
    assert_eq!(child_entry.size(), 100);
}

#[tokio::test]
async fn current_metadata_warning_remains_user_visible() {
    // 真读不到（读信息前目录被换成了同名文件）；文件只是被删了不报警告。
    let base = tempfile::tempdir().unwrap();
    let directory = base.path().join("listed");
    std::fs::create_dir(&directory).unwrap();
    std::fs::write(directory.join("unreadable.dat"), b"data").unwrap();
    let discovery = discover_directory_with_progress(
        &directory,
        ScanOptions::default(),
        CancellationToken::new(),
        |_| {},
    )
    .await
    .unwrap();
    let resolver = discovery.metadata_resolver.clone();
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.tab_mut().choose_view_mode(BrowserViewMode::List);
    browser.tab_mut().location = BrowserLocation::Directory(directory.clone());
    let load_request = browser.next_directory_load_request(directory.clone());
    let collection_generation = load_request.generation;
    drop(browser.accept_directory_discovery(
        load_request,
        crate::model::PrebuiltDirectoryDiscovery::build(discovery),
    ));
    std::fs::remove_dir_all(&directory).unwrap();
    std::fs::write(&directory, b"now a file").unwrap();
    let resolution = resolve_directory_metadata(
        resolver,
        DirectoryMetadataRequest {
            request_generation: 1,
            requirement: DirectoryMetadataRequirement::Filesystem,
            targets: root_entries_numbered(&browser, &[0]),
        },
        CancellationToken::new(),
    )
    .await
    .unwrap();

    drop(browser.accept_directory_metadata_resolution(
        DirectoryMetadataLoadRequest {
            context: DirectoryMetadataLoadContext::Root {
                pane_id: BrowserPaneId::PRIMARY,
                path: directory.clone(),
                collection_generation,
            },
            request_generation: 1,
            requirement: DirectoryMetadataRequirement::Filesystem,
            targets: vec![0],
        },
        Ok(resolution),
    ));

    assert!(browser.current_error().is_some());
}

#[tokio::test]
async fn metadata_commit_reschedules_thumbnails_with_real_entry_metadata() {
    let directory = tempfile::tempdir().unwrap();
    let image_path = directory.path().join("a-photo.png");
    std::fs::write(&image_path, vec![0_u8; 64]).unwrap();
    let options = ScanOptions {
        sort_field: SortField::Size,
        sort_direction: SortDirection::Ascending,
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
    let resolver = discovery.metadata_resolver.clone();
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.tab_mut().choose_view_mode(BrowserViewMode::List);
    browser.options = options;
    browser.tab_mut().location = BrowserLocation::Directory(directory.path().to_path_buf());

    // 预占全部解码槽位：commit 内部的 pump 取不走新请求，才能断言入队结果。
    let max_slots = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(2, 8);
    let mut filler_keys = Vec::new();
    for index in 0..max_slots {
        let filler_request = thumbnails::ThumbnailRequest::new(
            PathBuf::from(format!("/filler-{index}.png")),
            thumbnails::ThumbnailSourceMetadata {
                len: index as u64,
                modified: None,
            },
            crate::thumbnail_cache::LIST_THUMBNAIL_EDGE,
        );
        filler_keys.push(filler_request.key());
        browser.thumbnail_cache.enqueue_request(
            filler_request,
            crate::thumbnail_cache::ThumbnailPurpose::List,
            crate::thumbnail_cache::ThumbnailPriority::Visible,
        );
    }
    drop(browser.thumbnail_cache.take_next_batch());

    let load_request = browser.next_directory_load_request(directory.path().to_path_buf());
    let collection_generation = load_request.generation;
    drop(browser.accept_directory_discovery(
        load_request,
        crate::model::PrebuiltDirectoryDiscovery::build(discovery),
    ));
    // 权威扫描提交后条目元数据是 Pending，自动调度的缩略图请求基于空值 key。
    assert_eq!(
        browser.tab().entries[0].metadata().filesystem_availability,
        file_core::DirectoryMetadataAvailability::Pending
    );
    let stale_key = thumbnails::ThumbnailRequest::for_entry(
        &browser.tab().entries[0],
        crate::thumbnail_cache::LIST_THUMBNAIL_EDGE,
    )
    .expect("pending request")
    .key();

    let expected_generation = match browser.tab().directory_order_phase {
        crate::model::DirectoryOrderPhase::WaitingForMetadata {
            request_generation, ..
        } => request_generation,
        other => panic!("size sort must wait for metadata, got {other:?}"),
    };
    let resolution = resolve_directory_metadata(
        resolver,
        DirectoryMetadataRequest {
            request_generation: expected_generation,
            requirement: DirectoryMetadataRequirement::Filesystem,
            targets: root_entries_numbered(&browser, &[0]),
        },
        CancellationToken::new(),
    )
    .await
    .unwrap();
    drop(browser.accept_directory_metadata_resolution(
        DirectoryMetadataLoadRequest {
            context: DirectoryMetadataLoadContext::Root {
                pane_id: BrowserPaneId::PRIMARY,
                path: directory.path().to_path_buf(),
                collection_generation,
            },
            request_generation: expected_generation,
            requirement: DirectoryMetadataRequirement::Filesystem,
            targets: vec![0],
        },
        Ok(resolution),
    ));
    let context = DirectoryMetadataLoadContext::Root {
        pane_id: BrowserPaneId::PRIMARY,
        path: browser.tab().current_directory().unwrap().to_path_buf(),
        collection_generation: browser.pane().directory_load_generation,
    };
    finish_resort(&mut browser, &context, expected_generation);

    // 排序提交重建条目后元数据落地，且必须已经用真实 key 重新入队缩略图。
    assert_eq!(
        browser.tab().entries[0].metadata().filesystem_availability,
        file_core::DirectoryMetadataAvailability::Complete
    );
    let current_request = thumbnails::ThumbnailRequest::for_entry(
        &browser.tab().entries[0],
        crate::thumbnail_cache::LIST_THUMBNAIL_EDGE,
    )
    .expect("current request");
    assert_ne!(current_request.key(), stale_key);

    browser.thumbnail_cache.finish(&filler_keys[0]);
    let requeued = browser.thumbnail_cache.take_next_batch();
    assert_eq!(requeued.len(), 1);
    assert_eq!(requeued[0].request.source, image_path);
    assert_eq!(requeued[0].request.metadata.len, 64);
    assert_eq!(requeued[0].key(), current_request.key());
}

// ---- 选中统计的大小需求：每个选择入口自己发出，不靠 update 出口兜底 ----
//
// 多栏视图下目录加载不产生文件系统 demand，所以选中前 in-flight 为空；
// 被选中的第 250 个条目远在任何可见范围之外，只能靠选中入口的调度拿到。

async fn browser_with_loaded_columns() -> (tempfile::TempDir, FileBrowser, PathBuf, usize) {
    let options = ScanOptions::default();
    let (directory, discovery) = discovered_fixture(300, options.clone()).await;
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.tab_mut().choose_view_mode(BrowserViewMode::Columns);
    browser.options = options;
    browser.tab_mut().location = BrowserLocation::Directory(directory.path().to_path_buf());
    let request = browser.next_directory_load_request(directory.path().to_path_buf());
    drop(browser.accept_directory_discovery(
        request,
        crate::model::PrebuiltDirectoryDiscovery::build(discovery),
    ));
    browser.directory_metadata_in_flight.clear();
    let target = directory.path().join("file-0250.dat");
    let index = browser
        .tab()
        .entries
        .iter()
        .find(|entry| entry.path() == target)
        .and_then(|entry| entry.discovery_index())
        .expect("the fixture entry has a discovery index");
    (directory, browser, target, index)
}

/// 这一项的大小在补：单独要的（点选、键盘），或整批选中的那一批（全选、拖选，后台挑）。
fn filesystem_demand_exists(browser: &FileBrowser, index: usize) -> bool {
    let one_by_one = browser.directory_metadata_in_flight.iter().any(|key| {
        key.requirement == DirectoryMetadataRequirement::Filesystem
            && matches!(key.context, DirectoryMetadataLoadContext::Root { .. })
            && key.index == index
    });
    let chosen = browser
        .directory_metadata_in_flight
        .chosen()
        .any(|context| matches!(context, DirectoryMetadataLoadContext::Root { .. }));
    one_by_one || chosen
}

#[tokio::test]
async fn keyboard_selection_demands_its_metadata() {
    let (_directory, mut browser, target, index) = browser_with_loaded_columns().await;

    drop(browser.select_path_from_keyboard(target));

    assert!(filesystem_demand_exists(&browser, index));
}

#[tokio::test]
async fn select_all_demands_every_selected_entry() {
    let (_directory, mut browser, _target, index) = browser_with_loaded_columns().await;

    drop(browser.select_all_in_file_selection_scope());

    assert!(filesystem_demand_exists(&browser, index));
}

/// 勾上一列，写它要的当场去读，不等滚一下。
#[tokio::test]
async fn showing_the_owner_column_reads_who_owns_what_is_in_sight() {
    let options = ScanOptions::default();
    let (directory, discovery) = discovered_fixture(3, options.clone()).await;
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.tab_mut().choose_view_mode(BrowserViewMode::List);
    browser.options = options;
    browser.tab_mut().location = BrowserLocation::Directory(directory.path().to_path_buf());
    let request = browser.next_directory_load_request(directory.path().to_path_buf());
    drop(browser.accept_directory_discovery(
        request,
        crate::model::PrebuiltDirectoryDiscovery::build(discovery),
    ));
    let owners_wanted = |browser: &FileBrowser| {
        let mut wanted = browser.directory_metadata_in_flight.iter();
        wanted.any(|key| key.requirement == DirectoryMetadataRequirement::IdentityNames)
    };
    assert!(!owners_wanted(&browser));
    drop(browser.update(Message::ListColumnVisibilityToggled(ListColumnKind::Owner)));
    assert!(owners_wanted(&browser));
}
