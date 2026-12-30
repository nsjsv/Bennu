//! 设置的每一页、LocalSend、发送到手机里没有哪个控件的焦点圈、悬停圈被裁掉。主窗口的在
//! `tondo_main/outline_tests.rs`。

use super::app::SideWindow;
use super::question_tests::asked;
use super::settings::SettingsWindow;
use super::test_window::{executor, Opened};
use super::WindowsSnapshot;
use crate::actions::editor::{ActionEditor, ActionTemplate};
use crate::actions::RunValues;
use crate::app::transfer::{IncomingStep, LocalSendPage, TransferMessage};
use crate::app::FileBrowser;
use crate::model::{Message, SettingsCategory, SettingsSubpage};

/// 高到什么都不用滚：滚到一半露出半截的不算。
const HEIGHT: u32 = 6000;

fn cut_in(
    browser: &FileBrowser,
    window: SideWindow,
    width: u32,
) -> Vec<(tondo::Rect, tondo::Rect)> {
    let snapshot = WindowsSnapshot::of(browser).expect("窗口开着");
    let opened = Opened::of(snapshot, window, (width, HEIGHT));
    opened.runtime.cut_outlines(opened.window)
}

#[test]
fn no_control_in_the_side_windows_has_its_outline_cut() {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.settings_window = Some(SettingsWindow::open(1.0, None, &[]));
    let mut cut = Vec::new();
    for category in SettingsCategory::ALL {
        browser.selected_settings_category = category;
        let found = cut_in(&browser, SideWindow::Settings, 900);
        cut.extend(
            found
                .into_iter()
                .map(|found| (format!("{category:?}"), found)),
        );
    }
    let editor = ActionEditor::from_template(
        ActionTemplate::ALL[0],
        browser.action_library.types(),
        RunValues::starting_now(),
    );
    browser.selected_settings_category = SettingsCategory::Actions;
    browser.settings_subpage = Some(SettingsSubpage::ActionEditor(Box::new(editor)));
    let found = cut_in(&browser, SideWindow::Settings, 900);
    cut.extend(
        found
            .into_iter()
            .map(|found| ("编辑动作".to_owned(), found)),
    );

    let _runtime = executor().enter();
    drop(browser.update(Message::Transfer(TransferMessage::LocalSendWindowRequested)));
    for page in [LocalSendPage::Devices, LocalSendPage::History] {
        browser.local_send_page = page;
        let found = cut_in(&browser, SideWindow::LocalSend, 460);
        cut.extend(
            found
                .into_iter()
                .map(|found| (format!("LocalSend {page:?}"), found)),
        );
    }
    for step in [IncomingStep::Request, IncomingStep::Verify] {
        let mut browser = asked();
        browser.incoming_transfers[0].step = step;
        let found = cut_in(&browser, SideWindow::LocalSend, 460);
        cut.extend(
            found
                .into_iter()
                .map(|found| (format!("要发文件来 {step:?}"), found)),
        );
    }
    assert!(cut.is_empty(), "{cut:#?}");
}
