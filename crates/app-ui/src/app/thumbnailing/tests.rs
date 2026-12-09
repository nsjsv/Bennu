use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use desktop_linux::{NetworkConnection, NetworkConnectionId, NetworkMountState, NetworkProtocol};
use file_core::{
    DirectoryEntry, DirectoryMetadataAvailability, EntryMetadata, FileKind, TransferConflictItem,
    TransferConflictMetadata,
};

use super::*;
use crate::config::ui_thread_startup_config;
use crate::model::{
    BrowserLocation, BrowserPaneLayout, BrowserTab, ExpandedDirectory, ExpandedDirectoryStatus,
    IconGridExpansionAnchor, IconGridExpansionContext, IconGridExpansionSessionId,
    IconGridExpansionState, IconGridViewport, SplitAxis, TransferConflictMode,
    TransferConflictState,
};
use crate::network_connections::NetworkConnectionState;
use file_operations::QueuedTransfer;

#[test]
fn missing_viewport_schedules_list_thumbnails_for_full_window_height() {
    let (mut browser, _) = FileBrowser::new(ui_thread_startup_config());
    browser.main_window_height = 2000.0;
    browser.tab_mut().choose_view_mode(BrowserViewMode::List);
    let initial_rows = crate::list_view::list_initial_rows(
        browser.main_window_height,
        browser.user_config.list_view_density,
    );
    // 回归：初始预热行数由真实窗口高度推导（2000px 下远超旧固定 25 行），
    // 未产生滚动事件的折叠线以下条目也必须拿到缩略图调度。
    assert!(initial_rows > 25);
    browser.tab_mut().entries = (0..120)
        .map(|index| image_entry(&format!("/workspace/{index}.png")))
        .collect::<Vec<_>>()
        .into();

    browser.schedule_visible_list_thumbnail_range_for_pane(BrowserPaneId::PRIMARY, None);

    let scheduled = drain_scheduled_requests(&mut browser);
    assert_eq!(scheduled.len(), initial_rows.min(120));
}

#[test]
fn missing_viewport_schedules_column_thumbnails_for_full_window_height() {
    let (mut browser, _) = FileBrowser::new(ui_thread_startup_config());
    browser.main_window_height = 2000.0;
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/workspace"));
    browser.tab_mut().entries = (0..120)
        .map(|index| image_entry(&format!("/workspace/{index}.png")))
        .collect::<Vec<_>>()
        .into();

    let requests = browser.thumbnail_requests_for_pane_directory_range(
        BrowserPaneId::PRIMARY,
        Path::new("/workspace"),
    );

    let initial_rows = crate::three_column_view::column_initial_rows(
        browser.main_window_height,
        browser.user_config.columns_view_density,
    );
    assert!(initial_rows > 25);
    assert_eq!(requests.len(), initial_rows.min(120));
}

#[test]
fn finished_directory_load_starts_visible_thumbnails_at_once() {
    // 目录读完当场就把可见项缩略图送出去，不等固定延时（Nautilus 同）。
    let (mut browser, _) = FileBrowser::new(ui_thread_startup_config());
    browser.tab_mut().choose_view_mode(BrowserViewMode::List);
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/workspace"));
    let image = image_entry("/workspace/a.png");
    let generation = browser.pane().directory_load_generation;

    drop(browser.accept_complete_directory_fixture(
        crate::model::DirectoryLoadRequest {
            pane_id: BrowserPaneId::PRIMARY,
            path: PathBuf::from("/workspace"),
            generation,
        },
        file_core::DirectoryScan {
            path: PathBuf::from("/workspace"),
            entries: vec![image.clone()],
            skipped: Vec::new(),
        },
    ));

    let request = ThumbnailRequest::for_entry(&image, LIST_THUMBNAIL_EDGE).unwrap();
    assert!(browser.thumbnail_cache.is_in_flight(&request.key()));
}

fn drain_scheduled_requests(browser: &mut FileBrowser) -> Vec<PathBuf> {
    let mut sources = Vec::new();
    loop {
        let batch = browser.thumbnail_cache.take_next_batch();
        if batch.is_empty() {
            break;
        }
        for work in batch {
            sources.push(work.request.source.clone());
            browser.thumbnail_cache.finish(&work.request.key());
        }
    }
    sources
}

