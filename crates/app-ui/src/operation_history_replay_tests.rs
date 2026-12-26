//! 一条记录多项的重放、排队的撤销请求，以及转换、压缩、解压生成的东西的撤销。

use std::path::{Path, PathBuf};

use file_core::{MetadataLossSummary, TrashRestoreEntry};
use file_operations::{CompletedTransfer, FileOperationHistoryEligibility};

use super::tests::{end_replay, entry, moved, request, transfer, FakeQueue};
use super::*;

/// 转换、压缩、解压生成的东西：撤销 = 移到回收站，重做 = 从回收站拿回来。
#[test]
fn made_files_go_to_the_trash_on_undo_and_come_back_on_redo() {
    let made = [
        (
            FileOperationOutcome::Convert {
                failures: Vec::new(),
                outputs: vec![PathBuf::from("/music/a.m4a"), PathBuf::from("/music/b.m4a")],
            },
            vec![PathBuf::from("/music/a.m4a"), PathBuf::from("/music/b.m4a")],
        ),
        (
            FileOperationOutcome::CreatedArchive {
                archive: PathBuf::from("/docs/report.zip"),
            },
            vec![PathBuf::from("/docs/report.zip")],
        ),
        (
            FileOperationOutcome::Extracted {
                placed: PathBuf::from("/docs/photos"),
            },
            vec![PathBuf::from("/docs/photos")],
        ),
    ];
    for (outcome, paths) in made {
        let mut history = FileOperationHistory::new();
        let mut queue = FakeQueue::default();
        history.record(TaskEnd::Completed(outcome));

        request(&mut history, &mut queue, HistoryDirection::Undo);
        let (task_id, undo) = queue.last();
        assert!(
            matches!(&undo, QueuedFileOperation::Trash { paths: trashed } if *trashed == paths),
            "{undo:?}"
        );

        let entries = paths
            .iter()
            .map(|path| {
                TrashRestoreEntry::from_historical_paths(
                    PathBuf::from("/trash/files").join(path.file_name().unwrap()),
                    PathBuf::from("/trash/info").join(path.file_name().unwrap()),
                    path.clone(),
                )
            })
            .collect::<Vec<_>>();
        end_replay(
            &mut history,
            &mut queue,
            task_id,
            TaskEnd::Completed(FileOperationOutcome::Trash {
                entries: entries.clone(),
                untrashable: Vec::new(),
            }),
        );

        let redo = history
            .next_redo_operation()
            .expect("redo brings them back");
        assert!(
            matches!(&redo, QueuedFileOperation::Restore { entries: restored } if *restored == entries),
            "{redo:?}"
        );
    }
}

/// 一个都没转成的转换没有可撤销的东西。
#[test]
fn a_conversion_that_made_nothing_leaves_no_undo() {
    let mut history = FileOperationHistory::new();
    history.record(TaskEnd::Completed(FileOperationOutcome::Convert {
        failures: vec!["a.mp4: broken".to_owned()],
        outputs: Vec::new(),
    }));
    assert!(history.next_undo_operation().is_none());
}

fn renamed(from: &str, to: &str) -> FileOperationHistoryItem {
    FileOperationHistoryItem::Rename {
        from: PathBuf::from(from),
        to: PathBuf::from(to),
    }
}

fn completed_rename(from: &str, to: &str) -> FileOperationOutcome {
    FileOperationOutcome::Rename {
        from: PathBuf::from(from),
        to: PathBuf::from(to),
    }
}

/// 一个动作是一条记录：撤销从最后一步倒着来，一次只放一个操作；整条撤完以后，
/// 一次重做按原来的顺序从第一步来。
#[test]
fn an_entry_is_undone_last_step_first_and_redone_first_step_first() {
    let mut history = FileOperationHistory::new();
    let mut queue = FakeQueue::default();
    history.undo_stack.push(HistoryEntry {
        items: vec![
            renamed("/a/one", "/a/two"),
            FileOperationHistoryItem::Move {
                transfers: vec![transfer("/a/two", "/b/two")],
            },
        ],
        ..HistoryEntry::default()
    });

    request(&mut history, &mut queue, HistoryDirection::Undo);
    assert_eq!(queue.operations.len(), 1, "one operation at a time");
    let (move_back, operation) = queue.last();
    assert!(
        matches!(&operation, QueuedFileOperation::Move { transfers, .. } if transfers[0].source == Path::new("/b/two")),
        "{operation:?}"
    );
    end_replay(
        &mut history,
        &mut queue,
        move_back,
        TaskEnd::Completed(moved(vec![transfer("/b/two", "/a/two")])),
    );
    let (rename_back, operation) = queue.last();
    assert!(
        matches!(&operation, QueuedFileOperation::Rename { path, .. } if path == Path::new("/a/two")),
        "{operation:?}"
    );
    end_replay(
        &mut history,
        &mut queue,
        rename_back,
        TaskEnd::Completed(completed_rename("/a/two", "/a/one")),
    );
    assert!(history.undo_stack.is_empty());
    assert_eq!(history.redo_stack.len(), 1, "the whole action is one redo");

    request(&mut history, &mut queue, HistoryDirection::Redo);
    let (rename_again, operation) = queue.last();
    assert!(
        matches!(&operation, QueuedFileOperation::Rename { path, .. } if path == Path::new("/a/one")),
        "{operation:?}"
    );
    end_replay(
        &mut history,
        &mut queue,
        rename_again,
        TaskEnd::Completed(completed_rename("/a/one", "/a/two")),
    );
    let (move_again, operation) = queue.last();
    assert!(
        matches!(&operation, QueuedFileOperation::Move { transfers, .. } if transfers[0].source == Path::new("/a/two")),
        "{operation:?}"
    );
    end_replay(
        &mut history,
        &mut queue,
        move_again,
        TaskEnd::Completed(moved(vec![transfer("/a/two", "/b/two")])),
    );
    assert_eq!(history.undo_stack.len(), 1);
    assert_eq!(history.undo_stack[0].items.len(), 2);
}

