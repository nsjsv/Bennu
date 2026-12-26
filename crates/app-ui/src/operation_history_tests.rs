use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use file_core::{CompletedBatchRename, MetadataKind, MetadataLossSummary, TrashRestoreEntry};
use file_operations::{
    path_after_completed_migrations, CompletedTransfer, FileOperationHistoryEligibility,
    KeptNewFolder,
};
use tokio::sync::Mutex;

use super::*;

static TRASH_ENVIRONMENT_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

struct ScopedEnvironmentVariable {
    name: &'static str,
    previous: Option<OsString>,
}

impl ScopedEnvironmentVariable {
    fn set(name: &'static str, value: &Path) -> Self {
        let previous = std::env::var_os(name);
        std::env::set_var(name, value);
        Self { name, previous }
    }
}

impl Drop for ScopedEnvironmentVariable {
    fn drop(&mut self) {
        if let Some(previous) = self.previous.take() {
            std::env::set_var(self.name, previous);
        } else {
            std::env::remove_var(self.name);
        }
    }
}

/// 测试用的任务队列：按顺序发任务 id，记下放进来的操作。
#[derive(Default)]
pub(super) struct FakeQueue {
    pub(super) operations: Vec<(u64, QueuedFileOperation)>,
}

impl FakeQueue {
    pub(super) fn enqueue(&mut self, operation: QueuedFileOperation) -> u64 {
        let task_id = self.operations.len() as u64 + 1;
        self.operations.push((task_id, operation));
        task_id
    }

    pub(super) fn last(&self) -> (u64, QueuedFileOperation) {
        self.operations
            .last()
            .cloned()
            .expect("an operation was queued")
    }
}

pub(super) fn request(
    history: &mut FileOperationHistory,
    queue: &mut FakeQueue,
    direction: HistoryDirection,
) {
    let work = history.request(direction);
    work_out(history, work, &mut |operation| queue.enqueue(operation));
}

/// 平时在后台做的换算就地做完。
pub(super) fn work_out(
    history: &mut FileOperationHistory,
    mut work: Option<ReplayWork>,
    enqueue: &mut EnqueueOperation<'_>,
) {
    while let Some(next) = work {
        work = history.accept_replay_advance(next.carry_out(), enqueue);
    }
}

pub(super) fn end_replay(
    history: &mut FileOperationHistory,
    queue: &mut FakeQueue,
    task_id: u64,
    end: TaskEnd,
) {
    let work = history.accept_replay_end(task_id, end);
    work_out(history, work, &mut |operation| queue.enqueue(operation));
}

pub(super) fn entry(item: FileOperationHistoryItem) -> HistoryEntry {
    HistoryEntry {
        items: vec![item],
        ..HistoryEntry::default()
    }
}

pub(super) fn transfer(source: &str, target: &str) -> CompletedTransfer {
    CompletedTransfer {
        source: PathBuf::from(source),
        target: PathBuf::from(target),
    }
}

#[test]
fn completed_path_migrations_are_component_aware_longest_and_single_pass() {
    let outcome = FileOperationOutcome::BatchRename {
        renames: vec![
            CompletedBatchRename {
                from: PathBuf::from("/workspace/old"),
                to: PathBuf::from("/workspace/new"),
            },
            CompletedBatchRename {
                from: PathBuf::from("/workspace/new"),
                to: PathBuf::from("/workspace/final"),
            },
            CompletedBatchRename {
                from: PathBuf::from("/workspace/old/nested"),
                to: PathBuf::from("/workspace/special"),
            },
        ],
    };
    let migrations: file_operations::CompletedPathMigrations =
        outcome.completed_path_migrations().into();

    assert_eq!(
        path_after_completed_migrations(Path::new("/workspace/old"), &migrations),
        PathBuf::from("/workspace/new")
    );
    assert_eq!(
        path_after_completed_migrations(Path::new("/workspace/old/file.txt"), &migrations),
        PathBuf::from("/workspace/new/file.txt")
    );
    assert_eq!(
        path_after_completed_migrations(Path::new("/workspace/old-copy"), &migrations),
        PathBuf::from("/workspace/old-copy")
    );
    assert_eq!(
        path_after_completed_migrations(Path::new("/workspace/old/nested/file.txt"), &migrations,),
        PathBuf::from("/workspace/special/file.txt")
    );
    assert_eq!(
        path_after_completed_migrations(Path::new("/workspace/new/file.txt"), &migrations),
        PathBuf::from("/workspace/final/file.txt")
    );
}

