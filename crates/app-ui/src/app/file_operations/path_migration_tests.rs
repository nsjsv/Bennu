use std::path::PathBuf;

use file_core::{DirectoryEntry, EntryMetadata, FileKind};
use tokio_util::sync::CancellationToken;

use super::*;
use crate::config;
use crate::model::{
    BrowserPane, BrowserPaneId, BrowserPaneLayout, BrowserTab, ExpandedDirectory,
    ExpandedDirectoryStatus, SplitAxis,
};
use crate::thumbnail_cache::ColumnViewport;
use file_operations::test_persistence::{attach_store, enqueue_persisted};
use file_operations::FileOperationOutcome;

fn directory_entry(path: &str) -> DirectoryEntry {
    DirectoryEntry::new(
        PathBuf::from(path),
        FileKind::Directory,
        EntryMetadata::default(),
        false,
        false,
        false,
    )
}

fn loading_expanded_directory(load_cancel: CancellationToken) -> ExpandedDirectory {
    ExpandedDirectory {
        entries: Default::default(),
        directory_discovery: None,
        status: ExpandedDirectoryStatus::Loading,
        is_expanded: true,
        is_collapsing: false,
        animation_progress: 1.0,
        load_generation: 1,
        load_context: None,
        load_cancel: Some(load_cancel),
        directory_order_phase: crate::model::DirectoryOrderPhase::Ready {
            field: file_core::SortField::Name,
            direction: file_core::SortDirection::Ascending,
        },
    }
}

#[test]
fn cross_directory_move_drops_only_departed_subtree_and_preserves_target_tab_tree() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let source_directory = PathBuf::from("/source");
    let target_directory = PathBuf::from("/target");
    let source_path = source_directory.join("item");
    let target_path = target_directory.join("item");
    let target_expanded_directory = target_directory.join("existing");
    let source_load_cancellation = CancellationToken::new();
    let target_load_cancellation = CancellationToken::new();
    let source_pane_id = BrowserPaneId(1);
    let source_tab_id = 20;
    let target_tab_id = 21;

    let kept_path = source_directory.join("kept");
    let mut source_tab = BrowserTab::directory(source_tab_id, source_directory.clone());
    source_tab.entries = vec![
        directory_entry("/source/item"),
        directory_entry("/source/kept"),
    ]
    .into();
    source_tab.selected = Some(source_path.clone());
    source_tab.selected_paths.insert(kept_path.clone());
    source_tab.deepest_open_column_directory = Some(source_path.clone());
    source_tab.expanded_directories.insert(
        source_path.clone(),
        loading_expanded_directory(source_load_cancellation.clone()),
    );
    let mut source_pane = BrowserPane::new(source_pane_id, source_tab);
    let scrolled = ColumnViewport {
        offset_y: 120.0,
        height: 400.0,
    };
    source_pane.list_viewport = Some(scrolled);
    source_pane
        .column_viewports
        .insert(source_directory.clone(), scrolled);
    source_pane
        .column_viewports
        .insert(source_path.clone(), scrolled);

    let mut target_tab = BrowserTab::directory(target_tab_id, target_directory.clone());
    target_tab.entries = vec![directory_entry("/target/existing")].into();
    target_tab.deepest_open_column_directory = Some(target_expanded_directory.clone());
    target_tab.expanded_directories.insert(
        target_expanded_directory.clone(),
        loading_expanded_directory(target_load_cancellation.clone()),
    );
    let target_pane = BrowserPane::new(BrowserPaneId::PRIMARY, target_tab);

    browser.panes = vec![target_pane, source_pane];
    browser.pane_layout = BrowserPaneLayout::Split {
        axis: SplitAxis::Horizontal,
        first: BrowserPaneId::PRIMARY,
        second: source_pane_id,
        active: BrowserPaneId::PRIMARY,
        first_portion: 500,
    };
    let operation_directory = tempfile::tempdir().expect("create operation directory");
    attach_store(
        &mut browser.operation_queue,
        bennu_state::TaskQueueStore::new(operation_directory.path().join("state.sqlite"))
            .expect("create operation store"),
    );
    let task_id = enqueue_persisted(
        &mut browser.operation_queue,
        QueuedFileOperation::Move {
            transfers: vec![file_operations::QueuedTransfer::new(
                source_path.clone(),
                target_path.clone(),
            )],
            verification: file_core::FileOperationVerification::default(),
        },
    );

    drop(browser.accept_file_operation_finished(
        task_id,
        FileOperationCompletion::Succeeded(FileOperationOutcome::Move {
            transfers: vec![file_operations::CompletedTransfer {
                source: source_path.clone(),
                target: target_path,
            }],
            history_eligibility: file_operations::FileOperationHistoryEligibility::Replayable,
            metadata_loss: Default::default(),
        }),
    ));

    assert_eq!(browser.tab().current_directory().unwrap(), target_directory);
    assert_eq!(browser.tab().entries.len(), 1);
    assert_eq!(
        browser.tab().deepest_open_column_directory,
        Some(target_expanded_directory.clone())
    );
    let refreshed_target = browser
        .tab()
        .expanded_directories
        .get(&target_expanded_directory)
        .expect("target expansion survives reload scheduling");
    assert!(refreshed_target.load_generation > 1);
    assert!(target_load_cancellation.is_cancelled());
    assert!(browser.pane().directory_load_generation > 0);

    let source_pane = browser
        .pane_by_id(source_pane_id)
        .expect("source pane survives");
    let source_tab = source_pane.tabs.first().expect("source tab survives");
    // 移走的那一项以外的条目和选择都留着，不能整个列表空着等重扫。
    let remaining = source_tab
        .entries
        .iter()
        .map(|entry| entry.path().to_path_buf())
        .collect::<Vec<_>>();
    assert_eq!(remaining, vec![kept_path.clone()]);
    assert!(source_tab.selected.is_none());
    assert!(source_tab.selected_paths.contains(&kept_path));
    assert_eq!(
        source_pane.list_viewport.map(|viewport| viewport.offset_y),
        Some(scrolled.offset_y)
    );
    assert!(source_pane.column_viewports.contains_key(&source_directory));
    assert!(!source_pane.column_viewports.contains_key(&source_path));
    assert!(source_tab.deepest_open_column_directory.is_none());
    assert!(source_tab.expanded_directories.is_empty());
    assert!(source_load_cancellation.is_cancelled());

    let target_pane = browser
        .pane_by_id(BrowserPaneId::PRIMARY)
        .expect("target pane survives");
    let target_tab = target_pane.tabs.first().expect("target tab survives");
    assert_eq!(target_tab.entries.len(), 1);
    assert_eq!(
        target_tab.deepest_open_column_directory.as_ref(),
        Some(&target_expanded_directory)
    );
    assert!(target_tab
        .expanded_directories
        .contains_key(&target_expanded_directory));
}