/// 撤销到一半停下：撤好的成为一条重做，剩下的留成一条，再按一次接着撤；
/// 停下以后排着的请求作废。
#[test]
fn a_stopped_entry_keeps_the_rest_for_the_next_undo() {
    let mut history = FileOperationHistory::new();
    let mut queue = FakeQueue::default();
    history
        .undo_stack
        .push(entry(renamed("/other/x", "/other/y")));
    history.undo_stack.push(HistoryEntry {
        items: vec![
            renamed("/a/one", "/a/two"),
            renamed("/a/two", "/a/three"),
            renamed("/a/three", "/a/four"),
        ],
        ..HistoryEntry::default()
    });

    request(&mut history, &mut queue, HistoryDirection::Undo);
    request(&mut history, &mut queue, HistoryDirection::Undo);
    let (first, _) = queue.last();
    end_replay(
        &mut history,
        &mut queue,
        first,
        TaskEnd::Completed(completed_rename("/a/four", "/a/three")),
    );
    let (second, _) = queue.last();
    end_replay(
        &mut history,
        &mut queue,
        second,
        TaskEnd::Canceled(FileOperationOutcome::NoHistory),
    );

    assert_eq!(queue.operations.len(), 2, "the queued press was dropped");
    assert_eq!(history.redo_stack.len(), 1);
    assert_eq!(
        history.redo_stack[0].items,
        vec![renamed("/a/three", "/a/four")]
    );
    assert_eq!(history.undo_stack.len(), 2);
    assert_eq!(
        history.undo_stack[1].items,
        vec![renamed("/a/one", "/a/two"), renamed("/a/two", "/a/three")]
    );
    let Some(QueuedFileOperation::Rename { path, .. }) = history.next_undo_operation() else {
        panic!("expected the stopped rename to be next");
    };
    assert_eq!(path, PathBuf::from("/a/three"));
}

/// 连按两次 Ctrl+Z：第二次等第一条撤完再开始，两条的操作不会交错。
#[test]
fn presses_during_a_replay_wait_their_turn() {
    let mut history = FileOperationHistory::new();
    let mut queue = FakeQueue::default();
    history.undo_stack.push(entry(renamed("/a/old", "/a/new")));
    history.undo_stack.push(HistoryEntry {
        items: vec![renamed("/b/1", "/b/2"), renamed("/b/2", "/b/3")],
        ..HistoryEntry::default()
    });

    request(&mut history, &mut queue, HistoryDirection::Undo);
    request(&mut history, &mut queue, HistoryDirection::Undo);
    assert_eq!(queue.operations.len(), 1);

    let (first, _) = queue.last();
    end_replay(
        &mut history,
        &mut queue,
        first,
        TaskEnd::Completed(completed_rename("/b/3", "/b/2")),
    );
    let (second, operation) = queue.last();
    assert!(
        matches!(&operation, QueuedFileOperation::Rename { path, .. } if path == Path::new("/b/2"))
    );
    end_replay(
        &mut history,
        &mut queue,
        second,
        TaskEnd::Completed(completed_rename("/b/2", "/b/1")),
    );
    let (_, operation) = queue.last();
    assert!(
        matches!(&operation, QueuedFileOperation::Rename { path, .. } if path == Path::new("/a/new")),
        "the second press starts only after the first entry is done: {operation:?}"
    );
}

fn copied(transfers: Vec<CompletedTransfer>, left_behind: &[&str]) -> FileOperationOutcome {
    FileOperationOutcome::Copy {
        transfers,
        left_behind: left_behind.iter().map(PathBuf::from).collect(),
        history_eligibility: FileOperationHistoryEligibility::Replayable,
        metadata_loss: MetadataLossSummary::default(),
    }
}

