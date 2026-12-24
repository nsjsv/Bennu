use std::path::PathBuf;

use desktop_linux::{DesktopActivationEvent, DesktopStartupId, ShownFoldersReply};
use file_operations::{FileOperationCompletion, QueuedFileOperation, QueuedTransfer};

use crate::actions::{ActionNotice, ActionStep, PathTemplate};
use crate::app::actions::RunPlan;
use crate::app::FileBrowser;
use crate::config;
use crate::model::{BrowserLocation, Message};

fn browser_copying_in_the_background() -> (FileBrowser, u64) {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let task_id = browser.operation_queue.enqueue(QueuedFileOperation::Copy {
        transfers: vec![QueuedTransfer::new(
            PathBuf::from("/workspace/big.iso"),
            PathBuf::from("/media/usb/big.iso"),
        )],
    });
    drop(browser.begin_application_shutdown());
    assert!(browser.application_shutdown_phase.is_draining());
    (browser, task_id)
}

#[test]
fn closing_the_window_resumes_paused_tasks() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let task_id = browser.operation_queue.enqueue(QueuedFileOperation::Copy {
        transfers: vec![QueuedTransfer::new(
            PathBuf::from("/workspace/big.iso"),
            PathBuf::from("/media/usb/big.iso"),
        )],
    });
    browser.operation_queue.pause(task_id);
    assert!(browser.operation_queue.active_work_is_paused());

    drop(browser.begin_application_shutdown());

    assert!(!browser.operation_queue.active_work_is_paused());
    assert!(browser.operation_queue.has_active_task());
}

#[test]
fn launching_again_while_tasks_finish_in_the_background_reopens_the_window() {
    let (mut browser, task_id) = browser_copying_in_the_background();
    let closed_window = browser.main_window;

    drop(browser.update(Message::DesktopActivationReceived(
        DesktopActivationEvent::FocusMainWindow(DesktopStartupId::none()),
    )));

    assert!(browser.application_shutdown_phase.is_running());
    assert!(browser.main_window_open());
    assert_ne!(browser.main_window, closed_window);
    assert_eq!(browser.focused_window, browser.main_window);
    assert!(browser.operation_queue.has_active_task());

    // 窗口又开着：任务做完不退出，照常收尾。
    drop(browser.update(Message::FileOperationFinished(
        task_id,
        FileOperationCompletion::Canceled(file_operations::FileOperationOutcome::NoHistory),
    )));
    assert!(browser.application_shutdown_phase.is_running());
    assert!(!browser.operation_queue.has_active_task());
}

#[test]
fn hide_and_folder_questions_leave_the_background_work_alone() {
    let (mut browser, _) = browser_copying_in_the_background();
    let closed_window = browser.main_window;

    drop(browser.update(Message::DesktopActivationReceived(
        DesktopActivationEvent::HideMainWindow,
    )));
    let (reply, mut receiver) = ShownFoldersReply::channel();
    drop(browser.update(Message::DesktopActivationReceived(
        DesktopActivationEvent::ShownFoldersRequested(reply),
    )));

    assert!(browser.application_shutdown_phase.is_draining());
    assert_eq!(browser.main_window, closed_window);
    assert_eq!(receiver.try_recv().unwrap(), Vec::<PathBuf>::new());
}

/// 关了窗口还有复制在做：窗口马上收起，程序在后台做完、存好再退；做完以后不再说还在忙，平台跟着退出。
#[tokio::test]
async fn a_closed_window_goes_away_at_once_while_its_copy_finishes_in_the_background() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let task_id = browser.operation_queue.enqueue(QueuedFileOperation::Copy {
        transfers: vec![QueuedTransfer::new(
            PathBuf::from("/workspace/big.iso"),
            PathBuf::from("/media/usb/big.iso"),
        )],
    });
    // 窗口管理器那边关掉的（Tondo 画的窗口就是这样关的）：不用再等它关。
    let closed = browser.update(Message::ApplicationWindowClosed(browser.main_window));
    crate::app::task_driving_tests::drive(&mut browser, closed).await;
    assert!(!browser.main_window_open());
    assert!(browser.working_in_background());

    let finished = browser.update(Message::FileOperationFinished(
        task_id,
        FileOperationCompletion::Canceled(file_operations::FileOperationOutcome::NoHistory),
    ));
    crate::app::task_driving_tests::drive(&mut browser, finished).await;

    assert!(!browser.main_window_open());
    assert!(!browser.working_in_background());
}

/// 动作做到一半关了窗口：剩下的步骤在后台接着做，全做完才退出。
#[tokio::test]
async fn an_action_finishes_its_remaining_steps_after_the_window_closes() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    let note = root.join("note.txt");
    std::fs::write(&note, b"hello").unwrap();
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(root.clone());
    let into = |folder: &str| ActionStep::MoveTo(PathTemplate::parse(folder).unwrap());
    let start = browser.start_action_run(
        RunPlan {
            name: "测试动作".to_owned(),
            steps: vec![into("{dir}/a"), into("{dir}/b")],
            notice: ActionNotice::Silent,
            then: None,
            rule: None,
        },
        vec![note],
    );

    let closed = browser.update(Message::ApplicationWindowClosed(browser.main_window));
    crate::app::task_driving_tests::drive(&mut browser, closed).await;
    assert!(browser.working_in_background());
    crate::app::task_driving_tests::drive(&mut browser, start).await;

    assert_eq!(std::fs::read(root.join("a/b/note.txt")).unwrap(), b"hello");
    assert!(!browser.working_in_background());
}

/// 窗口关了才发现放不下：没人能答，任务带着原因失败（照常通知），不悄悄取消。
#[test]
fn a_shortage_after_the_window_closed_fails_the_task() {
    let (mut browser, task_id) = browser_copying_in_the_background();
    let controls = browser
        .operation_queue
        .active_subscription()
        .unwrap()
        .controls;

    drop(browser.update(Message::FileOperationSpaceShortage {
        task_id,
        shortage: file_core::SpaceShortage {
            destination: PathBuf::from("/media/usb"),
            required_bytes: 5 << 30,
            available_bytes: 1 << 30,
        },
    }));

    assert!(matches!(
        controls.interruption(),
        Some(file_core::FileError::ApplicationStopping)
    ));
}