#[test]
fn measured_viewport_schedules_list_rows_from_shared_geometry() {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.tab_mut().entries = (0..120)
        .map(|index| image_entry(&format!("/workspace/{index}.png")))
        .collect();
    let range = crate::transfer_placeholder_view::list_row_layout(
        &browser,
        browser.pane_view(browser.active_pane_id()).unwrap(),
        crate::list_view::LIST_ROW_HEIGHT,
    )
    .range_for_viewport(
        crate::list_view::LIST_HEADER_HEIGHT,
        crate::list_view::LIST_HEADER_HEIGHT + crate::list_view::LIST_ROW_HEIGHT * 40.0,
        crate::list_view::LIST_ROW_HEIGHT * 3.0,
        OVERSCAN_ROWS,
    );

    assert_eq!((range.start, range.end), (28, 55));
}

#[test]
fn column_thumbnail_range_uses_shared_column_geometry() {
    let geometry = crate::three_column_view::ColumnGeometry::for_level(
        crate::config::ViewDensityLevel::DEFAULT,
    );
    let range = crate::three_column_view::column_virtual_range_for_viewport(
        120,
        geometry.entries_top_padding + geometry.entry_scroll_height * 40.0,
        geometry.entry_scroll_height * 3.0,
        OVERSCAN_ROWS,
        geometry,
    );

    assert_eq!((range.start, range.end), (28, 55));
}

#[test]
fn inactive_pane_thumbnail_request_matches_current_entry() {
    let (browser, _, _, image_entry) = browser_with_inactive_image_pane();
    let request =
        ThumbnailRequest::for_entry(&image_entry, LIST_THUMBNAIL_EDGE).expect("image request");

    assert!(browser.is_current_thumbnail_request(&request));
}

#[test]
fn icons_pane_rejects_thumbnail_results_from_hidden_persistent_expansions() {
    let (mut browser, _, _, image_entry) = browser_with_inactive_image_pane();
    let request =
        ThumbnailRequest::for_entry(&image_entry, LIST_THUMBNAIL_EDGE).expect("image request");
    let tab = browser.panes.last_mut().unwrap().tab_mut();
    tab.choose_view_mode(BrowserViewMode::Icons);
    tab.entries = Vec::new().into();
    tab.expanded_directories.insert(
        PathBuf::from("/inactive/hidden"),
        ExpandedDirectory {
            entries: vec![image_entry].into(),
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
        },
    );

    assert!(!browser.is_current_thumbnail_request(&request));
}

#[test]
fn inactive_pane_thumbnail_range_uses_its_own_viewport() {
    let (browser, inactive_id, inactive_dir, image_entry) = browser_with_inactive_image_pane();

    let requests =
        browser.thumbnail_requests_for_pane_directory_range(inactive_id, inactive_dir.as_path());

    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].source, image_entry.path());
}

#[test]
fn inactive_pane_thumbnail_range_schedules_svg_request() {
    let (browser, inactive_id, inactive_dir, image_entry) =
        browser_with_inactive_pane_image("/inactive/vector.svg");

    let requests =
        browser.thumbnail_requests_for_pane_directory_range(inactive_id, inactive_dir.as_path());

    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].source, image_entry.path());
}

#[test]
fn list_scrolled_schedules_visible_list_thumbnail_requests() {
    let (mut browser, _) = FileBrowser::new(ui_thread_startup_config());
    browser.tab_mut().choose_view_mode(BrowserViewMode::List);
    browser.tab_mut().entries = vec![
        image_entry("/workspace/photo-0.png"),
        image_entry("/workspace/vector.svg"),
        image_entry("/workspace/photo-2.png"),
    ]
    .into();

    browser.schedule_visible_list_thumbnail_range_for_pane(
        BrowserPaneId::PRIMARY,
        Some(ColumnViewport {
            offset_y: 0.0,
            height: crate::list_view::LIST_ROW_HEIGHT * 3.0,
        }),
    );

    let batch = browser
        .thumbnail_cache
        .take_next_batch()
        .into_iter()
        .collect::<Vec<_>>();
    let queued_sources = batch
        .iter()
        .map(|work| work.request.source.clone())
        .collect::<HashSet<_>>();

    assert!(queued_sources.contains(&PathBuf::from("/workspace/photo-0.png")));
    assert!(queued_sources.contains(&PathBuf::from("/workspace/vector.svg")));
    assert!(batch
        .iter()
        .all(|work| work.load_policy == ThumbnailLoadPolicy::LoadOrGenerate));
}

