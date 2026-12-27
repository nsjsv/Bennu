//! 改了名、挪了位置以后，各处记着的路径（列表、别的分栏、历史、搜索结果）跟着换。

use super::*;
use crate::app::task_driving_tests::work_out_replay;

fn direct_move_renamed_batch_message(moves: Vec<(PathBuf, PathBuf)>) -> Message {
    Message::FileOperationMovesRenamed {
        moves: moves
            .into_iter()
            .map(|(source, target)| file_operations::CompletedTransfer { source, target })
            .collect(),
    }
}

#[test]
fn moved_renames_migrate_paths_before_terminal_completion() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let workspace = tempfile::tempdir().unwrap();
    let source = workspace.path().join("old");
    let destination = workspace.path().join("new");
    browser.tab_mut().location = BrowserLocation::Directory(source.join("nested"));
    let task_id = browser.operation_queue.enqueue(QueuedFileOperation::Move {
        transfers: vec![file_operations::QueuedTransfer::new(
            source.clone(),
            destination.clone(),
        )],
    });

    drop(browser.update(direct_move_renamed_batch_message(vec![(
        source.clone(),
        destination.clone(),
    )])));

    assert_eq!(
        browser.tab().current_directory().unwrap(),
        destination.join("nested")
    );
    drop(browser.finish_operation(
        task_id,
        FileOperationCompletion::Succeeded(FileOperationOutcome::Move {
            transfers: vec![file_operations::CompletedTransfer {
                source: source.clone(),
                target: destination.clone(),
            }],
            left_behind: Vec::new(),
            history_eligibility: file_operations::FileOperationHistoryEligibility::Replayable,
            metadata_loss: Default::default(),
        }),
    ));
    assert_eq!(
        browser.tab().current_directory().unwrap(),
        destination.join("nested")
    );
}

#[test]
fn moved_renames_batch_migrates_all_paths_with_one_pane_refresh() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let workspace = tempfile::tempdir().unwrap();
    let first_source = workspace.path().join("first-old");
    let first_target = workspace.path().join("first-new");
    let second_source = workspace.path().join("second-old");
    let second_target = workspace.path().join("second-new");
    std::fs::create_dir_all(first_source.join("nested")).unwrap();
    std::fs::create_dir_all(&second_source).unwrap();
    browser.tab_mut().location = BrowserLocation::Directory(first_source.join("nested"));
    browser.renaming = Some(second_source.join("report.txt"));
    browser.operation_queue.enqueue(QueuedFileOperation::Move {
        transfers: vec![
            file_operations::QueuedTransfer::new(first_source.clone(), first_target.clone()),
            file_operations::QueuedTransfer::new(second_source.clone(), second_target.clone()),
        ],
    });
    let pane_generation = browser.pane().directory_load_generation;

    drop(browser.update(direct_move_renamed_batch_message(vec![
        (first_source, first_target.clone()),
        (second_source, second_target.clone()),
    ])));

    assert_eq!(
        browser.tab().current_directory().unwrap(),
        first_target.join("nested")
    );
    assert_eq!(browser.renaming, Some(second_target.join("report.txt")));
    // renamed 走增量应用：路径迁移照常，但不触发全量重扫（generation 不变）。
    // 目录未在 discovery 中显示时跳过立即应用，由 watcher 与对账兜底。
    assert_eq!(browser.pane().directory_load_generation, pane_generation);
}

#[tokio::test]
async fn direct_move_batch_rejects_late_scan_when_current_directory_path_is_unchanged() {
    let workspace = tempfile::tempdir().unwrap();
    let current_directory = workspace.path().to_path_buf();
    let source = current_directory.join("old.txt");
    let target = current_directory.join("new.txt");
    std::fs::write(&source, b"late scan entry").unwrap();
    let stale_scan = file_core::scan_directory(&current_directory, Default::default())
        .await
        .unwrap();

    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(current_directory.clone());
    let stale_request = browser.next_directory_load_request(current_directory.clone());

    let moved = vec![CompletedPathMigration::new(source, target)];
    drop(browser.migrate_completed_paths(&CompletedPathMigrations::from(moved)));
    drop(browser.reload_visible_panes_after_file_operation());

    assert_eq!(
        browser.tab().current_directory().unwrap(),
        current_directory
    );
    assert_eq!(
        browser.pane().directory_load_generation,
        stale_request.generation + 1
    );
    assert!(browser.tab().entries.is_empty());

    drop(browser.accept_complete_directory_fixture(stale_request, stale_scan));
    assert!(browser.tab().entries.is_empty());
}