#[test]
fn non_replayable_move_still_reports_completed_path_migration() {
    let outcome = FileOperationOutcome::Move {
        transfers: vec![transfer("/workspace/old", "/archive/old")],
        left_behind: Vec::new(),
        history_eligibility: FileOperationHistoryEligibility::NotReplayable,
        metadata_loss: Default::default(),
    };
    let migrations: file_operations::CompletedPathMigrations =
        outcome.completed_path_migrations().into();
    let mut history = FileOperationHistory::new();

    history.record(TaskEnd::Completed(outcome));

    assert_eq!(
        path_after_completed_migrations(Path::new("/workspace/old/child"), &migrations),
        PathBuf::from("/archive/old/child")
    );
    assert!(history.next_undo_operation().is_none());
}

#[test]
fn undo_move_reverses_completed_transfers() {
    let item = FileOperationHistoryItem::Move {
        transfers: vec![transfer("/a/one", "/b/one"), transfer("/a/two", "/b/two")],
    };

    let operation = item.undo_operation();

    let QueuedFileOperation::Move { transfers, .. } = operation else {
        panic!("expected move");
    };
    assert_eq!(transfers[0].source, PathBuf::from("/b/two"));
    assert_eq!(transfers[0].target, PathBuf::from("/a/two"));
    assert_eq!(transfers[1].source, PathBuf::from("/b/one"));
    assert_eq!(transfers[1].target, PathBuf::from("/a/one"));
}

#[test]
fn undo_and_redo_rename_keep_non_utf8_name_bytes() {
    use std::os::unix::ffi::OsStrExt;

    let original = PathBuf::from(std::ffi::OsStr::from_bytes(b"/docs/caf\xe9.txt"));
    let renamed = PathBuf::from(std::ffi::OsStr::from_bytes(b"/docs/na\xefve.txt"));
    let item = FileOperationHistoryItem::Rename {
        from: original.clone(),
        to: renamed.clone(),
    };

    let QueuedFileOperation::Rename { path, new_name } = item.undo_operation() else {
        panic!("expected an undo rename");
    };
    assert_eq!(path, renamed);
    assert_eq!(new_name.as_bytes(), b"caf\xe9.txt");

    let QueuedFileOperation::Rename { path, new_name } = item.redo_operation() else {
        panic!("expected a redo rename");
    };
    assert_eq!(path, original);
    assert_eq!(new_name.as_bytes(), b"na\xefve.txt");
}

pub(super) fn moved(transfers: Vec<CompletedTransfer>) -> FileOperationOutcome {
    FileOperationOutcome::Move {
        transfers,
        left_behind: Vec::new(),
        history_eligibility: FileOperationHistoryEligibility::Replayable,
        metadata_loss: MetadataLossSummary::default(),
    }
}

#[test]
fn stopped_task_keeps_undo_for_the_part_that_finished() {
    let mut history = FileOperationHistory::new();
    history
        .redo_stack
        .push(entry(FileOperationHistoryItem::CreateEmptyFile {
            path: PathBuf::from("/tmp/New File"),
        }));

    history.record(TaskEnd::Canceled(FileOperationOutcome::NoHistory));
    assert_eq!(history.redo_stack.len(), 1);

    history.record(TaskEnd::Canceled(moved(vec![transfer("/a/one", "/b/one")])));
    assert!(history.redo_stack.is_empty());
    let undo = history
        .next_undo_operation()
        .expect("undo the finished move");
    let QueuedFileOperation::Move { transfers, .. } = undo else {
        panic!("expected undo move");
    };
    assert_eq!(transfers[0].source, PathBuf::from("/b/one"));
}