#[test]
fn icon_grid_schedules_only_shared_visible_range_at_dynamic_edge() {
    let mut config = crate::config::default_user_config();
    config.icons_view_density = crate::config::ViewDensityLevel::from_icon_grid_size(112);
    let (mut browser, _) = FileBrowser::new(config);
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/workspace"));
    browser.tab_mut().choose_view_mode(BrowserViewMode::Icons);
    browser.main_window_width = 500.0;
    browser.sidebar_width_when_shown = 0.0;
    browser.tab_mut().entries = (0..100)
        .map(|index| image_entry(&format!("/workspace/{index}.png")))
        .collect::<Vec<_>>()
        .into();
    browser.tab_mut().expanded_directories.insert(
        PathBuf::from("/workspace/subdir"),
        ExpandedDirectory {
            entries: vec![image_entry("/workspace/subdir/hidden.png")].into(),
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
        },
    );
    let viewport = IconGridViewport {
        offset_y: crate::icon_grid_geometry::ICON_GRID_CONTENT_PADDING
            + crate::icon_grid_geometry::row_height(112) * 10.0,
        width: 500.0,
        height: crate::icon_grid_geometry::row_height(112) * 2.0,
    };
    browser.icon_grid_viewports.insert(
        BrowserPaneId::PRIMARY,
        PaneIconGridViewport {
            location: browser.tab().location.key(),
            viewport,
        },
    );
    let visible = crate::icon_grid_geometry::visible_entry_range(viewport, 100, 800.0, 112);

    browser.schedule_visible_icon_grid_thumbnails_for_pane(BrowserPaneId::PRIMARY);

    let mut queued = Vec::new();
    loop {
        let batch = browser.thumbnail_cache.take_next_batch();
        if batch.is_empty() {
            break;
        }
        for work in batch {
            browser.thumbnail_cache.finish(&work.key());
            queued.push(work);
        }
    }
    let queued_sources = queued
        .iter()
        .map(|work| work.request.source.clone())
        .collect::<HashSet<_>>();

    assert_eq!(queued.len(), visible.end_entry - visible.start_entry);
    assert!(queued.iter().all(|work| work.request.max_edge == 224));
    assert!(queued.iter().all(|work| {
        let file_name = work
            .request
            .source
            .file_stem()
            .and_then(|name| name.to_str())
            .and_then(|name| name.parse::<usize>().ok());
        file_name.is_some_and(|index| (visible.start_entry..visible.end_entry).contains(&index))
    }));
    assert!(!queued_sources.contains(&PathBuf::from("/workspace/subdir/hidden.png")));
}

#[test]
fn icon_grid_schedules_visible_expansion_thumbnail_requests() {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    let root = PathBuf::from("/workspace/root");
    let main_image = image_entry("/workspace/main.png");
    let child_image = image_entry("/workspace/root/child.png");
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/workspace"));
    browser.tab_mut().choose_view_mode(BrowserViewMode::Icons);
    browser.tab_mut().entries = vec![directory_entry(root.clone()), main_image.clone()].into();
    browser.icon_grid_expansion = Some(IconGridExpansionState::new(
        IconGridExpansionContext {
            pane_id: BrowserPaneId::PRIMARY,
            current_dir: browser.tab().current_directory().unwrap().to_path_buf(),
            session_id: IconGridExpansionSessionId::new(1),
        },
        IconGridExpansionAnchor {
            parent_directory: browser.tab().current_directory().unwrap().to_path_buf(),
            path: root.clone(),
            index: 0,
        },
        ExpandedDirectory {
            entries: vec![child_image.clone()].into(),
            listing_source: None,
            status: ExpandedDirectoryStatus::Loaded,
            is_expanded: true,
            is_collapsing: false,
            animation_progress: 1.0,
            load_generation: 1,
            load_context: None,
            load_cancel: None,
            directory_order_phase: crate::model::DirectoryOrderPhase::Ready {
                field: file_core::SortField::Name,
                direction: file_core::SortDirection::Ascending,
            },
        },
    ));
    browser.icon_grid_viewports.insert(
        BrowserPaneId::PRIMARY,
        PaneIconGridViewport {
            location: browser.tab().location.key(),
            viewport: IconGridViewport {
                offset_y: 0.0,
                width: 500.0,
                height: 800.0,
            },
        },
    );

    browser.schedule_visible_icon_grid_thumbnails_for_pane(BrowserPaneId::PRIMARY);

    let queued_sources = browser
        .thumbnail_cache
        .take_next_batch()
        .into_iter()
        .map(|work| work.request.source)
        .collect::<HashSet<_>>();
    assert!(queued_sources.contains(main_image.path()));
    assert!(queued_sources.contains(child_image.path()));
    let child_request = ThumbnailRequest::for_entry(
        &child_image,
        crate::icon_grid_geometry::thumbnail_edge(browser.user_config.icons_icon_edge()),
    )
    .unwrap();
    assert!(browser.is_current_thumbnail_request(&child_request));
}