#[test]
fn moves_reported_during_shutdown_do_not_migrate_paths() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let source = PathBuf::from("/workspace/old");
    browser.tab_mut().location = BrowserLocation::Directory(source.join("nested"));
    browser.application_shutdown_phase =
        crate::app::application_shutdown::ApplicationShutdownPhase::ClosingWindows;

    drop(browser.update(direct_move_renamed_batch_message(vec![(
        source.clone(),
        PathBuf::from("/workspace/new"),
    )])));

    assert_eq!(
        browser.tab().current_directory().unwrap(),
        source.join("nested")
    );
}

#[test]
fn completed_rename_moves_search_results_and_origin_without_searching_again() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let source = PathBuf::from("/workspace/old");
    let destination = PathBuf::from("/workspace/new");
    browser.tab_mut().location = BrowserLocation::Directory(source.join("nested"));
    let result = source.join("nested/report.txt");
    let generation = search_with_results(&mut browser, &[result.clone()]);
    browser.select_path(result.clone());
    browser.renaming = Some(result);

    finish_queued_rename(&mut browser, source, destination.clone());

    let moved = destination.join("nested/report.txt");
    assert_eq!(browser.renaming, Some(moved.clone()));
    assert_eq!(browser.tab().entries[0].path(), moved);
    assert!(browser.tab().selected_paths.contains(&moved));
    let search = browser.active_search().unwrap();
    assert!(search.detail(&moved).is_some());
    assert_eq!(search.origin(), destination.join("nested"));
    assert_eq!(search.run.generation, generation);
    assert!(matches!(
        search.run.active_query.as_ref().unwrap().scope,
        SearchScope::Directory(_)
    ));
}

#[test]
fn completed_rename_migrates_another_pane_hidden_tab_history_and_columns() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let source = PathBuf::from("/workspace/old");
    let destination = PathBuf::from("/workspace/new");
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/workspace/active"));
    browser
        .column_return_targets
        .insert(source.join("column"), source.join("column/child"));

    let active_tab_id = 10;
    let hidden_tab_id = 11;
    let mut active_tab = BrowserTab::directory(active_tab_id, source.join("nested"));
    active_tab.selected = Some(source.join("nested/file.txt"));
    active_tab
        .selected_paths
        .insert(source.join("nested/file.txt"));
    active_tab.deepest_open_column_directory = Some(source.join("nested"));
    active_tab
        .expanded_directories
        .insert(source.join("nested"), loaded_expanded_directory());
    active_tab.back_stack = vec![
        HistoryEntry::Directory(source.join("back")),
        HistoryEntry::Directory(PathBuf::from("/workspace/old-copy")),
    ];
    active_tab.forward_stack = vec![HistoryEntry::Directory(source.join("forward"))];
    let mut hidden_tab = BrowserTab::directory(hidden_tab_id, source.join("hidden"));
    hidden_tab
        .expanded_directories
        .insert(source.join("hidden/expanded"), loaded_expanded_directory());
    hidden_tab
        .back_stack
        .push(HistoryEntry::Directory(source.join("hidden/back")));
    let mut inactive_pane = BrowserPane::with_tabs(
        BrowserPaneId(1),
        vec![active_tab, hidden_tab],
        active_tab_id,
    );
    inactive_pane.column_viewports.insert(
        source.join("nested"),
        ColumnViewport {
            offset_y: 24.0,
            height: 300.0,
        },
    );
    browser.panes.push(inactive_pane);
    browser.pane_layout = BrowserPaneLayout::Split {
        axis: SplitAxis::Horizontal,
        first: BrowserPaneId::PRIMARY,
        second: BrowserPaneId(1),
        active: BrowserPaneId::PRIMARY,
        first_portion: 500,
    };

    finish_queued_rename(&mut browser, source, destination.clone());

    assert_eq!(
        browser.tab().current_directory().unwrap(),
        PathBuf::from("/workspace/active")
    );
    let migrated_pane = browser.pane_by_id(BrowserPaneId(1)).expect("inactive pane");
    let migrated_tab = migrated_pane.tab();
    assert_eq!(
        migrated_tab.current_directory().unwrap(),
        destination.join("nested")
    );
    assert_eq!(
        migrated_tab.back_stack,
        vec![
            HistoryEntry::Directory(destination.join("back")),
            HistoryEntry::Directory(PathBuf::from("/workspace/old-copy"))
        ]
    );
    assert_eq!(
        migrated_tab.forward_stack,
        vec![HistoryEntry::Directory(destination.join("forward"))]
    );
    assert!(migrated_tab
        .expanded_directories
        .contains_key(&destination.join("nested")));
    assert!(migrated_pane
        .column_viewports
        .contains_key(&destination.join("nested")));
    assert!(migrated_pane.directory_load_generation > 0);
    let hidden_tab = migrated_pane
        .tabs
        .iter()
        .find(|tab| tab.id == hidden_tab_id)
        .expect("hidden tab");
    assert_eq!(
        hidden_tab.current_directory().unwrap(),
        destination.join("hidden")
    );
    assert_eq!(
        hidden_tab.back_stack,
        vec![HistoryEntry::Directory(destination.join("hidden/back"))]
    );
    assert!(hidden_tab
        .expanded_directories
        .contains_key(&destination.join("hidden/expanded")));
    assert_eq!(
        browser
            .column_return_targets
            .get(&destination.join("column")),
        Some(&destination.join("column/child"))
    );
}