/// 移走、改名先由增量写进了扫描记录，之后的路径迁移不能再丢掉记录、取消加载：丢了，紧接着
/// 监听报来的同一批变化就没法增量应用，整个目录只能重扫一遍。
#[tokio::test]
async fn moves_already_reflected_keep_the_listing_incremental() {
    let workspace = tempfile::tempdir().expect("create workspace");
    let current = workspace.path().join("current");
    let elsewhere = workspace.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).expect("create elsewhere");
    std::fs::create_dir_all(current.join("sub")).expect("create current");
    for name in ["kept.txt", "moved.txt", "old.txt"] {
        std::fs::write(current.join(name), name).expect("write entry");
    }
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = crate::model::BrowserLocation::Directory(current.clone());
    let discovery = file_core::discover_directory_with_progress(
        &current,
        file_core::ScanOptions::default(),
        CancellationToken::new(),
        |_| {},
    )
    .await
    .expect("discover current");
    browser.set_entries(crate::model::display_entries_in_discovery_order(&discovery).into());
    browser.tab_mut().directory_discovery = Some(discovery);
    browser.tab_mut().directory_collection_phase = crate::model::DirectoryCollectionPhase::Ready;
    let listing_token = CancellationToken::new();
    browser.pane_mut().directory_load_cancel = Some(listing_token.clone());
    let sub_token = CancellationToken::new();
    browser.tab_mut().expanded_directories.insert(
        current.join("sub"),
        loading_expanded_directory(sub_token.clone()),
    );
    let load_generation = browser.pane().directory_load_generation;

    let moved = (current.join("moved.txt"), elsewhere.join("moved.txt"));
    let renamed = (current.join("old.txt"), current.join("new.txt"));
    for (source, target) in [&moved, &renamed] {
        std::fs::rename(source, target).expect("move on disk");
    }
    drop(
        browser.accept_file_operation_moves_renamed(
            [moved.clone(), renamed.clone()]
                .into_iter()
                .map(|(source, target)| file_operations::CompletedTransfer { source, target })
                .collect(),
        ),
    );

    let names = |browser: &FileBrowser| {
        browser
            .tab()
            .entries
            .iter()
            .map(|entry| entry.name().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&browser), ["sub", "kept.txt", "new.txt"]);
    assert!(browser.tab().directory_discovery.is_some());
    assert!(!listing_token.is_cancelled());
    assert!(!sub_token.is_cancelled());
    assert!(browser
        .tab()
        .expanded_directories
        .contains_key(&current.join("sub")));

    let watcher_report = [
        file_core::ResolvedEntryChange::Removed { path: moved.0 },
        file_core::ResolvedEntryChange::Removed { path: renamed.0 },
    ];
    assert!(browser
        .apply_entry_changes(&current, &watcher_report)
        .is_some());
    assert_eq!(browser.pane().directory_load_generation, load_generation);
    assert_eq!(names(&browser), ["sub", "kept.txt", "new.txt"]);
}
