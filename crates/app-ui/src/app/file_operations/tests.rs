mod path_migration;

use std::collections::HashSet;
use std::path::PathBuf;

use file_search::SearchScope;

use super::*;
use crate::app::task_driving_tests::{take_in, work_out_replay};
use crate::config;
use crate::model::{
    BrowserPane, BrowserPaneId, BrowserPaneLayout, BrowserTab, ExpandedDirectory,
    ExpandedDirectoryStatus, HistoryEntry, ListDirectorySummary, SplitAxis,
};
use crate::thumbnail_cache::ColumnViewport;
use file_operations::FileOperationOutcome;

fn remember_summary(browser: &mut FileBrowser, path: &std::path::Path, count: usize, size: u64) {
    browser
        .list_directory_summary_cache
        .remember_direct_child_count(path.to_path_buf(), count);
    let request = browser
        .list_directory_summary_cache
        .start_request(path.to_path_buf(), true)
        .expect("recursive request");
    assert!(browser.list_directory_summary_cache.store_summary(
        &request,
        ListDirectorySummary {
            direct_child_count: count,
            recursive_total_size: Some(crate::model::RecursiveTotalSize {
                bytes: size,
                complete: true,
            }),
        }
    ));
}

fn finish_queued_rename(browser: &mut FileBrowser, from: PathBuf, to: PathBuf) {
    let rename = QueuedFileOperation::Rename {
        path: from.clone(),
        new_name: to.file_name().expect("rename target name").to_os_string(),
    };
    let task_id = browser.operation_queue.enqueue(rename);
    drop(browser.finish_operation(
        task_id,
        FileOperationCompletion::Succeeded(FileOperationOutcome::Rename { from, to }),
    ));
}

fn loaded_expanded_directory() -> ExpandedDirectory {
    ExpandedDirectory {
        entries: Default::default(),
        listing_source: None,
        status: ExpandedDirectoryStatus::Loaded,
        load_generation: 0,
        load_cancel: None,
        directory_order_phase: crate::model::DirectoryOrderPhase::Ready {
            field: file_core::SortField::Name,
            direction: file_core::SortDirection::Ascending,
        },
    }
}

/// 清掉最后一行，左下角那一条跟着没了，开着的列表也收起；还剩没做完的就照样开着。
#[test]
fn clearing_the_last_task_row_closes_the_task_list() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let running = browser
        .operation_queue
        .enqueue(QueuedFileOperation::CreateDirectory {
            parent: PathBuf::from("/running"),
        });
    let finished = browser
        .operation_queue
        .enqueue(QueuedFileOperation::CreateDirectory {
            parent: PathBuf::from("/finished"),
        });
    browser.operation_queue.finish(
        finished,
        file_operations::FileOperationFinish::Succeeded(file_operations::Landing::Nowhere),
    );
    drop(browser.update(Message::FileOperationIndicatorPressed));

    drop(browser.update(Message::FileOperationClearFinishedRequested));
    assert!(
        browser.operation_queue.is_panel_open(),
        "one is still running"
    );

    browser.operation_queue.finish(
        running,
        file_operations::FileOperationFinish::Succeeded(file_operations::Landing::Nowhere),
    );
    drop(browser.update(Message::FileOperationClearRequested(running)));
    assert!(!browser.operation_queue.is_panel_open());
}

#[test]
fn file_operation_events_preserve_queue_panel_visibility() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());

    drop(browser.enqueue_file_operation(QueuedFileOperation::Copy {
        transfers: vec![file_operations::QueuedTransfer::new(
            PathBuf::from("/workspace/copy-source"),
            PathBuf::from("/workspace/copy-target"),
        )],
    }));
    assert!(!browser.operation_queue.is_panel_open());
    assert_eq!(browser.operation_queue.unread_count(), 1);

    drop(browser.update(Message::FileOperationIndicatorPressed));
    assert!(browser.operation_queue.is_panel_open());
    assert_eq!(browser.operation_queue.unread_count(), 0);

    drop(browser.enqueue_file_operation(QueuedFileOperation::Move {
        transfers: vec![file_operations::QueuedTransfer::new(
            PathBuf::from("/workspace/move-source"),
            PathBuf::from("/workspace/move-target"),
        )],
    }));
    assert!(browser.operation_queue.is_panel_open());
    assert_eq!(browser.operation_queue.unread_count(), 0);

    drop(browser.update(Message::FileOperationIndicatorPressed));
    assert!(!browser.operation_queue.is_panel_open());

    drop(
        browser.enqueue_file_operation(QueuedFileOperation::CreateDirectory {
            parent: PathBuf::from("/workspace"),
        }),
    );
    assert!(!browser.operation_queue.is_panel_open());
    assert_eq!(browser.operation_queue.unread_count(), 1);
}

