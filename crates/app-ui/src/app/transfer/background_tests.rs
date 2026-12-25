use std::collections::HashSet;

use local_send::{LocalSendService, ServiceConfig};

use super::super::tests::start_sending;
use super::super::LocalSendRuntime;
use super::*;
use crate::app::task_driving_tests::drive;
use crate::app::transfer::device_search::DeviceSearch;
use crate::app::transfer_service::OnlyReceiver;

fn browser_sending() -> (FileBrowser, u64) {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    let task = start_sending(&mut browser, "AA");
    (browser, task)
}

fn close_the_window(browser: &mut FileBrowser) -> Task<Message> {
    browser.update(Message::ApplicationWindowClosed(browser.main_window_id()))
}

fn finished(task: u64, outcome: DirectSendOutcome) -> Message {
    Message::Transfer(TransferMessage::DirectSendFinished {
        task,
        alias: "Phone".to_owned(),
        outcome,
    })
}

#[tokio::test]
async fn a_transfer_in_progress_keeps_the_program_until_it_ends() {
    let (mut browser, task) = browser_sending();
    drop(close_the_window(&mut browser));
    assert!(!browser.main_window_open());
    assert!(browser.working_in_background());

    let ended = browser.update(finished(task, DirectSendOutcome::Canceled));
    drive(&mut browser, ended).await;

    assert!(!browser.working_in_background());
}

/// 等着输 PIN 时关了窗口：不发了，马上退出。
#[tokio::test]
async fn a_pin_nobody_typed_does_not_keep_the_program() {
    let (mut browser, task) = browser_sending();
    drop(browser.update(finished(task, DirectSendOutcome::PinRequired)));

    let closed = close_the_window(&mut browser);
    drive(&mut browser, closed).await;

    assert!(!browser.working_in_background());
}

/// 关了窗口对方才要 PIN：没处输，算没发成，说得出原因。
#[test]
fn a_pin_asked_for_after_the_window_closed_fails_the_send() {
    let (mut browser, task) = browser_sending();
    drop(close_the_window(&mut browser));

    drop(browser.update(finished(task, DirectSendOutcome::PinRequired)));

    assert_eq!(
        browser.transfer_tasks.send(task).unwrap().phase,
        DirectSendPhase::Failed(DirectSendFailure::PinUnanswered)
    );
}

/// 对方没了、连取消都没有回音：程序也退得掉。
#[tokio::test]
async fn a_device_that_never_answers_does_not_keep_the_program() {
    let (mut browser, task) = browser_sending();
    drop(close_the_window(&mut browser));
    let step = |step| Message::Transfer(TransferMessage::Background(step));

    drop(browser.update(step(BackgroundWait::GivenUp)));
    assert_eq!(
        browser.transfer_tasks.send(task).unwrap().phase,
        DirectSendPhase::Canceling
    );
    assert!(browser.working_in_background(), "还在等取消的回音");

    let abandoned = browser.update(step(BackgroundWait::Abandoned));
    drive(&mut browser, abandoned).await;
    assert!(!browser.working_in_background());
}

/// 又开了窗口：等不等由用户定，之前定的时不算数。
#[test]
fn a_reopened_window_takes_over_the_transfer() {
    let (mut browser, task) = browser_sending();
    drop(close_the_window(&mut browser));
    drop(browser.update(Message::DesktopActivationReceived(
        desktop_linux::DesktopActivationEvent::FocusMainWindow(
            desktop_linux::DesktopStartupId::none(),
        ),
    )));
    assert!(browser.main_window_open());

    drop(
        browser.update(Message::Transfer(TransferMessage::Background(
            BackgroundWait::GivenUp,
        ))),
    );

    assert_eq!(
        browser.transfer_tasks.send(task).unwrap().phase,
        DirectSendPhase::Sending
    );
}

/// 只能打开一次的流在窗口关了、活还在做时一直开着：断了再开窗口就接不上。
#[tokio::test]
async fn streams_that_open_only_once_stay_open_in_the_background() {
    let directory = tempfile::tempdir().unwrap();
    let (mut browser, _) = browser_sending();
    let (handle, events) = LocalSendService::start(
        ServiceConfig {
            alias: "PC".to_owned(),
            device_type: None,
            port: 0,
            identity_path: directory.path().join("identity.pem"),
            receiver: None,
            favorites: Vec::new(),
        },
        &browser.local_send_inbox.inbox,
    )
    .unwrap();
    browser.transfer_runtime = Some(LocalSendRuntime {
        handle,
        events: OnlyReceiver::new(events),
        generation: 0,
        devices: Vec::new(),
        receiver_failure: None,
        search: DeviceSearch::default(),
    });
    let open = |browser: &FileBrowser| -> HashSet<u64> {
        let streams = browser.subscription().into_streams();
        streams.into_iter().map(|(identity, _)| identity).collect()
    };
    let only_once: HashSet<u64> = [
        browser.terminal_events_subscription(),
        browser.local_send_inbox.subscription(),
        crate::app::transfer_service::local_send_event_subscription(
            0,
            browser.transfer_runtime.as_ref().unwrap().events.share(),
        ),
    ]
    .into_iter()
    .flat_map(|subscription| subscription.into_streams())
    .map(|(identity, _)| identity)
    .collect();
    assert!(only_once.is_subset(&open(&browser)));

    drop(close_the_window(&mut browser));

    assert!(browser.working_in_background());
    assert!(only_once.is_subset(&open(&browser)));
}
