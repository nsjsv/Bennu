use std::path::PathBuf;

use desktop_linux::{
    DesktopActivationEvent, DesktopStartupId, LocalWorkspaceRequest, ShownFoldersReply,
};
use file_operations::{
    FileOperationCompletion, FileOperationProgressUpdate, QueuedFileOperation, QueuedTransfer,
};

use crate::actions::{ActionNotice, ActionStep, PathTemplate};
use crate::app::actions::RunPlan;
use crate::app::FileBrowser;
use crate::command_line::ApplicationLaunchRequest;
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
    drop(browser.finish_operation(
        task_id,
        FileOperationCompletion::Canceled(file_operations::FileOperationOutcome::NoHistory),
    ));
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
    let halfway = FileOperationProgressUpdate::Bytes {
        completed_bytes: 1,
        total_bytes: 2,
        completed_items: 0,
        total_items: Some(1),
    };
    drop(browser.update(Message::FileOperationProgressed(task_id, halfway)));
    assert_eq!(browser.launcher_fraction(), Some(0.5));
    // 窗口管理器那边关掉的（Tondo 画的窗口就是这样关的）：不用再等它关。
    let closed = browser.update(Message::ApplicationWindowClosed(browser.main_window));
    assert_eq!(browser.launcher_fraction(), None, "任务栏上的进度收掉");
    crate::app::task_driving_tests::drive(&mut browser, closed).await;
    assert!(!browser.main_window_open());
    assert!(browser.working_in_background());

    let finished = browser.finish_operation(
        task_id,
        FileOperationCompletion::Canceled(file_operations::FileOperationOutcome::NoHistory),
    );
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

fn editing_only() -> FileBrowser {
    let edit = |path: &str| DesktopActivationEvent::EditFiles(vec![path.into()], none());
    let (mut browser, _) = FileBrowser::boot_for_tondo(
        ApplicationLaunchRequest::ConfiguredStartup,
        None,
        Some(edit("/notes/a.md")),
        crate::startup_rendering::StartupRendering {
            preference: config::DEFAULT_RENDERING_GPU_PREFERENCE,
            backend: crate::startup_rendering::StartupRenderingBackend::Software,
        },
    );
    assert!(!browser.main_window_open());
    assert!(browser.working_in_background());
    for path in ["/notes/a.md", "/notes/b.md"] {
        drop(browser.update(Message::DesktopActivationReceived(edit(path))));
    }
    browser
}

fn none() -> DesktopStartupId {
    DesktopStartupId::none()
}

/// 只为改文章启动的：不开主窗口，最后一篇关了就退出。
#[test]
fn only_the_articles_keep_the_program_running() {
    let mut browser = editing_only();
    drop(browser.update(Message::ArticleClosed));
    assert!(browser.working_in_background());
    drop(browser.update(Message::ArticleClosed));
    assert!(!browser.working_in_background());
    assert!(!browser.main_window_open());
}

/// 只开着编辑窗口时有人要看一个文件夹：主窗口出来，看的是它，不是平常启动去的地方。
#[test]
fn a_folder_asked_for_while_only_editing_opens_the_main_window_there() {
    let mut browser = editing_only();
    let folder = tempfile::tempdir().unwrap();
    let workspace = LocalWorkspaceRequest::from_cli_paths(vec![folder.path().into()]).unwrap();
    drop(browser.update(Message::DesktopActivationReceived(
        DesktopActivationEvent::MergeWorkspace(workspace, none()),
    )));
    assert!(browser.main_window_open());
    let asked = browser
        .application_launch_request
        .explicit_browser_session(|_| crate::model::BrowserViewMode::List);
    let tabs = &asked.expect("照这条请求启动").panes[0].tabs;
    let shown = BrowserLocation::Directory(folder.path().into());
    assert_eq!(tabs.len(), 1);
    assert_eq!(tabs[0].location, shown);

    // 编辑窗口都关了，主窗口还在。
    drop(browser.update(Message::ArticleClosed));
    drop(browser.update(Message::ArticleClosed));
    assert!(browser.main_window_open());
}