#[test]
fn progress_and_completion_keep_queue_panel_closed() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());

    drop(
        browser.enqueue_file_operation(QueuedFileOperation::CreateDirectory {
            parent: PathBuf::from("/workspace"),
        }),
    );
    let task_id = browser
        .operation_queue
        .tasks()
        .last()
        .expect("queued operation")
        .id;
    assert!(!browser.operation_queue.is_panel_open());

    drop(browser.update(Message::FileOperationProgressed(
        task_id,
        file_operations::FileOperationProgressUpdate::IndeterminateItems {
            completed: 1,
            total: 2,
        },
    )));
    assert!(!browser.operation_queue.is_panel_open());

    drop(browser.finish_operation(
        task_id,
        FileOperationCompletion::Succeeded(FileOperationOutcome::NoHistory),
    ));
    assert!(!browser.operation_queue.is_panel_open());
}

#[test]
fn duplicate_completion_is_rejected_before_history_side_effects() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let source = PathBuf::from("/workspace/old.txt");
    let destination = PathBuf::from("/workspace/new.txt");
    let rename = QueuedFileOperation::Rename {
        path: source.clone(),
        new_name: "new.txt".into(),
    };
    let task_id = browser.operation_queue.enqueue(rename);
    let completion = FileOperationCompletion::Succeeded(FileOperationOutcome::Rename {
        from: source,
        to: destination,
    });

    drop(browser.finish_operation(task_id, completion.clone()));
    drop(browser.finish_operation(task_id, completion));

    assert_eq!(browser.operation_history.undo_depth(), 1);
}

/// 进入一次搜索并收下一页结果；返回这次搜索的代号。
fn search_with_results(browser: &mut FileBrowser, hits: &[PathBuf]) -> u64 {
    drop(browser.update_search_input("report".to_owned()));
    drop(browser.restart_active_search());
    let request = browser
        .active_search()
        .unwrap()
        .run
        .pending_indexed_request
        .expect("pending indexed request");
    let hits = hits
        .iter()
        .map(|path| file_search::SearchHit {
            display_name: path.file_name().unwrap().to_string_lossy().into_owned(),
            path: path.clone(),
            kind: file_search::SearchFileKind::File,
            size: 0,
            modified_ms: None,
            accessed_ms: None,
            created_ms: None,
            rank: 1.0,
            snippet: Some("a report line".to_owned()),
            match_source: file_search::MatchSource::Content,
            tags: Vec::new(),
        })
        .collect();
    drop(browser.accept_search_results(
        request,
        crate::model::IndexedSearchOutcome::Batch(file_search::SearchResultBatch {
            query_id: request.run.generation,
            hits,
            next_cursor: None,
            finished: true,
        }),
    ));
    request.run.generation
}

#[test]
fn completed_delete_removes_results_without_searching_again() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let root = tempfile::tempdir().unwrap();
    browser.tab_mut().location = BrowserLocation::Directory(root.path().to_path_buf());
    let obsolete = root.path().join("obsolete.txt");
    let kept = root.path().join("kept.txt");
    let generation = search_with_results(&mut browser, &[obsolete.clone(), kept.clone()]);
    let task_id = browser
        .operation_queue
        .enqueue(QueuedFileOperation::DeletePermanently {
            paths: vec![obsolete.clone()],
        });

    drop(browser.finish_operation(
        task_id,
        FileOperationCompletion::Succeeded(FileOperationOutcome::NoHistory),
    ));

    let remaining = browser
        .tab()
        .entries
        .iter()
        .map(|entry| entry.path().to_path_buf())
        .collect::<Vec<_>>();
    assert_eq!(remaining, vec![kept]);
    let search = browser.active_search().unwrap();
    assert!(search.detail(&obsolete).is_none());
    assert_eq!(search.run.generation, generation);
}

/// 复制、移动不写状态库：没有状态库时撤销移动照样立刻开始。
#[test]
fn undoing_a_move_runs_without_a_state_database() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let source = PathBuf::from("/workspace/source");
    let target = PathBuf::from("/workspace/target");
    browser
        .operation_history
        .record(crate::operation_history::TaskEnd::Completed(
            FileOperationOutcome::Move {
                transfers: vec![file_operations::CompletedTransfer {
                    source: source.clone(),
                    target: target.clone(),
                }],
                left_behind: Vec::new(),
                history_eligibility: file_operations::FileOperationHistoryEligibility::Replayable,
                metadata_loss: Default::default(),
            },
        ));

    let undo = browser.undo_file_operation();
    work_out_replay(&mut browser, undo);

    assert!(browser.current_error().is_none());
    let [task] = browser.operation_queue.tasks() else {
        panic!("the undo is running");
    };
    assert!(matches!(
        &*task.operation,
        QueuedFileOperation::Move { transfers } if transfers[0].source == target && transfers[0].target == source
    ));
    assert!(browser.operation_history.is_replaying(task.id));
}