#[test]
fn stopped_trash_keeps_undo_for_items_already_in_trash() {
    let mut history = FileOperationHistory::new();
    let entry = TrashRestoreEntry::from_historical_paths(
        PathBuf::from("/trash/files/a"),
        PathBuf::from("/trash/info/a.trashinfo"),
        PathBuf::from("/workspace/a"),
    );

    history.record(TaskEnd::Canceled(FileOperationOutcome::Trash {
        entries: vec![entry.clone()],
        untrashable: Vec::new(),
    }));

    let undo = history
        .next_undo_operation()
        .expect("undo the trashed item");
    assert!(matches!(undo, QueuedFileOperation::Restore { entries } if entries == vec![entry]));
}

#[test]
fn failed_undo_move_splits_completed_and_remaining_transfers() {
    let mut history = FileOperationHistory::new();
    let mut queue = FakeQueue::default();
    history
        .undo_stack
        .push(entry(FileOperationHistoryItem::Move {
            transfers: vec![transfer("/a/one", "/b/one"), transfer("/a/two", "/b/two")],
        }));
    request(&mut history, &mut queue, HistoryDirection::Undo);
    let (task_id, _) = queue.last();

    end_replay(
        &mut history,
        &mut queue,
        task_id,
        TaskEnd::Canceled(moved(vec![transfer("/b/two", "/a/two")])),
    );

    let remaining_undo = history
        .next_undo_operation()
        .expect("remaining undo transfer");
    let QueuedFileOperation::Move {
        transfers: remaining_undo_transfers,
        ..
    } = remaining_undo
    else {
        panic!("expected remaining undo move");
    };
    assert_eq!(remaining_undo_transfers.len(), 1);
    assert_eq!(remaining_undo_transfers[0].source, PathBuf::from("/b/one"));
    assert_eq!(remaining_undo_transfers[0].target, PathBuf::from("/a/one"));

    let completed_redo = history
        .next_redo_operation()
        .expect("completed transfer redo");
    let QueuedFileOperation::Move {
        transfers: completed_redo_transfers,
        ..
    } = completed_redo
    else {
        panic!("expected completed redo move");
    };
    assert_eq!(completed_redo_transfers.len(), 1);
    assert_eq!(completed_redo_transfers[0].source, PathBuf::from("/a/two"));
    assert_eq!(completed_redo_transfers[0].target, PathBuf::from("/b/two"));
}

#[test]
fn failed_redo_move_splits_completed_and_remaining_transfers() {
    let mut history = FileOperationHistory::new();
    let mut queue = FakeQueue::default();
    history
        .redo_stack
        .push(entry(FileOperationHistoryItem::Move {
            transfers: vec![transfer("/a/one", "/b/one"), transfer("/a/two", "/b/two")],
        }));
    request(&mut history, &mut queue, HistoryDirection::Redo);
    let (task_id, _) = queue.last();

    end_replay(
        &mut history,
        &mut queue,
        task_id,
        TaskEnd::Canceled(moved(vec![transfer("/a/one", "/b/one")])),
    );

    let remaining_redo = history
        .next_redo_operation()
        .expect("remaining redo transfer");
    let QueuedFileOperation::Move {
        transfers: remaining_redo_transfers,
        ..
    } = remaining_redo
    else {
        panic!("expected remaining redo move");
    };
    assert_eq!(remaining_redo_transfers.len(), 1);
    assert_eq!(remaining_redo_transfers[0].source, PathBuf::from("/a/two"));
    assert_eq!(remaining_redo_transfers[0].target, PathBuf::from("/b/two"));

    let completed_undo = history
        .next_undo_operation()
        .expect("completed transfer undo");
    let QueuedFileOperation::Move {
        transfers: completed_undo_transfers,
        ..
    } = completed_undo
    else {
        panic!("expected completed undo move");
    };
    assert_eq!(completed_undo_transfers.len(), 1);
    assert_eq!(completed_undo_transfers[0].source, PathBuf::from("/b/one"));
    assert_eq!(completed_undo_transfers[0].target, PathBuf::from("/a/one"));
}

fn metadata_loss_on(paths: &[&str]) -> MetadataLossSummary {
    let mut summary = MetadataLossSummary::default();
    for path in paths {
        summary.record(
            Path::new(path),
            std::collections::BTreeSet::from([
                MetadataKind::Permissions,
                MetadataKind::ExtendedAttributes,
            ]),
        );
    }
    summary
}

