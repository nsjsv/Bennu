//! 开着小窗口时，别人发来的、要先答的一问画在最上面那个小窗口里：主窗口被它盖着，画在那里看不见。

use local_send::{FileMetadata, Verification};
use tondo::accesskit::Role;
use tondo::{Application, InputEvent, Key, Modifiers, WindowState};

use super::app::SideWindow;
use super::settings::SettingsWindow;
use super::test_window::{executor, Opened};
use super::WindowsSnapshot;
use crate::app::transfer::tests::sample_device;
use crate::app::transfer::{
    IncomingStep, IncomingTransferConfirmation, TransferMessage, VerifiedTransferDevice,
};
use crate::app::FileBrowser;
use crate::model::Message;

/// 设置和 LocalSend 都开着，一台验证过的手机要发文件来。
pub(super) fn asked() -> FileBrowser {
    let mut phone = sample_device("phone");
    phone.protocol = "https".to_owned();
    let mut config = crate::config::default_user_config();
    config.transfer_verified_devices = vec![VerifiedTransferDevice {
        fingerprint: phone.fingerprint.clone(),
        alias: phone.alias.clone(),
    }];
    let (mut browser, _) = FileBrowser::new(config);
    browser.settings_window = Some(SettingsWindow::open(1.0, None, &[]));
    let _runtime = executor().enter();
    drop(browser.update(Message::Transfer(TransferMessage::LocalSendWindowRequested)));
    let photo = FileMetadata {
        id: "1".to_owned(),
        file_name: "a.jpg".to_owned(),
        size: 1,
        file_type: None,
        sha256: None,
        preview: None,
    };
    let verification = Verification {
        text: "ABCDEFGH".to_owned(),
        icons: std::array::from_fn(|index| index),
    };
    let incoming =
        IncomingTransferConfirmation::new(phone, "s".to_owned(), vec![photo], Some(verification));
    browser.incoming_transfers.push_back(incoming);
    browser
}

fn open(browser: &FileBrowser, window: SideWindow, size: (u32, u32)) -> Opened {
    let snapshot = WindowsSnapshot::of(browser).expect("窗口开着");
    Opened::of(snapshot, window, size)
}

#[test]
fn the_topmost_window_asks_and_the_main_window_stays_free() {
    let browser = asked();
    assert!(browser.modal().is_none() && !browser.main_window_dialog_is_open());
    let mut settings = open(&browser, SideWindow::Settings, (744, 684));
    assert!(settings.spots(Role::Dialog).is_empty(), "LocalSend 在前面");
    settings.send(InputEvent::WindowState(WindowState::default()));
    settings.sent();
    assert_eq!(settings.spots(Role::Dialog).len(), 1, "点到了设置上");
    settings.key(Key::Escape, None, Modifiers::default());
    assert!(matches!(
        settings.sent().as_slice(),
        [Message::Transfer(TransferMessage::IncomingDismissed)]
    ));
}

#[test]
fn the_question_goes_back_to_the_main_window_once_nothing_covers_it() {
    let mut browser = asked();
    drop(browser.update(Message::SideWindowClosed(SideWindow::Settings)));
    assert!(browser.modal().is_none());
    drop(browser.update(Message::SideWindowClosed(SideWindow::LocalSend)));
    assert!(browser.modal().is_some());
    drop(browser.update(Message::DismissFloating));
    assert!(browser.incoming_transfers.is_empty(), "Esc 算拒绝");
}

/// 小窗口比主窗口小得多：最小的时候两步的按钮也都点得到。
#[test]
fn every_answer_is_in_reach_in_the_smallest_window() {
    let mut browser = asked();
    let smallest = super::local_send::MIN_SIZE;
    for (step, answers) in [
        (
            IncomingStep::Request,
            ["Verify device", "Decline", "Accept"],
        ),
        (
            IncomingStep::Verify,
            ["Back", "Decline", "They match, accept"],
        ),
    ] {
        browser.incoming_transfers[0].step = step;
        let mut window = open(&browser, SideWindow::LocalSend, smallest);
        let tree = window.runtime.accessibility_tree(window.window);
        for answer in answers {
            let named = |node: &tondo::accesskit::Node| node.label() == Some(answer);
            let button = tree.nodes.iter().find(|(_, node)| named(node));
            let place = button.expect("按钮在").1.bounds().expect("排过");
            let (width, height) = (f64::from(smallest.0), f64::from(smallest.1));
            // 卡片离窗口边、按钮离卡片边都是 24。
            let card = (48.0, width - 48.0, height - 48.0);
            assert!(
                place.x0 >= card.0 && place.x1 <= card.1 && place.y1 <= card.2,
                "{step:?} {answer} {place:?}"
            );
        }
    }
}