#[test]
fn network_list_thumbnails_default_to_cache_only_policy() {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.tab_mut().choose_view_mode(BrowserViewMode::List);
    browser.tab_mut().entries = vec![image_entry("/mnt/nas/photo.png")].into();
    mount_network_root(&mut browser, "/mnt/nas");

    browser.schedule_visible_list_thumbnail_range_for_pane(
        BrowserPaneId::PRIMARY,
        Some(ColumnViewport {
            offset_y: 0.0,
            height: crate::list_view::LIST_ROW_HEIGHT,
        }),
    );

    let batch = browser.thumbnail_cache.take_next_batch();

    assert_eq!(batch.len(), 1);
    assert_eq!(batch[0].load_policy, ThumbnailLoadPolicy::CacheOnly);
}

#[test]
fn enabled_network_list_thumbnails_use_generate_policy() {
    let mut config = crate::config::default_user_config();
    config.network_list_thumbnail_downloads_enabled = true;
    let (mut browser, _) = FileBrowser::new(config);
    browser.tab_mut().choose_view_mode(BrowserViewMode::List);
    browser.tab_mut().entries = vec![image_entry("/mnt/nas/photo.png")].into();
    mount_network_root(&mut browser, "/mnt/nas");

    browser.schedule_visible_list_thumbnail_range_for_pane(
        BrowserPaneId::PRIMARY,
        Some(ColumnViewport {
            offset_y: 0.0,
            height: crate::list_view::LIST_ROW_HEIGHT,
        }),
    );

    let batch = browser.thumbnail_cache.take_next_batch();

    assert_eq!(batch.len(), 1);
    assert_eq!(batch[0].load_policy, ThumbnailLoadPolicy::LoadOrGenerate);
}

#[test]
fn cache_only_thumbnail_miss_does_not_block_later_generation() {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    let image_entry = image_entry("/mnt/nas/photo.png");
    let request = ThumbnailRequest::for_entry(&image_entry, LIST_THUMBNAIL_EDGE).expect("request");
    browser.thumbnail_cache.enqueue_cached_request(
        request.clone(),
        ThumbnailPurpose::List,
        ThumbnailPriority::Visible,
    );
    let work = browser
        .thumbnail_cache
        .take_next_batch()
        .pop()
        .expect("cache-only work");

    drop(browser.accept_thumbnail(ThumbnailLoadOutcome {
        work,
        result: ThumbnailLoadResult::CacheMiss,
    }));
    browser.thumbnail_cache.enqueue_request(
        request,
        ThumbnailPurpose::List,
        ThumbnailPriority::Visible,
    );

    assert_eq!(browser.thumbnail_cache.take_next_batch().len(), 1);
}

