use std::collections::HashSet;
use std::path::PathBuf;

use file_core::{MetadataLossSummary, TransferConflictStrategy};
use file_operations::{
    CompletedTransfer, FileOperationCompletion, FileOperationHistoryEligibility,
    FileOperationOutcome, QueuedFileOperation, QueuedTransfer,
};

use super::*;
use crate::config;
use crate::model::BrowserLocation;

fn transfer(name: &str) -> QueuedTransfer {
    QueuedTransfer {
        conflict_strategy: TransferConflictStrategy::Fail,
        ..QueuedTransfer::new(
            PathBuf::from("/source").join(name),
            PathBuf::from("/target").join(name),
        )
    }
}

fn copied(names: &[&str]) -> FileOperationOutcome {
    FileOperationOutcome::Copy {
        transfers: names
            .iter()
            .map(|name| CompletedTransfer {
                source: PathBuf::from("/source").join(name),
                target: PathBuf::from("/target").join(name),
            })
            .collect(),
        history_eligibility: FileOperationHistoryEligibility::Replayable,
        metadata_loss: MetadataLossSummary::default(),
    }
}

fn browser_in(directory: &str) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from(directory));
    browser
}

fn copy_of(browser: &mut FileBrowser, names: &[&str]) -> u64 {
    browser.operation_queue.enqueue(QueuedFileOperation::Copy {
        transfers: names.iter().map(|name| transfer(name)).collect(),
    })
}

/// 点做完的复制：在当前标签打开目标文件夹，复制出来的都选中。
#[test]
fn a_finished_copy_opens_where_the_copies_are() {
    let mut browser = browser_in("/workspace");
    let task_id = copy_of(&mut browser, &["a", "b"]);
    drop(browser.update(Message::FileOperationFinished(
        task_id,
        FileOperationCompletion::Succeeded(copied(&["a", "b"])),
    )));

    drop(browser.update(Message::FileOperationLandingOpened(task_id)));

    assert_eq!(
        browser.tab().location,
        BrowserLocation::Directory(PathBuf::from("/target"))
    );
    assert_eq!(
        browser.tab().selected_paths,
        HashSet::from([PathBuf::from("/target/a"), PathBuf::from("/target/b")])
    );
}

#[test]
fn a_finished_trash_opens_the_trash_and_a_permanent_delete_goes_nowhere() {
    let mut browser = browser_in("/workspace");
    let trashed = browser.operation_queue.enqueue(QueuedFileOperation::Trash {
        paths: vec![PathBuf::from("/workspace/a")],
    });
    drop(browser.update(Message::FileOperationFinished(
        trashed,
        FileOperationCompletion::Succeeded(FileOperationOutcome::Trash {
            entries: Vec::new(),
            untrashable: Vec::new(),
        }),
    )));
    let deleted = browser
        .operation_queue
        .enqueue(QueuedFileOperation::DeletePermanently {
            paths: vec![PathBuf::from("/workspace/b")],
        });
    drop(browser.update(Message::FileOperationFinished(
        deleted,
        FileOperationCompletion::Succeeded(FileOperationOutcome::NoHistory),
    )));

    drop(browser.update(Message::FileOperationLandingOpened(deleted)));
    assert_eq!(
        browser.tab().location,
        BrowserLocation::Directory(PathBuf::from("/workspace"))
    );
    drop(browser.update(Message::FileOperationLandingOpened(trashed)));
    assert_eq!(browser.tab().location, BrowserLocation::Trash);
}

/// 复制了一半失败：重试只复制没放好的项（原来撞名报错的改成合并，补齐放了一半的文件夹），
/// 失败的那一行清掉。
#[test]
fn retrying_a_partly_failed_copy_copies_only_what_was_left() {
    let mut browser = browser_in("/workspace");
    let task_id = copy_of(&mut browser, &["a", "b", "c"]);
    drop(browser.update(Message::FileOperationFinished(
        task_id,
        FileOperationCompletion::Failed {
            error: "disk full".to_owned(),
            partial_outcome: copied(&["a"]),
        },
    )));

    drop(browser.update(Message::FileOperationRetryRequested(task_id)));

    let tasks = browser.operation_queue.tasks();
    assert_eq!(tasks.len(), 1);
    assert_ne!(tasks[0].id, task_id);
    let merge = |name| QueuedTransfer {
        conflict_strategy: TransferConflictStrategy::Merge,
        ..transfer(name)
    };
    assert_eq!(
        tasks[0].operation,
        QueuedFileOperation::Copy {
            transfers: vec![merge("b"), merge("c")],
        }
    );
}

#[test]
fn retrying_a_failed_rename_does_the_rename_again() {
    let mut browser = browser_in("/workspace");
    let rename = QueuedFileOperation::Rename {
        path: PathBuf::from("/workspace/old"),
        new_name: "new".into(),
    };
    let task_id = browser.operation_queue.enqueue(rename.clone());
    drop(browser.update(Message::FileOperationFinished(
        task_id,
        FileOperationCompletion::Failed {
            error: "permission denied".to_owned(),
            partial_outcome: FileOperationOutcome::NoHistory,
        },
    )));
    drop(browser.update(Message::FileOperationMenuRequested(task_id)));
    assert!(matches!(
        &browser.context_menu,
        Some(ContextMenuState::FileOperation(menu)) if menu.retries && !menu.opens_landing
    ));

    drop(browser.update(Message::FileOperationRetryRequested(task_id)));

    assert!(browser.context_menu.is_none());
    assert_eq!(browser.operation_queue.tasks()[0].operation, rename);
}