#[test]
fn successful_trash_focuses_the_next_entry() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let first = PathBuf::from("/workspace/first.txt");
    let deleted = PathBuf::from("/workspace/deleted.txt");
    let next = PathBuf::from("/workspace/next.txt");
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/workspace"));
    browser
        .tab_mut()
        .choose_view_mode(crate::model::BrowserViewMode::Columns);
    browser.tab_mut().directory_collection_phase = crate::model::DirectoryCollectionPhase::Ready;
    browser.tab_mut().entries = vec![
        file_core::DirectoryEntry::new(
            first.clone(),
            file_core::FileKind::File,
            file_core::EntryMetadata::default(),
            false,
        ),
        file_core::DirectoryEntry::new(
            deleted.clone(),
            file_core::FileKind::File,
            file_core::EntryMetadata::default(),
            false,
        ),
        file_core::DirectoryEntry::new(
            next.clone(),
            file_core::FileKind::File,
            file_core::EntryMetadata::default(),
            false,
        ),
    ]
    .into();

    browser.select_path(deleted.clone());

    let task_id = browser.operation_queue.enqueue(QueuedFileOperation::Trash {
        paths: vec![deleted.clone()],
    });

    let finished = browser.finish_operation(
        task_id,
        FileOperationCompletion::Succeeded(FileOperationOutcome::Trash {
            entries: Vec::new(),
            untrashable: Vec::new(),
        }),
    );
    take_in(&mut browser, finished, |message| {
        matches!(message, Message::FocusedEntryRemoved { .. })
    });

    assert_eq!(browser.tab().selected, Some(next.clone()));
    assert_eq!(browser.tab().selected_paths, HashSet::from([next]));
}

/// 列表里展开着一个空文件夹，它下面那句「没有项目」不是条目：删掉它前面、后面的，焦点都落在紧接着的条目上。
#[test]
fn the_focus_steps_over_rows_that_are_not_entries() {
    let path = |name: &str| PathBuf::from("/workspace").join(name);
    for (deleted, next) in [("a.txt", "empty"), ("b.txt", "c.txt"), ("c.txt", "b.txt")] {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        let entry = |name: &str, kind| {
            let metadata = file_core::EntryMetadata::default();
            file_core::DirectoryEntry::new(path(name), kind, metadata, false)
        };
        let tab = browser.tab_mut();
        tab.location = BrowserLocation::Directory(PathBuf::from("/workspace"));
        tab.choose_view_mode(crate::model::BrowserViewMode::List);
        tab.directory_collection_phase = crate::model::DirectoryCollectionPhase::Ready;
        tab.entries = vec![
            entry("a.txt", file_core::FileKind::File),
            entry("empty", file_core::FileKind::Directory),
            entry("b.txt", file_core::FileKind::File),
            entry("c.txt", file_core::FileKind::File),
        ]
        .into();
        tab.expanded_directories.insert(
            path("empty"),
            crate::model::ExpandedDirectory {
                entries: Vec::new().into(),
                listing_source: None,
                status: crate::model::ExpandedDirectoryStatus::Loaded,
                load_generation: 0,
                load_cancel: None,
                directory_order_phase: tab.directory_order_phase,
            },
        );
        browser.select_path(path(deleted));

        let task_id = browser.operation_queue.enqueue(QueuedFileOperation::Trash {
            paths: vec![path(deleted)],
        });
        let outcome = FileOperationOutcome::Trash {
            entries: Vec::new(),
            untrashable: Vec::new(),
        };
        let finished =
            browser.finish_operation(task_id, FileOperationCompletion::Succeeded(outcome));
        take_in(&mut browser, finished, |message| {
            matches!(message, Message::FocusedEntryRemoved { .. })
        });

        assert_eq!(browser.tab().selected, Some(path(next)), "删了 {deleted}");
    }
}