fn copy_outcome(
    history_eligibility: FileOperationHistoryEligibility,
    metadata_loss: MetadataLossSummary,
) -> FileOperationOutcome {
    FileOperationOutcome::Copy {
        transfers: vec![transfer("/workspace/a.txt", "/usb/a.txt")],
        left_behind: Vec::new(),
        history_eligibility,
        metadata_loss,
    }
}

#[test]
fn copy_without_metadata_loss_has_no_warning() {
    let outcome = copy_outcome(
        FileOperationHistoryEligibility::Replayable,
        MetadataLossSummary::default(),
    );
    assert!(outcome
        .completion_warning(bennu_localization::UiLanguage::English)
        .is_none());
}

#[test]
fn copy_metadata_loss_warns_and_keeps_undo_history() {
    let outcome = copy_outcome(
        FileOperationHistoryEligibility::Replayable,
        metadata_loss_on(&["/usb/a.txt"]),
    );
    let mut history = FileOperationHistory::new();
    history.record(TaskEnd::Completed(outcome.clone()));

    assert_eq!(
        outcome
            .completion_warning(bennu_localization::UiLanguage::English)
            .as_deref(),
        Some(
            "Some file attributes could not be preserved: a.txt (permissions, extended attributes)"
        )
    );
    assert!(history.next_undo_operation().is_some());
}

#[test]
fn non_replayable_copy_still_warns_without_undo_history() {
    let outcome = copy_outcome(
        FileOperationHistoryEligibility::NotReplayable,
        metadata_loss_on(&["/usb/a.txt"]),
    );
    let mut history = FileOperationHistory::new();
    history.record(TaskEnd::Completed(outcome.clone()));

    assert!(outcome
        .completion_warning(bennu_localization::UiLanguage::English)
        .is_some());
    assert!(history.next_undo_operation().is_none());
}

#[test]
fn move_metadata_loss_warning_counts_entries_beyond_samples() {
    let paths = (0..7)
        .map(|index| format!("/usb/file-{index}.txt"))
        .collect::<Vec<_>>();
    let outcome = FileOperationOutcome::Move {
        transfers: vec![transfer("/workspace/dir", "/usb/dir")],
        left_behind: Vec::new(),
        history_eligibility: FileOperationHistoryEligibility::Replayable,
        metadata_loss: metadata_loss_on(&paths.iter().map(String::as_str).collect::<Vec<_>>()),
    };

    let warning = outcome
        .completion_warning(bennu_localization::UiLanguage::English)
        .expect("metadata loss warning");

    assert!(warning.contains("file-4.txt (permissions, extended attributes)"));
    assert!(!warning.contains("file-5.txt"));
    assert!(warning.ends_with("... (+2)"));
}

#[test]
fn metadata_loss_warning_is_built_in_chinese() {
    let outcome = copy_outcome(
        FileOperationHistoryEligibility::Replayable,
        metadata_loss_on(&["/usb/a.txt"]),
    );
    assert_eq!(
        outcome
            .completion_warning(bennu_localization::UiLanguage::Chinese)
            .as_deref(),
        Some("部分文件属性未能保留：a.txt（权限、扩展属性）")
    );
}

#[tokio::test(flavor = "current_thread")]
async fn trashed_entry_creates_an_executable_undo_entry() {
    let _environment_guard = TRASH_ENVIRONMENT_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .await;
    let fixture = tempfile::tempdir().unwrap();
    let _xdg_data_home =
        ScopedEnvironmentVariable::set("XDG_DATA_HOME", &fixture.path().join("data"));
    let source = fixture.path().join("tracked.txt");
    std::fs::write(&source, b"payload").unwrap();
    let entry = file_core::trash_path(&source, tokio_util::sync::CancellationToken::new())
        .await
        .unwrap();
    let mut history = FileOperationHistory::new();
    history.record(TaskEnd::Completed(FileOperationOutcome::Trash {
        entries: vec![entry.clone()],
        untrashable: Vec::new(),
    }));

    let undo = history.next_undo_operation().expect("verified undo entry");
    let QueuedFileOperation::Restore { mut entries } = undo else {
        panic!("expected restore operation");
    };
    assert_eq!(entries.len(), 1);
    assert!(entries[0].has_verified_identity());
    file_core::delete_trash_entry(entries.remove(0))
        .await
        .unwrap();
}

