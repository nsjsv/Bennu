//! 「外观」里的「动画」开关。

use tondo::accesskit::Role;
use tondo::{Application, InputEvent, WindowRequests};

use super::{browser_on, open_at, snapshot_of};
use crate::app::FileBrowser;
use crate::model::{Message, SettingsCategory};
use crate::tondo_windows::test_window::{executor, Opened};

/// 画到停下用了几帧。
fn frames_until_still(window: &mut Opened) -> usize {
    let mut frames = 0;
    while window.runtime.wants_frame(window.window) {
        window.frame();
        frames += 1;
    }
    frames
}

/// 悬停底从一个开关挪到另一个、再换到 `to` 那一页，各用了几帧。换页前指针先出窗口：它离开控件后要原地等一会儿
/// 才收，那不是动画。
fn frames_to_hover_and_reach(
    window: &mut Opened,
    browser: &mut FileBrowser,
    to: SettingsCategory,
) -> [usize; 2] {
    let switches = window.spots(Role::Switch);
    let pointed_at = |(x, y)| InputEvent::PointerMoved { x, y };
    window.send(pointed_at(switches[0]));
    window.runtime.input(
        window.window,
        pointed_at(switches[1]),
        &mut WindowRequests::default(),
    );
    let hover = frames_until_still(window);
    window.send(InputEvent::PointerLeft);
    browser.selected_settings_category = to;
    window.hand_over(browser);
    [hover, frames_until_still(window)]
}

#[test]
fn with_animations_switched_off_the_settings_window_lands_at_once() {
    let mut browser = browser_on(SettingsCategory::View);
    let mut window = open_at(snapshot_of(&browser), (1000, 1600));
    let moving = frames_to_hover_and_reach(&mut window, &mut browser, SettingsCategory::Appearance);
    assert!(
        moving.iter().all(|frames| *frames > 10),
        "开着动画，悬停、换页都要走一会儿：{moving:?}"
    );

    let animations = window.spots(Role::Switch).pop().expect("外观页有开关");
    window.click(animations);
    let sent = window.sent();
    assert!(
        matches!(sent.as_slice(), [Message::AnimationsToggled]),
        "{sent:?}"
    );
    let _entered = executor().enter();
    drop(browser.update(Message::AnimationsToggled));
    window.show(&browser);
    let still = frames_to_hover_and_reach(&mut window, &mut browser, SettingsCategory::View);
    assert!(
        still.iter().all(|frames| *frames <= 3),
        "关了动画，换上、收尾就停：{still:?}"
    );
}