fn trashed(paths: &[&str]) -> FileOperationOutcome {
    let entries = paths.iter().map(|path| {
        let name = Path::new(path).file_name().unwrap();
        TrashRestoreEntry::from_historical_paths(
            Path::new("/trash/files").join(name),
            Path::new("/trash/info").join(name),
            PathBuf::from(path),
        )
    });
    FileOperationOutcome::Trash {
        entries: entries.collect(),
        untrashable: Vec::new(),
    }
}

/// 复制到一半取消：撤销先收走放了一半的文件夹，再收走放好的；重做只有放好的，没有「重做半个」。
#[test]
fn undoing_a_stopped_copy_takes_the_half_made_folder_too() {
    let mut history = FileOperationHistory::new();
    let mut queue = FakeQueue::default();
    history.record(TaskEnd::Canceled(copied(
        vec![transfer("/a/x", "/b/x")],
        &["/b/album"],
    )));
    assert_eq!(history.undo_summaries(), ["Copy x to b"]);

    request(&mut history, &mut queue, HistoryDirection::Undo);
    for path in ["/b/album", "/b/x"] {
        let (task_id, operation) = queue.last();
        let paths = vec![PathBuf::from(path)];
        assert_eq!(operation, QueuedFileOperation::Trash { paths });
        let end = TaskEnd::Completed(trashed(&[path]));
        end_replay(&mut history, &mut queue, task_id, end);
    }

    assert_eq!(
        history.redo_stack[0].items,
        [FileOperationHistoryItem::Copy {
            transfers: vec![transfer("/a/x", "/b/x")]
        }]
    );
}

/// 撤销、重做一批，做了一部分停下：做成的去另一边，没做的留着，再按一次接着做。
#[test]
fn a_replay_stopped_midway_goes_on_with_what_is_left() {
    let copy = |names: &[&str]| FileOperationHistoryItem::Copy {
        transfers: names
            .iter()
            .map(|name| transfer(&format!("/a/{name}"), &format!("/b/{name}")))
            .collect(),
    };
    let mut history = FileOperationHistory::new();
    let mut queue = FakeQueue::default();
    history.undo_stack.push(entry(copy(&["x", "y", "z"])));

    request(&mut history, &mut queue, HistoryDirection::Undo);
    let (task_id, _) = queue.last();
    let end = TaskEnd::Canceled(trashed(&["/b/z"]));
    end_replay(&mut history, &mut queue, task_id, end);
    assert_eq!(history.undo_stack[0].items, [copy(&["x", "y"])]);
    assert_eq!(history.redo_stack[0].items, [copy(&["z"])]);

    history.redo_stack.clear();
    history.redo_stack.push(entry(copy(&["p", "q"])));
    request(&mut history, &mut queue, HistoryDirection::Redo);
    let (task_id, _) = queue.last();
    let end = TaskEnd::Canceled(copied(vec![transfer("/a/p", "/b/p")], &["/b/q"]));
    end_replay(&mut history, &mut queue, task_id, end);
    assert_eq!(history.undo_stack[1].items, [copy(&["p"])]);
    let paths = vec![PathBuf::from("/b/q")];
    assert_eq!(
        history.next_redo_operation(),
        Some(QueuedFileOperation::Trash { paths }),
        "先收走放了一半的，不然接着重做时名字被它占着"
    );
}

/// 撤不了的（东西永久没了）：头一次失败留着，盘插回来还能撤；连着第二次一点都没撤动就丢掉，不挡住更早的。
#[test]
fn an_entry_that_fails_twice_with_nothing_done_makes_way_for_older_ones() {
    let mut history = FileOperationHistory::new();
    let mut queue = FakeQueue::default();
    history.undo_stack.push(entry(renamed("/a/old", "/a/new")));
    history.undo_stack.push(entry(renamed("/b/1", "/b/2")));
    let mut press = |end| {
        request(&mut history, &mut queue, HistoryDirection::Undo);
        let (task_id, _) = queue.last();
        end_replay(&mut history, &mut queue, task_id, end);
        history.undo_stack.len()
    };
    let failed = || TaskEnd::Failed {
        partial: FileOperationOutcome::NoHistory,
        error: "gone".to_owned(),
    };
    let canceled = || TaskEnd::Canceled(FileOperationOutcome::NoHistory);

    assert_eq!(press(failed()), 2);
    assert_eq!(press(canceled()), 2, "用户自己取消的不算");
    assert_eq!(press(failed()), 2);
    assert_eq!(press(failed()), 1);
    let end = TaskEnd::Completed(completed_rename("/a/new", "/a/old"));
    assert_eq!(press(end), 0);
}