#[test]
fn untrashable_items_stay_selected_and_ask_to_delete_permanently() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let trashed = PathBuf::from("/workspace/trashed.txt");
    let kept = PathBuf::from("/workspace/kept.txt");
    browser.tab_mut().entries = [&trashed, &kept]
        .into_iter()
        .map(|path| {
            file_core::DirectoryEntry::new(
                path.clone(),
                file_core::FileKind::File,
                file_core::EntryMetadata::default(),
                false,
            )
        })
        .collect::<Vec<_>>()
        .into();
    browser.select_path(kept.clone());
    let task_id = browser.operation_queue.enqueue(QueuedFileOperation::Trash {
        paths: vec![trashed, kept.clone()],
    });

    drop(browser.finish_operation(
        task_id,
        FileOperationCompletion::Succeeded(FileOperationOutcome::Trash {
            entries: Vec::new(),
            untrashable: vec![kept.clone()],
        }),
    ));

    // 没扔进去的不能留一条「已完成」：框里在问了。
    assert!(browser.operation_queue.tasks().is_empty());
    assert_eq!(browser.tab().selected, Some(kept.clone()));
    assert!(matches!(
        &browser.destructive_action_confirmation,
        Some(DestructiveActionConfirmation::DeleteUntrashable { paths }) if paths == &vec![kept.clone()]
    ));
    drop(browser.confirm_destructive_action());
    assert!(browser.operation_queue.tasks().iter().any(|task| matches!(
        &*task.operation,
        QueuedFileOperation::DeletePermanently { paths } if paths == &vec![kept.clone()]
    )));
}

#[test]
fn finished_delete_operation_only_invalidates_affected_directory_chain() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let root = PathBuf::from("/workspace");
    let current_dir = root.join("project");
    let deleted_child = current_dir.join("todo.txt");
    let unrelated = root.join("archive");

    browser.tab_mut().location = BrowserLocation::Directory(current_dir.clone());
    browser.tab_mut().directory_collection_phase = crate::model::DirectoryCollectionPhase::Ready;

    remember_summary(&mut browser, &root, 3, 4096);
    remember_summary(&mut browser, &current_dir, 2, 2048);
    remember_summary(&mut browser, &unrelated, 1, 512);

    let task_id = browser
        .operation_queue
        .enqueue(QueuedFileOperation::DeletePermanently {
            paths: vec![deleted_child],
        });

    drop(browser.finish_operation(
        task_id,
        FileOperationCompletion::Succeeded(FileOperationOutcome::NoHistory),
    ));

    assert!(browser
        .list_directory_summary_cache
        .summary_for_path(&current_dir)
        .is_none());
    assert!(browser
        .list_directory_summary_cache
        .summary_for_path(&root)
        .is_none());
    assert!(browser
        .list_directory_summary_cache
        .summary_for_path(&unrelated)
        .is_some());
}

#[test]
fn finished_directory_delete_operation_clears_cached_descendant_summaries() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let root = PathBuf::from("/workspace");
    let current_dir = root.join("project");
    let deleted_directory = current_dir.join("src");
    let deleted_descendant = deleted_directory.join("nested");
    let unrelated = root.join("archive");

    browser.tab_mut().location = BrowserLocation::Directory(current_dir.clone());
    browser.tab_mut().directory_collection_phase = crate::model::DirectoryCollectionPhase::Ready;

    remember_summary(&mut browser, &root, 3, 4096);
    remember_summary(&mut browser, &current_dir, 2, 2048);
    remember_summary(&mut browser, &deleted_directory, 4, 1536);
    remember_summary(&mut browser, &deleted_descendant, 1, 256);
    remember_summary(&mut browser, &unrelated, 1, 512);

    let task_id = browser
        .operation_queue
        .enqueue(QueuedFileOperation::DeletePermanently {
            paths: vec![deleted_directory],
        });

    drop(browser.finish_operation(
        task_id,
        FileOperationCompletion::Succeeded(FileOperationOutcome::NoHistory),
    ));

    assert!(browser
        .list_directory_summary_cache
        .summary_for_path(&current_dir)
        .is_none());
    assert!(browser
        .list_directory_summary_cache
        .summary_for_path(&root)
        .is_none());
    assert!(browser
        .list_directory_summary_cache
        .summary_for_path(&deleted_descendant)
        .is_none());
    assert!(browser
        .list_directory_summary_cache
        .summary_for_path(&unrelated)
        .is_some());
}

#[test]
fn copy_with_metadata_loss_finishes_as_success_with_warning() {
    let mut metadata_loss = file_core::MetadataLossSummary::default();
    metadata_loss.record(
        std::path::Path::new("/usb/a.txt"),
        std::collections::BTreeSet::from([file_core::MetadataKind::Permissions]),
    );
    let completion = FileOperationCompletion::Succeeded(FileOperationOutcome::Copy {
        transfers: Vec::new(),
        left_behind: Vec::new(),
        history_eligibility: file_operations::FileOperationHistoryEligibility::NotReplayable,
        metadata_loss,
    });

    // 文案语言取决于全局当前语言,两种语言下文件名都会原样出现。
    assert!(matches!(
        queue_finish(&completion, file_operations::Landing::Nowhere),
        FileOperationFinish::SucceededWithWarning(warning, _) if warning.contains("a.txt")
    ));
}