#[test]
fn undo_and_redo_reuse_success_completion_path_migration() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let source = PathBuf::from("/workspace/old");
    let destination = PathBuf::from("/workspace/new");
    browser.tab_mut().location = BrowserLocation::Directory(source.join("nested"));

    finish_queued_rename(&mut browser, source.clone(), destination.clone());
    assert_eq!(
        browser.tab().current_directory().unwrap(),
        destination.join("nested")
    );

    let undo = browser.undo_file_operation();
    work_out_replay(&mut browser, undo);
    let undo_task_id = browser
        .operation_queue
        .tasks()
        .last()
        .expect("queued undo")
        .id;
    let undone = browser.finish_operation(
        undo_task_id,
        FileOperationCompletion::Succeeded(FileOperationOutcome::Rename {
            from: destination.clone(),
            to: source.clone(),
        }),
    );
    work_out_replay(&mut browser, undone);
    assert_eq!(
        browser.tab().current_directory().unwrap(),
        source.join("nested")
    );

    let redo = browser.redo_file_operation();
    work_out_replay(&mut browser, redo);
    let redo_task_id = browser
        .operation_queue
        .tasks()
        .last()
        .expect("queued redo")
        .id;
    drop(browser.finish_operation(
        redo_task_id,
        FileOperationCompletion::Succeeded(FileOperationOutcome::Rename {
            from: source,
            to: destination.clone(),
        }),
    ));
    assert_eq!(
        browser.tab().current_directory().unwrap(),
        destination.join("nested")
    );
}

#[test]
fn failed_move_migrates_paths_for_completed_transfers_only() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let source = PathBuf::from("/workspace/old");
    let destination = PathBuf::from("/archive/old");
    browser.tab_mut().location = BrowserLocation::Directory(source.join("nested"));

    let task_id = browser.operation_queue.enqueue(QueuedFileOperation::Move {
        transfers: vec![file_operations::QueuedTransfer::new(
            source.clone(),
            destination.clone(),
        )],
    });

    drop(browser.finish_operation(
        task_id,
        FileOperationCompletion::Failed {
            error: "second transfer failed".to_owned(),
            partial_outcome: FileOperationOutcome::Move {
                transfers: vec![file_operations::CompletedTransfer {
                    source,
                    target: destination.clone(),
                }],
                left_behind: Vec::new(),
                history_eligibility: file_operations::FileOperationHistoryEligibility::Replayable,
                metadata_loss: Default::default(),
            },
        },
    ));

    assert_eq!(
        browser.tab().current_directory().unwrap(),
        destination.join("nested")
    );
    assert_eq!(
        browser
            .operation_queue
            .tasks()
            .last()
            .and_then(|task| task.error.as_deref()),
        Some("second transfer failed")
    );
}