#[test]
fn normal_operation_clears_redo_stack() {
    let mut history = FileOperationHistory::new();
    let mut queue = FakeQueue::default();
    history
        .undo_stack
        .push(entry(FileOperationHistoryItem::CreateEmptyFile {
            path: PathBuf::from("/tmp/New File"),
        }));
    request(&mut history, &mut queue, HistoryDirection::Undo);
    let (task_id, _) = queue.last();
    end_replay(
        &mut history,
        &mut queue,
        task_id,
        TaskEnd::Completed(FileOperationOutcome::Trash {
            entries: Vec::new(),
            untrashable: Vec::new(),
        }),
    );
    assert_eq!(history.redo_stack.len(), 1);

    history.record(TaskEnd::Completed(FileOperationOutcome::CreateDirectory {
        path: PathBuf::from("/tmp/New Folder"),
    }));

    assert!(history.redo_stack.is_empty());
    assert_eq!(history.undo_stack.len(), 1);
}

fn advanced_new_folder_outcome(moved: Vec<CompletedTransfer>) -> FileOperationOutcome {
    FileOperationOutcome::CreateDirectories {
        parent: PathBuf::from("/docs"),
        leaves: vec!["p/q".to_owned(), "r".to_owned()],
        leaf_paths: vec![PathBuf::from("/docs/p/q"), PathBuf::from("/docs/r 2")],
        created: vec![
            PathBuf::from("/docs/p"),
            PathBuf::from("/docs/p/q"),
            PathBuf::from("/docs/r 2"),
        ],
        moved,
    }
}

#[test]
fn undoing_an_advanced_new_folder_with_moved_items_moves_them_back() {
    let mut history = FileOperationHistory::new();
    history.record(TaskEnd::Completed(advanced_new_folder_outcome(vec![
        CompletedTransfer {
            source: PathBuf::from("/docs/a.txt"),
            target: PathBuf::from("/docs/p/q/a.txt"),
        },
    ])));

    let operation = history.next_undo_operation().expect("undo operation");

    let QueuedFileOperation::UngatherNewFolder {
        directory,
        restore_targets,
        created_directories,
    } = operation
    else {
        panic!("expected ungather, got {operation:?}");
    };
    assert_eq!(directory, PathBuf::from("/docs/p/q"));
    assert_eq!(restore_targets, [PathBuf::from("/docs/a.txt")]);
    assert_eq!(
        created_directories,
        [
            PathBuf::from("/docs/p"),
            PathBuf::from("/docs/p/q"),
            PathBuf::from("/docs/r 2")
        ]
    );
}

/// 撤销时移进去的都回了原位，重做就照样再建、再移进去。
#[test]
fn redoing_an_advanced_new_folder_moves_the_items_in_again() {
    let mut history = FileOperationHistory::new();
    let mut queue = FakeQueue::default();
    history.record(TaskEnd::Completed(advanced_new_folder_outcome(vec![
        transfer("/docs/a.txt", "/docs/p/q/a.txt"),
    ])));
    request(&mut history, &mut queue, HistoryDirection::Undo);
    let (task_id, _) = queue.last();
    let undone = TaskEnd::Completed(FileOperationOutcome::NewFolderUngathered {
        kept_directories: Vec::new(),
    });
    end_replay(&mut history, &mut queue, task_id, undone);

    assert_eq!(
        history.next_redo_operation(),
        Some(QueuedFileOperation::CreateDirectories {
            parent: PathBuf::from("/docs"),
            names: vec!["p/q".to_owned(), "r".to_owned()],
            gather_sources: vec![PathBuf::from("/docs/a.txt")],
        })
    );
}

#[test]
fn undoing_an_advanced_new_folder_without_moved_items_trashes_its_top_level_folders() {
    let mut history = FileOperationHistory::new();
    history.record(TaskEnd::Completed(advanced_new_folder_outcome(Vec::new())));

    let operation = history.next_undo_operation().expect("undo operation");

    let QueuedFileOperation::Trash { paths } = operation else {
        panic!("expected trash, got {operation:?}");
    };
    assert_eq!(
        paths,
        [PathBuf::from("/docs/p"), PathBuf::from("/docs/r 2")]
    );
}

