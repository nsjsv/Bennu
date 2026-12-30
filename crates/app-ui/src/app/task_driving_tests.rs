//! 测试用：把任务跑完——任务产生的消息交回 `update`，直到没有新的事可做。
//! 队列驱动者真的执行文件操作。

use futures::StreamExt;

use crate::task::{Action, Task};

use super::FileBrowser;
use crate::model::Message;

/// 外壳要做的事（[`Action::Request`]）这里不做，回话丢掉：等回话的那一步什么都不交，和 Tondo 外壳还没接上的
/// 请求一样。
pub(crate) async fn drive(browser: &mut FileBrowser, task: Task<Message>) {
    let mut pending = vec![task];
    while let Some(task) = pending.pop() {
        let Some(mut stream) = task.into_stream() else {
            continue;
        };
        while let Some(action) =
            tokio::time::timeout(std::time::Duration::from_secs(20), stream.next())
                .await
                .expect("a task hung")
        {
            if let Action::Output(message) = action {
                pending.push(browser.update(message));
            }
        }
    }
}

/// 撤销、重做换算的那一步平时在后台：就地做完，下一项进了队列（或者这条收了尾）再回来。
pub(crate) fn work_out_replay(browser: &mut FileBrowser, task: Task<Message>) {
    take_in(browser, task, |message| {
        matches!(message, Message::HistoryReplayAdvanced(_))
    });
}

/// 对选中的一批动手要的平时在后台备：就地备好，排进队列（或者问了一句）再回来。
pub(crate) fn plan_now(browser: &mut FileBrowser, task: Task<Message>) {
    take_in(browser, task, |message| {
        matches!(message, Message::OperationPlanned(_))
    });
}

/// 从别处记下来的路径打开之前平时在后台看：就地看完，按看到的做下去。
pub(crate) fn look_now(browser: &mut FileBrowser, task: Task<Message>) {
    take_in(browser, task, |message| {
        matches!(message, Message::LookedAt(_))
    });
}

/// 就地做到交出 `wanted` 说的那条消息，交回 `update`。
pub(crate) fn take_in(
    browser: &mut FileBrowser,
    task: Task<Message>,
    wanted: impl Fn(&Message) -> bool,
) {
    let runtime = tokio::runtime::Runtime::new().expect("起得来");
    let message = runtime.block_on(async {
        let mut stream = task.into_stream().expect("有要在后台做的");
        loop {
            match stream.next().await.expect("做完会说") {
                Action::Output(message) if wanted(&message) => return message,
                Action::Output(_) | Action::Request(_) => {}
            }
        }
    });
    drop(browser.update(message));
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
    browser.system_focused_window = Some(bennu_ui_types::window::Id::unique());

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

/// 撤销的那一步被取消：重放收尾，这一步回到撤销栈，再按一次还能撤；别的任务在跑也一样
/// （任务同时跑，撤销不排在它后面）。
#[test]
fn canceling_an_undo_step_ends_the_replay() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    let renamed_to = root.join("b");
    browser
        .operation_history
        .record(crate::operation_history::TaskEnd::Completed(
            file_operations::FileOperationOutcome::Rename {
                from: root.join("a"),
                to: renamed_to.clone(),
            },
        ));
    browser
        .operation_queue
        .enqueue(file_operations::QueuedFileOperation::CreateDirectory {
            parent: root.clone(),
        });
    let undo = browser.undo_file_operation();
    work_out_replay(&mut browser, undo);
    let undo = browser.operation_queue.tasks().last().unwrap();
    assert_eq!(undo.status, file_operations::FileOperationStatus::Running);
    let undo_id = undo.id;

    drop(browser.update(Message::FileOperationCancelRequested(undo_id)));
    let canceled = browser.finish_operation(
        undo_id,
        file_operations::FileOperationCompletion::Canceled(
            file_operations::FileOperationOutcome::NoHistory,
        ),
    );
    work_out_replay(&mut browser, canceled);

    assert!(!browser.operation_history.is_replaying(undo_id));
    assert!(
        matches!(
            browser.operation_history.next_undo_operation(),
            Some(file_operations::QueuedFileOperation::Rename { path, .. }) if path == renamed_to
        ),
        "the canceled undo step went back to the undo stack"
    );
}
