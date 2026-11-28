use std::path::PathBuf;

use file_core::SpaceShortage;
use file_operations::test_persistence::queued_task_id;
use file_operations::{FileOperationStatus, QueuedFileOperation};

use super::*;

fn shortage() -> SpaceShortage {
    SpaceShortage {
        destination: PathBuf::from("/run/media/user/USB"),
        required_bytes: 5 << 30,
        available_bytes: 1 << 30,
    }
}

/// 一个在跑的任务（改名不用日志，入队就开始跑；这里只看暂停、恢复、取消）。
fn browser_with_running_task() -> (FileBrowser, u64) {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    let task_id = queued_task_id(
        browser
            .operation_queue
            .enqueue(QueuedFileOperation::Rename {
                path: PathBuf::from("/tmp/a"),
                new_name: "b".into(),
            }),
    );
    (browser, task_id)
}

fn status(browser: &FileBrowser, task_id: u64) -> FileOperationStatus {
    browser
        .operation_queue
        .tasks()
        .iter()
        .find(|task| task.id == task_id)
        .expect("task")
        .status
}

fn report_shortage(browser: &mut FileBrowser, task_id: u64) {
    drop(browser.update(Message::FileOperationSpaceShortage {
        task_id,
        shortage: shortage(),
    }));
}

#[test]
fn a_shortage_pauses_the_task_and_asks() {
    let (mut browser, task_id) = browser_with_running_task();
    report_shortage(&mut browser, task_id);

    assert_eq!(status(&browser, task_id), FileOperationStatus::Paused);
    assert_eq!(
        browser.space_shortage,
        [SpaceShortagePrompt {
            task_id,
            shortage: shortage()
        }]
    );
}

#[test]
fn retry_lets_the_task_run_again() {
    let (mut browser, task_id) = browser_with_running_task();
    report_shortage(&mut browser, task_id);

    drop(browser.update(Message::SpaceShortageAnswered(SpaceShortageAnswer::Retry)));

    assert_eq!(status(&browser, task_id), FileOperationStatus::Running);
    assert!(browser.space_shortage.is_empty());
}

#[test]
fn cancel_and_closing_the_dialog_both_cancel_the_task() {
    let (mut browser, task_id) = browser_with_running_task();
    report_shortage(&mut browser, task_id);
    drop(browser.update(Message::SpaceShortageAnswered(SpaceShortageAnswer::Cancel)));
    assert_eq!(status(&browser, task_id), FileOperationStatus::Canceling);
    assert!(browser.space_shortage.is_empty());

    let (mut browser, task_id) = browser_with_running_task();
    report_shortage(&mut browser, task_id);
    drop(browser.update(Message::DismissFloating));
    assert_eq!(status(&browser, task_id), FileOperationStatus::Canceling);
    assert!(browser.space_shortage.is_empty());
}

#[test]
fn the_dialog_closes_when_its_task_ends_elsewhere() {
    let (mut browser, task_id) = browser_with_running_task();
    report_shortage(&mut browser, task_id);

    drop(browser.accept_file_operation_finished(
        task_id,
        file_operations::FileOperationCompletion::from_result(Err("Cancelled".to_owned())),
    ));

    assert!(browser.space_shortage.is_empty());
}

/// 两个同时跑的任务都放不下：一个一个问，先问的先答；后问的不会把先问的盖掉。
#[test]
fn two_shortages_are_asked_one_after_the_other() {
    let (mut browser, first) = browser_with_running_task();
    let second = queued_task_id(
        browser
            .operation_queue
            .enqueue(QueuedFileOperation::Rename {
                path: PathBuf::from("/tmp/c"),
                new_name: "d".into(),
            }),
    );
    report_shortage(&mut browser, first);
    report_shortage(&mut browser, second);
    assert_eq!(browser.space_shortage.front().unwrap().task_id, first);

    drop(browser.update(Message::SpaceShortageAnswered(SpaceShortageAnswer::Retry)));
    assert_eq!(status(&browser, first), FileOperationStatus::Running);
    assert_eq!(status(&browser, second), FileOperationStatus::Paused);
    assert_eq!(browser.space_shortage.front().unwrap().task_id, second);

    drop(browser.update(Message::SpaceShortageAnswered(SpaceShortageAnswer::Cancel)));
    assert_eq!(status(&browser, second), FileOperationStatus::Canceling);
    assert!(browser.space_shortage.is_empty());
}