#[test]
fn transfer_conflict_thumbnail_request_matches_current_conflict() {
    let (mut browser, _) = FileBrowser::new(ui_thread_startup_config());
    let source = PathBuf::from("/incoming/photo.png");
    let target = PathBuf::from("/existing/photo.png");
    let source_metadata = transfer_conflict_metadata(11);
    let target_metadata = transfer_conflict_metadata(13);
    let source_request = request_for_transfer_conflict_path(
        &source,
        &source_metadata,
        TRANSFER_CONFLICT_THUMBNAIL_EDGE,
    )
    .expect("source request");
    let target_request = request_for_transfer_conflict_path(
        &target,
        &target_metadata,
        TRANSFER_CONFLICT_THUMBNAIL_EDGE,
    )
    .expect("target request");
    browser.transfer_conflict = Some(TransferConflictState {
        mode: TransferConflictMode::Copy,
        access: file_operations::TransferAccess::OWN,
        transfers: vec![QueuedTransfer::new(source.clone(), target.clone())],
        conflicts: vec![TransferConflictItem {
            source,
            target,
            source_metadata,
            target_metadata,
        }],
        current_index: 0,
        apply_to_all: false,
    });

    assert!(browser.is_current_thumbnail_request(&source_request));
    assert!(browser.is_current_thumbnail_request(&target_request));
}

#[test]
fn transfer_conflict_thumbnail_requests_are_queued() {
    let (mut browser, _) = FileBrowser::new(ui_thread_startup_config());
    let source = PathBuf::from("/incoming/photo.png");
    let target = PathBuf::from("/existing/photo.png");
    browser.transfer_conflict = Some(TransferConflictState {
        mode: TransferConflictMode::Copy,
        access: file_operations::TransferAccess::OWN,
        transfers: vec![QueuedTransfer::new(source.clone(), target.clone())],
        conflicts: vec![TransferConflictItem {
            source: source.clone(),
            target: target.clone(),
            source_metadata: transfer_conflict_metadata(11),
            target_metadata: transfer_conflict_metadata(13),
        }],
        current_index: 0,
        apply_to_all: false,
    });

    browser.enqueue_current_transfer_conflict_thumbnail_requests();
    let batch = browser.thumbnail_cache.take_next_batch();
    let queued_sources = batch
        .iter()
        .map(|work| work.request.source.clone())
        .collect::<HashSet<_>>();

    assert_eq!(batch.len(), 2);
    assert!(queued_sources.contains(&source));
    assert!(queued_sources.contains(&target));
    assert!(batch
        .iter()
        .all(|work| work.purpose == ThumbnailPurpose::TransferConflict));
}

#[test]
fn drifted_thumbnail_result_requeues_with_current_entry_metadata() {
    let (mut browser, _) = FileBrowser::new(ui_thread_startup_config());
    // 调度时条目元数据尚未落地（Pending：len=0），入队请求带着「空钥匙」。
    browser.tab_mut().entries = vec![pending_image_entry("/workspace/photo.png")].into();
    let pending_entry = browser.tab().entries.first().unwrap().clone();
    let request =
        ThumbnailRequest::for_entry(&pending_entry, LIST_THUMBNAIL_EDGE).expect("pending request");
    let scope = thumbnail_scope_for_pane_location(
        BrowserPaneId::PRIMARY,
        crate::model::LocationKey::Directory(PathBuf::from("/workspace")),
    );
    browser.thumbnail_cache.enqueue_request_for_scope(
        request,
        ThumbnailPurpose::List,
        ThumbnailPriority::Visible,
        scope.clone(),
    );
    let work = browser
        .thumbnail_cache
        .take_next_batch()
        .pop()
        .expect("inflight work");
    let stale_key = work.key();

    // 加载期间元数据落地：条目被重建为带真实 len 的版本，key 随之漂移。
    browser.tab_mut().entries = vec![image_entry("/workspace/photo.png")].into();

    browser.requeue_drifted_thumbnail_request(&work);

    let requeued = browser.thumbnail_cache.take_next_batch();
    assert_eq!(requeued.len(), 1);
    assert_eq!(
        requeued[0].request.source,
        PathBuf::from("/workspace/photo.png")
    );
    assert_eq!(requeued[0].request.metadata.len, 10);
    assert_ne!(requeued[0].key(), stale_key);
    assert_eq!(requeued[0].purpose, work.purpose);
    assert_eq!(requeued[0].priority, work.priority);
    assert_eq!(requeued[0].scope, Some(scope));
}

