//! 测试用：像正式版一样把任务跑完——任务产生的消息交回 `update`，直到没有新的事可做。
//! 队列驱动者真的执行文件操作。

use iced::futures::StreamExt;
use iced::Task;

use super::FileBrowser;
use crate::model::Message;

pub(crate) async fn drive(browser: &mut FileBrowser, task: Task<Message>) {
    let mut pending = vec![task];
    while let Some(task) = pending.pop() {
        let Some(mut stream) = iced_runtime::task::into_stream(task) else {
            continue;
        };
        while let Some(action) =
            tokio::time::timeout(std::time::Duration::from_secs(20), stream.next())
                .await
                .expect("a task hung")
        {
            if let iced_runtime::Action::Output(message) = action {
                pending.push(browser.update(message));
            }
        }
    }
}

/// 写进任务库的移动撤销以后还能重做：写库不改任务在队列里的 id，撤销的重放靠它认结束。
#[tokio::test]
async fn an_undone_persisted_move_can_be_redone() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    let source = root.join("note.txt");
    let target_folder = root.join("archive");
    std::fs::write(&source, b"hello").unwrap();
    std::fs::create_dir(&target_folder).unwrap();
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.system_focused_window = Some(iced::window::Id::unique());
    file_operations::test_persistence::attach_store(
        &mut browser.operation_queue,
        bennu_state::TaskQueueStore::new(root.join("state.sqlite")).unwrap(),
    );

    let move_task = browser.enqueue_file_operation(file_operations::QueuedFileOperation::Move {
        transfers: vec![file_operations::QueuedTransfer::new(
            source.clone(),
            target_folder.join("note.txt"),
        )],
    });
    drive(&mut browser, move_task).await;
    assert!(target_folder.join("note.txt").exists());

    let undo = browser.undo_file_operation();
    drive(&mut browser, undo).await;
    assert!(source.exists());
    assert!(
        browser.operation_history.next_redo_operation().is_some(),
        "the undone move went to the redo stack"
    );

    let redo = browser.redo_file_operation();
    drive(&mut browser, redo).await;
    assert!(target_folder.join("note.txt").exists());
    assert!(!source.exists());
}

/// 排在别的任务后面、还没开始就被取消的撤销：重放照样收尾，这一步回到撤销栈，再按一次还能撤。
/// 有没有任务库都一样。
#[test]
fn canceling_a_queued_undo_ends_the_replay() {
    let without_store = tempfile::tempdir().unwrap();
    let with_store = tempfile::tempdir().unwrap();
    let store = bennu_state::TaskQueueStore::new(with_store.path().join("state.sqlite")).unwrap();
    for (directory, store) in [(without_store, None), (with_store, Some(store))] {
        let root = directory.path().canonicalize().unwrap();
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        if let Some(store) = store {
            file_operations::test_persistence::attach_store(&mut browser.operation_queue, store);
        }
        let (renamed_from, renamed_to) = (root.join("a"), root.join("b"));
        browser
            .operation_history
            .record(crate::operation_history::TaskEnd::Completed(
                &file_operations::FileOperationOutcome::Rename {
                    from: renamed_from.clone(),
                    to: renamed_to.clone(),
                },
            ));
        // 先占住队列：这个任务一直不结束，撤销只能排在它后面。
        browser
            .operation_queue
            .enqueue(file_operations::QueuedFileOperation::CreateDirectory {
                parent: root.clone(),
            });
        drop(browser.undo_file_operation());
        file_operations::test_persistence::assert_persisted(&mut browser.operation_queue);
        let undo = browser.operation_queue.tasks().last().unwrap();
        assert_eq!(undo.status, file_operations::FileOperationStatus::Pending);
        let undo_id = undo.id;

        drop(browser.update(Message::FileOperationCancelRequested(undo_id)));
        file_operations::test_persistence::assert_persisted(&mut browser.operation_queue);

        assert!(!browser.operation_history.is_replaying(undo_id));
        assert!(
            matches!(
                browser.operation_history.next_undo_operation(),
                Some(file_operations::QueuedFileOperation::Rename { path, .. }) if path == renamed_to
            ),
            "the canceled undo step went back to the undo stack"
        );
    }
}
