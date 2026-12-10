use std::path::PathBuf;

use iced::mouse::ScrollDelta;

use super::super::super::FileBrowser;
use crate::config;
use crate::model::{BrowserPaneId, BrowserTab};

const PANE: BrowserPaneId = BrowserPaneId::PRIMARY;

/// 三个标签页，第二个是活动的。
fn three_tabs() -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let tabs = ["/a", "/b", "/c"]
        .into_iter()
        .enumerate()
        .map(|(id, directory)| BrowserTab::directory(id, PathBuf::from(directory)))
        .collect::<Vec<_>>();
    browser.next_tab_id = tabs.len();
    let pane = browser.pane_mut();
    pane.tabs = tabs;
    pane.active_tab_id = 1;
    browser
}

fn wheel(browser: &mut FileBrowser, delta: ScrollDelta) -> usize {
    drop(browser.switch_tab_by_wheel(PANE, delta));
    browser.pane().active_tab_id
}

fn notches(y: f32) -> ScrollDelta {
    ScrollDelta::Lines { x: 0.0, y }
}

#[test]
fn a_wheel_notch_switches_one_tab_and_stops_at_the_ends() {
    let mut browser = three_tabs();

    assert_eq!(wheel(&mut browser, notches(-1.0)), 2, "down is the right");
    assert_eq!(
        wheel(&mut browser, notches(-1.0)),
        2,
        "no wrap past the last"
    );
    assert_eq!(wheel(&mut browser, notches(1.0)), 1, "up is the left");
    assert_eq!(
        wheel(&mut browser, notches(3.0)),
        0,
        "no wrap past the first"
    );
}

#[test]
fn a_touchpad_swipe_switches_once_it_travels_a_whole_step() {
    let mut browser = three_tabs();
    let swipe = |y| ScrollDelta::Pixels { x: 0.0, y };

    assert_eq!(wheel(&mut browser, swipe(-30.0)), 1);
    assert_eq!(wheel(&mut browser, swipe(-30.0)), 2);
    // 反方向从头攒：剩下的 10 不先抵掉。
    assert_eq!(wheel(&mut browser, swipe(40.0)), 2);
    // 手势结束清零。
    assert_eq!(wheel(&mut browser, swipe(0.0)), 2);
    assert_eq!(wheel(&mut browser, swipe(40.0)), 2);
}

#[test]
fn a_late_leave_from_the_old_tab_keeps_the_new_hover() {
    let mut browser = three_tabs();

    drop(browser.tab_pointer_entered(PANE, 0));
    drop(browser.tab_pointer_entered(PANE, 2));
    drop(browser.tab_pointer_left(PANE, 0));
    assert_eq!(browser.hovered_tab(), Some((PANE, 2)));

    drop(browser.tab_pointer_left(PANE, 2));
    assert_eq!(browser.hovered_tab(), None);
}