#[test]
fn undoing_a_gather_removes_only_the_gathered_folder() {
    let mut history = FileOperationHistory::new();
    history.record(TaskEnd::Completed(
        FileOperationOutcome::GatheredIntoNewFolder {
            directory: PathBuf::from("/docs/新建文件夹"),
            moved: vec![CompletedTransfer {
                source: PathBuf::from("/docs/a.txt"),
                target: PathBuf::from("/docs/新建文件夹/a.txt"),
            }],
        },
    ));

    let operation = history.next_undo_operation().expect("undo operation");

    let QueuedFileOperation::UngatherNewFolder {
        created_directories,
        ..
    } = operation
    else {
        panic!("expected ungather, got {operation:?}");
    };
    assert_eq!(created_directories, [PathBuf::from("/docs/新建文件夹")]);
}

#[test]
fn ungathering_that_keeps_a_new_folder_warns_with_its_path_and_reason() {
    let outcome = FileOperationOutcome::NewFolderUngathered {
        kept_directories: vec![KeptNewFolder {
            path: PathBuf::from("/docs/新建文件夹"),
            reason: "Directory not empty (os error 39)".to_owned(),
        }],
    };

    assert_eq!(
        outcome
            .completion_warning(bennu_localization::UiLanguage::English)
            .as_deref(),
        Some(
            "Items were moved back, but these new folders could not be removed: \
             /docs/新建文件夹 (Directory not empty (os error 39))"
        )
    );
    assert_eq!(
        outcome
            .completion_warning(bennu_localization::UiLanguage::Chinese)
            .as_deref(),
        Some(
            "条目已移回原处，但以下新建文件夹没能删除：\
             /docs/新建文件夹（Directory not empty (os error 39)）"
        )
    );
}

#[test]
fn ungathering_that_removes_the_new_folder_has_no_warning() {
    let outcome = FileOperationOutcome::NewFolderUngathered {
        kept_directories: Vec::new(),
    };

    assert!(outcome
        .completion_warning(bennu_localization::UiLanguage::English)
        .is_none());
}

#[test]
fn the_task_panel_lists_what_can_be_undone_newest_first_in_words() {
    let mut history = FileOperationHistory::new();
    history
        .undo_stack
        .push(entry(FileOperationHistoryItem::Copy {
            transfers: vec![
                transfer("/home/a.txt", "/home/Downloads/a.txt"),
                transfer("/home/b.txt", "/home/Downloads/b.txt"),
            ],
        }));
    history.undo_stack.push(HistoryEntry {
        items: vec![
            FileOperationHistoryItem::Rename {
                from: PathBuf::from("/home/old.txt"),
                to: PathBuf::from("/home/new.txt"),
            },
            FileOperationHistoryItem::CreateDirectory {
                path: PathBuf::from("/home/made"),
            },
        ],
        ..HistoryEntry::default()
    });

    // 跟当前界面语言无关：期望值用同一套文案拼。
    let rename = tr!("Rename %1 to %2", "old.txt", "new.txt");
    let copy = tr!("%1 %2 to %3", tr!("Copy"), tr!("%1 items", 2), "Downloads");
    assert_eq!(
        history.undo_summaries(),
        vec![tr!("%1 and %2 more steps", rename, 1), copy]
    );
}

#[test]
fn undoing_to_an_older_entry_queues_one_undo_per_entry_in_order() {
    let mut history = FileOperationHistory::new();
    for name in ["first", "second", "third"] {
        history
            .undo_stack
            .push(entry(FileOperationHistoryItem::CreateDirectory {
                path: PathBuf::from(format!("/home/{name}")),
            }));
    }
    let mut queue = FakeQueue::default();

    // 「撤回到这里」点在第二条上 = 撤两条：第一条开始重放，第二条排队。
    request(&mut history, &mut queue, HistoryDirection::Undo);
    request(&mut history, &mut queue, HistoryDirection::Undo);
    assert_eq!(queue.operations.len(), 1);
    let (task_id, _) = queue.last();
    end_replay(
        &mut history,
        &mut queue,
        task_id,
        TaskEnd::Completed(FileOperationOutcome::Trash {
            entries: Vec::new(),
            untrashable: Vec::new(),
        }),
    );

    assert_eq!(queue.operations.len(), 2, "the queued undo starts next");
}
