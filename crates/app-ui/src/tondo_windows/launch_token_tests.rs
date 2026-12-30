//! 在小窗口里点的链接、按钮要开别的程序时，激活令牌由小窗口自己去要：窗口管理器只认刚点过的那个连接。

use futures::channel::oneshot;
use tondo::{Application, InputEvent, WindowState};

use super::app::SideWindow;
use super::settings::SettingsWindow;
use super::test_window::Opened;
use super::WindowsSnapshot;
use crate::app::FileBrowser;

#[test]
fn a_side_window_asks_for_the_token_of_what_was_clicked_in_it() {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.settings_window = Some(SettingsWindow::open(1.0, None, &[]));
    let snapshot = WindowsSnapshot::of(&browser).expect("窗口开着");
    let mut settings = Opened::of(snapshot, SideWindow::Settings, (744, 684));
    browser.tondo_windows = Some(settings.thread(&browser));
    assert!(browser.focused_side_windows().is_none(), "还没点过它");

    let focus = |settings: &mut Opened, browser: &mut FileBrowser, active| {
        settings.send(InputEvent::WindowState(WindowState {
            active,
            ..WindowState::default()
        }));
        for message in settings.sent() {
            drop(browser.update(message));
        }
    };
    focus(&mut settings, &mut browser, true);
    let (reply, mut token) = oneshot::channel();
    let windows = browser.focused_side_windows().expect("设置拿着焦点");
    windows.ask_launch_token(reply);
    settings.runtime.woken();
    let asked = settings.runtime.launches();
    assert_eq!(asked.len(), 1);
    settings
        .runtime
        .launch_token(asked[0], Some("clicked".to_owned()));
    assert_eq!(token.try_recv(), Ok(Some(Some("clicked".to_owned()))));

    focus(&mut settings, &mut browser, false);
    assert!(browser.focused_side_windows().is_none(), "回到主窗口");
}
