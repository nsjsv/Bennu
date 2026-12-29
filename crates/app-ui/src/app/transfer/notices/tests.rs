//! 收件请求与通知：后台才发、哪边答都只答一次、点通知走到对照那一步、验证记录。

use desktop_linux::{NotificationAction, NotificationChoice};
use local_send::{DeviceInfo, ReceiveEvent};

use super::*;
use crate::app::transfer::tests::sample_device;
use crate::app::transfer::{DirectSendFailure, VerificationLook};
use crate::task::Action;
use crate::tondo_windows::SideWindow;
use crate::ui_request::UiRequest;

fn browser() -> FileBrowser {
    FileBrowser::new(crate::config::default_user_config()).0
}

fn sender(fingerprint: &str, protocol: &str) -> DeviceInfo {
    DeviceInfo {
        alias: "Phone".to_owned(),
        version: "2.1".to_owned(),
        fingerprint: fingerprint.to_owned(),
        device_model: None,
        device_type: None,
        download: None,
        port: local_send::DEFAULT_PORT,
        protocol: protocol.to_owned(),
        address: None,
    }
}

fn request(browser: &mut FileBrowser, session_id: &str) -> Task<Message> {
    browser.handle_transfer_message(TransferMessage::ReceiveEvent(
        ReceiveEvent::IncomingRequest {
            device: sender("F1", "https"),
            session_id: session_id.to_owned(),
            files: Vec::new(),
        },
    ))
}

/// 测试里没有运行中的服务，对照的字直接放进去。
fn pending(browser: &mut FileBrowser, session_id: &str, device: DeviceInfo) {
    let verification = device
        .is_certified()
        .then(|| local_send::Verification::between("AA", "BB"));
    browser
        .incoming_transfers
        .push_back(IncomingTransferConfirmation::new(
            device,
            session_id.to_owned(),
            Vec::new(),
            verification,
        ));
}

fn choose(
    browser: &mut FileBrowser,
    session_id: &str,
    action: NotificationAction,
) -> Task<Message> {
    browser.handle_transfer_message(TransferMessage::NotificationAnswered {
        subject: NoticeSubject::Request {
            session_id: session_id.to_owned(),
        },
        outcome: Ok(Some(NotificationChoice {
            action,
            activation_token: Some("token".to_owned()),
        })),
    })
}

fn waiting(browser: &FileBrowser) -> Vec<&str> {
    browser
        .incoming_transfers
        .iter()
        .map(|incoming| incoming.session_id.as_str())
        .collect()
}

#[test]
fn a_request_is_notified_only_while_no_window_of_ours_has_focus() {
    let mut browser = browser();
    assert_eq!(request(&mut browser, "background").units(), 1);
    assert!(browser.incoming_transfers[0].notification.is_some());

    browser.system_focused_window = Some(browser.main_window);
    assert_eq!(request(&mut browser, "main").units(), 0);
    assert!(browser.incoming_transfers[1].notification.is_none());

    browser.system_focused_window = None;
    browser.handle_side_window_focused(SideWindow::LocalSend);
    assert_eq!(request(&mut browser, "side").units(), 0);

    // 迟到的别的窗口失焦不算离开。
    browser.handle_side_window_unfocused(SideWindow::Settings);
    assert!(browser.application_has_focus());
    browser.handle_side_window_unfocused(SideWindow::LocalSend);
    assert!(!browser.application_has_focus());
}

#[test]
fn requests_wait_in_line_and_each_is_answered_only_once() {
    let mut browser = browser();
    drop(request(&mut browser, "first"));
    drop(request(&mut browser, "second"));
    assert_eq!(waiting(&browser), ["first", "second"]);

    drop(choose(&mut browser, "first", NotificationAction::Accept));
    assert_eq!(waiting(&browser), ["second"]);

    // 弹窗上晚到的一下、通知上又一下：都指着答过的那个，不能落到下一个头上。
    drop(
        browser.handle_transfer_message(TransferMessage::IncomingConfirmed {
            session_id: "first".to_owned(),
            accept: true,
        }),
    );
    drop(choose(&mut browser, "first", NotificationAction::Reject));
    drop(
        browser.handle_transfer_message(TransferMessage::IncomingVerifiedAccepted {
            session_id: "first".to_owned(),
        }),
    );
    assert_eq!(waiting(&browser), ["second"]);
    assert!(browser.user_config.transfer_verified_devices.is_empty());
}

#[test]
fn a_dismissed_notification_answers_nothing() {
    let mut browser = browser();
    drop(request(&mut browser, "s"));

    drop(
        browser.handle_transfer_message(TransferMessage::NotificationAnswered {
            subject: NoticeSubject::Request {
                session_id: "s".to_owned(),
            },
            outcome: Ok(None),
        }),
    );

    assert_eq!(waiting(&browser), ["s"]);
}