#[test]
fn thumbnail_result_for_removed_entry_is_not_requeued() {
    let (mut browser, _) = FileBrowser::new(ui_thread_startup_config());
    browser.tab_mut().entries = vec![image_entry("/workspace/photo.png")].into();
    let request =
        ThumbnailRequest::for_entry(browser.tab().entries.first().unwrap(), LIST_THUMBNAIL_EDGE)
            .expect("request");
    browser.thumbnail_cache.enqueue_request(
        request,
        ThumbnailPurpose::List,
        ThumbnailPriority::Visible,
    );
    let work = browser
        .thumbnail_cache
        .take_next_batch()
        .pop()
        .expect("inflight work");

    // 条目已离开当前目录：结果照旧丢弃，不允许重排。
    browser.tab_mut().entries = vec![image_entry("/elsewhere/photo.png")].into();

    browser.requeue_drifted_thumbnail_request(&work);

    assert!(browser.thumbnail_cache.take_next_batch().is_empty());
}

/// 封面图多半不在哪个列表里（在文件夹自己里面，或者别的目录）：结果按画它的那个文件夹认，
/// 文件夹还列着就要，不在了就不要。
#[test]
fn a_cover_result_is_matched_against_the_folder_it_is_shown_on() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("album");
    let cover = root.path().join("pictures/cover.png");
    std::fs::create_dir_all(cover.parent().unwrap()).unwrap();
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(&cover, b"png").unwrap();
    let report = file_core::change_folder_styles(
        std::slice::from_ref(&folder),
        &file_core::FolderStyleEdit::Cover(Some(cover.clone())),
    );
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    let folder_entry = directory_entry(folder);
    file_core::read_entry_attributes(std::slice::from_ref(&folder_entry));
    let request =
        ThumbnailRequest::for_entry(&folder_entry, LIST_THUMBNAIL_EDGE).expect("cover request");
    assert_eq!(request.source, cover);
    let (mut browser, _) = FileBrowser::new(ui_thread_startup_config());
    browser.tab_mut().location = BrowserLocation::Directory(root.path().to_path_buf());
    browser.tab_mut().entries = vec![folder_entry].into();

    for view_mode in [BrowserViewMode::List, BrowserViewMode::Icons] {
        browser.tab_mut().choose_view_mode(view_mode);
        assert!(
            browser.is_current_thumbnail_request(&request),
            "{view_mode:?}"
        );
    }

    browser.tab_mut().entries = Vec::new().into();
    assert!(!browser.is_current_thumbnail_request(&request));
}

fn browser_with_inactive_image_pane() -> (FileBrowser, BrowserPaneId, PathBuf, DirectoryEntry) {
    browser_with_inactive_pane_image("/inactive/photo.png")
}

fn browser_with_inactive_pane_image(
    image_path: &str,
) -> (FileBrowser, BrowserPaneId, PathBuf, DirectoryEntry) {
    let (mut browser, _) = FileBrowser::new(ui_thread_startup_config());
    let inactive_id = BrowserPaneId(1);
    let inactive_dir = PathBuf::from("/inactive");
    let image_entry = image_entry(image_path);
    let mut tab = BrowserTab::directory(1, inactive_dir.clone());
    tab.entries = vec![image_entry.clone()].into();
    tab.directory_collection_phase = crate::model::DirectoryCollectionPhase::Ready;
    let mut inactive_pane = BrowserPane::new(inactive_id, tab);
    inactive_pane.column_viewports = HashMap::from([(
        inactive_dir.clone(),
        ColumnViewport {
            offset_y: 0.0,
            height: crate::list_view::LIST_ROW_HEIGHT,
        },
    )]);
    browser.panes.push(inactive_pane);
    browser.pane_layout = BrowserPaneLayout::Split {
        axis: SplitAxis::Horizontal,
        first: BrowserPaneId::PRIMARY,
        second: inactive_id,
        active: BrowserPaneId::PRIMARY,
        first_portion: 500,
    };

    (browser, inactive_id, inactive_dir, image_entry)
}

fn directory_entry(path: PathBuf) -> DirectoryEntry {
    DirectoryEntry::new(path, FileKind::Directory, EntryMetadata::default(), false)
}

