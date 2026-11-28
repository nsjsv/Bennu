// 驱动者签发不变量：任何让任务进入 Running/Canceling 的队列转换，
// 都在同一次处理里把驱动者交出去（可能好几个），而不是等某个统一出口来轮询。
use std::path::PathBuf;

use super::*;
use crate::config;
use file_operations::FileOperationStatus;

fn create_directory() -> QueuedFileOperation {
    QueuedFileOperation::CreateDirectory {
        parent: PathBuf::from("/workspace"),
    }
}

/// 转换之后没有留下等签发的驱动：运行中、取消中的任务都已经交出去了。
fn assert_active_tasks_have_drivers(browser: &mut FileBrowser) {
    if let Some(left) = browser.operation_queue.poll_driver_launch() {
        panic!("task {} is active without a driver", left.id);
    }
}

/// 复制、移动也不例外：不写库，没有要等的回执。
#[test]
fn enqueue_launches_the_driver_in_the_same_transition() {
    let copy = QueuedFileOperation::Copy {
        transfers: vec![file_operations::QueuedTransfer::new(
            PathBuf::from("/workspace/source"),
            PathBuf::from("/workspace/target"),
        )],
    };
    for operation in [create_directory(), copy] {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());

        drop(browser.enqueue_file_operation(operation));

        assert_eq!(
            browser.operation_queue.tasks()[0].status,
            FileOperationStatus::Running
        );
        assert_active_tasks_have_drivers(&mut browser);
    }
}

/// 任务同时跑：前一个还在跑，后入队的也立刻开始、立刻有驱动。
#[test]
fn enqueueing_while_another_task_runs_launches_it_right_away() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    drop(browser.enqueue_file_operation(create_directory()));
    drop(browser.enqueue_file_operation(create_directory()));

    assert!(browser
        .operation_queue
        .tasks()
        .iter()
        .all(|task| task.status == FileOperationStatus::Running));
    assert_active_tasks_have_drivers(&mut browser);
}

#[test]
fn cancel_keeps_every_active_task_driven() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    drop(browser.enqueue_file_operation(create_directory()));
    drop(browser.enqueue_file_operation(create_directory()));
    let running = browser.operation_queue.tasks()[0].id;

    drop(browser.update(Message::FileOperationCancelRequested(running)));
    assert_eq!(
        browser.operation_queue.tasks()[0].status,
        FileOperationStatus::Canceling
    );
    assert_active_tasks_have_drivers(&mut browser);
}