#[tokio::test]
async fn verifying_from_the_notification_raises_the_window_on_that_request() {
    use futures::StreamExt;

    let mut browser = browser();
    pending(&mut browser, "first", sender("F1", "https"));
    pending(&mut browser, "second", sender("F2", "https"));

    let actions: Vec<_> = choose(&mut browser, "second", NotificationAction::Verify)
        .into_stream()
        .expect("有活")
        .collect()
        .await;

    assert_eq!(waiting(&browser), ["second", "first"]);
    assert_eq!(browser.incoming_transfers[0].step, IncomingStep::Verify);
    assert!(matches!(
        &actions[..],
        [Action::Request(UiRequest::FocusMainWindow { token: Some(token) })] if token == "token"
    ));
}

#[test]
fn escape_leaves_the_comparison_before_it_declines() {
    let mut browser = browser();
    pending(&mut browser, "s", sender("F1", "https"));
    browser.select_incoming_step(IncomingStep::Verify);

    drop(browser.dismiss_floating());
    assert_eq!(browser.incoming_transfers[0].step, IncomingStep::Request);
    drop(browser.dismiss_floating());
    assert!(browser.incoming_transfers.is_empty());
}

#[test]
fn a_verified_device_stops_counting_when_its_fingerprint_changes() {
    let mut browser = browser();
    let phone = sender("F1", "https");
    assert_eq!(browser.sender_trust(&phone), SenderTrust::NotVerified);
    pending(&mut browser, "s", phone.clone());

    drop(
        browser.handle_transfer_message(TransferMessage::IncomingVerifiedAccepted {
            session_id: "s".to_owned(),
        }),
    );

    assert!(browser.incoming_transfers.is_empty());
    assert_eq!(browser.sender_trust(&phone), SenderTrust::Verified);
    let renewed = sender("F2", "https");
    assert_eq!(
        browser.sender_trust(&renewed),
        SenderTrust::FingerprintChanged
    );
    // 自称明文、报着验证过的指纹：不算。
    assert_eq!(
        browser.sender_trust(&sender("F1", "http")),
        SenderTrust::Unverifiable
    );
    // 改个自称也躲不过提醒。
    assert_eq!(
        browser.sender_trust(&sender("F2", "http")),
        SenderTrust::FingerprintChanged
    );

    drop(browser.handle_transfer_message(TransferMessage::VerificationForgotten("F1".to_owned())));
    assert_eq!(browser.sender_trust(&phone), SenderTrust::NotVerified);
}

#[test]
fn the_comparison_text_is_grouped_without_changing_it() {
    let fingerprints = "0123456789ABCDEF".repeat(8);

    let lines = crate::app::transfer::verification_lines(&fingerprints);

    assert_eq!(lines.len(), 4);
    assert_eq!(lines[0], "0123 4567 89AB CDEF 0123 4567 89AB CDEF");
    assert_eq!(lines.concat().replace(' ', ""), fingerprints);
}

#[test]
fn icons_come_first_and_the_text_is_one_choice_away() {
    let mut browser = browser();
    assert_eq!(browser.verification_look, VerificationLook::Icons);

    drop(
        browser.handle_transfer_message(TransferMessage::VerificationLookSelected(
            VerificationLook::Text,
        )),
    );

    assert_eq!(browser.verification_look, VerificationLook::Text);
}

/// 发完说发给了谁、几个；一个都没成的不说「完成」；取消的、文字送到了的不打扰。
#[test]
fn a_finished_send_says_how_it_went() {
    let failure = || local_send::FileFailure {
        file_name: "b.txt".to_owned(),
        reason: local_send::TransferFailure::Silent,
    };
    let ended = |sent, failed| DirectSendPhase::Finished {
        sent,
        failed,
        details_open: false,
    };
    let notice = |phase| {
        let mut send = DirectSendState::sending_to(sample_device("AA"));
        send.phase = phase;
        send_notice(&send, "手机")
    };

    let (summary, body) = notice(ended(2, Vec::new())).unwrap();
    assert_eq!(summary, tr!("Files sent"));
    assert_eq!(body, tr!("Sent %1 file(s) to %2.", 2, "手机"));
    let (summary, _) = notice(ended(1, vec![failure()])).unwrap();
    assert_eq!(summary, tr!("Files sent"));
    let (summary, _) = notice(ended(0, vec![failure()])).unwrap();
    assert_eq!(summary, tr!("Could not send to %1", "手机"));
    let (_, body) = notice(DirectSendPhase::Failed(DirectSendFailure::PinUnanswered)).unwrap();
    assert_eq!(body, tr!("This device requires a PIN"));
    assert_eq!(notice(DirectSendPhase::Canceled), None);

    let mut text = DirectSendState::sending_text_to(sample_device("AA"));
    text.phase = ended(0, Vec::new());
    assert_eq!(send_notice(&text, "手机"), None);
}