fn image_entry(path: &str) -> DirectoryEntry {
    DirectoryEntry::new(
        PathBuf::from(path),
        FileKind::File,
        EntryMetadata {
            len: 10,
            modified: None,
            ..EntryMetadata::default()
        },
        false,
    )
}

fn pending_image_entry(path: &str) -> DirectoryEntry {
    DirectoryEntry::new(
        PathBuf::from(path),
        FileKind::File,
        EntryMetadata {
            filesystem_availability: DirectoryMetadataAvailability::Pending,
            ..EntryMetadata::default()
        },
        false,
    )
}

fn transfer_conflict_metadata(len: u64) -> TransferConflictMetadata {
    TransferConflictMetadata {
        is_directory: false,
        len,
        modified: None,
    }
}

fn mount_network_root(browser: &mut FileBrowser, mount_path: &str) {
    let id = NetworkConnectionId::new("nas");
    let connection = NetworkConnection::new(
        id.clone(),
        "NAS",
        NetworkProtocol::Smb,
        "smb://server/share",
    )
    .expect("network connection");
    browser.network_connections = NetworkConnectionState::from_connections(vec![connection]);
    browser.network_connections.accept_loaded(vec![(
        id,
        NetworkMountState::Mounted(PathBuf::from(mount_path)),
    )]);
}

/// 一张做完就腾出它那一路、马上开始排着的下一张，同时在做的别的不用等：一张大图解一秒多时，另外几路
/// 照样一张接一张做小图。
#[test]
fn a_finished_thumbnail_frees_its_slot_while_the_others_are_still_running() {
    let (mut browser, _) = FileBrowser::new(ui_thread_startup_config());
    let requests: Vec<ThumbnailRequest> = (0..20)
        .map(|index| {
            ThumbnailRequest::for_entry(
                &image_entry(&format!("/workspace/{index}.png")),
                LIST_THUMBNAIL_EDGE,
            )
            .unwrap()
        })
        .collect();
    for request in &requests {
        browser.thumbnail_cache.enqueue_request(
            request.clone(),
            ThumbnailPurpose::List,
            ThumbnailPriority::Visible,
        );
    }
    let mut running = browser.thumbnail_cache.take_next_batch();
    let slots = running.len();
    assert!(slots >= 2);
    let finished = running.remove(0);

    drop(browser.accept_thumbnail(ThumbnailLoadOutcome {
        work: finished.clone(),
        result: ThumbnailLoadResult::Failed("slow neighbours".to_owned()),
    }));

    assert!(!browser.thumbnail_cache.is_in_flight(&finished.key()));
    for still_running in &running {
        assert!(browser.thumbnail_cache.is_in_flight(&still_running.key()));
    }
    let started = requests
        .iter()
        .filter(|request| browser.thumbnail_cache.is_in_flight(&request.key()))
        .count();
    assert_eq!(
        started, slots,
        "the freed slot is taken by the next queued thumbnail"
    );
}

/// 每张各自回来：一批几张就是几条消息，每条一张。
#[tokio::test]
async fn each_thumbnail_comes_back_as_its_own_message() {
    use iced::futures::StreamExt;
    let cache = tempfile::tempdir().unwrap();
    let works: Vec<ThumbnailWork> = (0..3)
        .map(|index| ThumbnailWork {
            request: ThumbnailRequest::for_entry(
                &image_entry(&format!("/workspace/missing-{index}.png")),
                LIST_THUMBNAIL_EDGE,
            )
            .unwrap(),
            purpose: ThumbnailPurpose::List,
            priority: ThumbnailPriority::Visible,
            load_policy: ThumbnailLoadPolicy::CacheOnly,
            scope: None,
        })
        .collect();

    let stream = iced_runtime::task::into_stream(crate::commands::thumbnail_commands(
        cache.path().to_path_buf(),
        works,
    ))
    .expect("thumbnail tasks run");
    let messages: Vec<_> = stream.collect().await;

    let sources: HashSet<PathBuf> = messages
        .into_iter()
        .map(|message| match message {
            iced_runtime::Action::Output(Message::ThumbnailLoaded(outcome)) => {
                outcome.work.request.source
            }
            _ => panic!("only thumbnail results come back"),
        })
        .collect();
    assert_eq!(sources.len(), 3);
}
