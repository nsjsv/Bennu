
use super::*;
use crate::config;
use crate::right_dock::RightDockLayout;

fn browser_with_dock() -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.main_window_width = 1400.0;
    browser.main_window_height = 900.0;
    browser.right_dock.toggle_visible();
    browser
}

/// 旧版本存下来的四格，份额合计 101018：加载时缩到 1000，画出来不能把后面的格子挤出栏外。
fn browser_with_inflated_stored_portions() -> FileBrowser {
    let (layout, _) = RightDockLayout::from_parts(
        true,
        400.0,
        true,
        [
            (vec!["preview"], 0, 20650),
            (vec!["info"], 0, 16368),
            (vec!["task_log"], 0, 32000),
            (vec!["quick_actions"], 0, 32000),
        ],
    );
    let mut user_config = config::default_user_config();
    user_config.right_dock = layout;
    let (mut browser, _) = FileBrowser::new(user_config);
    browser.main_window_width = 1400.0;
    browser.main_window_height = 1000.0;
    browser
}

/// 栏那一列在窗口里实际占的高度：窗格区顶到终端抽屉上沿，视图里栏就是这一段。
fn dock_column_height(browser: &FileBrowser) -> f32 {
    browser.main_window_height
        - crate::view::bottom_drawer_height(browser)
        - browser.main_panes_area_top()
}

fn frames_bottom(frames: &[GroupFrame]) -> f32 {
    frames
        .last()
        .map_or(0.0, |frame| frame.bounds.y + frame.bounds.height)
}

fn arrangement(browser: &FileBrowser) -> Vec<Vec<DockPanel>> {
    browser
        .right_dock
        .layout()
        .groups()
        .iter()
        .map(|group| group.panels().to_vec())
        .collect()
}

#[test]
fn groups_share_the_height_above_their_minimums_by_portion_and_locked_lone_panels_have_no_header() {
    let browser = browser_with_dock();
    let frames = browser.right_dock_group_frames();
    assert_eq!(frames.len(), 2);
    assert!(frames.iter().all(|frame| frame.header_height == 0.0));
    let spare = frames[0].bounds.height + frames[1].bounds.height
        - frames
            .iter()
            .map(|frame| min_group_height(frame.header_height))
            .sum::<f32>();
    let upper_share = (frames[0].bounds.height - min_group_height(0.0)) / spare;
    assert!((upper_share - config::DEFAULT_RIGHT_PREVIEW_PREVIEW_RATIO).abs() < 0.001);
    assert_eq!(
        frames[1].bounds.y,
        frames[0].bounds.y + frames[0].bounds.height + DIVIDER_HEIGHT
    );
    assert_eq!(
        frames[0].bounds.x,
        1400.0 - browser.right_dock_effective_width()
    );
}

#[test]
fn the_frames_fill_the_dock_column_exactly_even_for_an_old_inflated_layout() {
    let browser = browser_with_inflated_stored_portions();
    let frames = browser.right_dock_group_frames();
    assert_eq!(frames.len(), 4);
    let heights: f32 = frames.iter().map(|frame| frame.bounds.height).sum();
    let dividers = DIVIDER_HEIGHT * 3.0;
    assert!((heights + dividers - dock_column_height(&browser)).abs() < 0.01);
    assert!(
        (frames_bottom(&frames)
            - (browser.main_window_height - crate::view::bottom_drawer_height(&browser)))
        .abs()
            < 0.01,
        "no group is pushed past the dock"
    );
    for frame in &frames {
        assert!(frame.bounds.height >= min_group_height(frame.header_height));
    }
    // 份额 20650:16368:32000:32000 的次序在高度上保持。
    assert!(frames[0].bounds.height < frames[2].bounds.height);
    assert!(frames[1].bounds.height < frames[0].bounds.height);
}

#[test]
fn the_preview_viewport_height_is_the_preview_group_content_height() {
    let mut browser = browser_with_dock();
    // 解锁后预览那格有标题栏，内容区比整格矮一个标题栏。
    browser.right_dock.toggle_locked();
    let frame = browser.right_dock_group_frames()[0];
    let content_height = frame.bounds.height - frame.header_height;
    assert!(
        content_height > 200.0,
        "tall enough to not hit the viewport floor"
    );
    assert_eq!(
        browser.right_preview_panel_viewport().height,
        content_height - 2.0 * crate::app::right_preview_panel::PANEL_CONTENT_PADDING
    );
}

#[test]
fn the_panes_give_up_the_dock_width_only_while_it_is_shown() {
    let mut browser = browser_with_dock();
    let shown = browser.split_content_width();
    drop(browser.toggle_right_dock());
    let hidden = browser.split_content_width();
    assert_eq!(hidden - shown, browser.right_dock_effective_width());
    assert!(
        !browser.user_config.right_dock.is_visible(),
        "hiding is saved"
    );
}

#[test]
fn the_menu_unticks_a_panel_hidden_behind_another_tab_by_closing_it() {
    let mut browser = browser_with_dock();
    browser
        .right_dock
        .move_panel(DockPanel::Info, DropTarget::Join(0));
    browser.right_dock.select(DockPanel::Preview);

    drop(browser.handle_right_dock_message(RightDockMessage::PanelToggled(DockPanel::Info)));

    assert!(!browser.right_dock.layout().contains(DockPanel::Info));
    // 快捷键不一样：藏在后面的切到前面来。
    drop(browser.toggle_dock_panel(DockPanel::Info));
    drop(browser.toggle_dock_panel(DockPanel::Preview));
    assert!(browser.right_dock.layout().shows(DockPanel::Preview));
}

#[test]
fn a_saved_layout_is_what_a_new_window_starts_with() {
    let mut user_config = config::default_user_config();
    user_config.right_dock = RightDockLayout::from_previous_panel(true, 500.0, 0.5);
    let (browser, _) = FileBrowser::new(user_config);
    assert!(browser.right_dock.layout().is_visible());
    assert_eq!(browser.right_dock.layout().width(), 500.0);
}

#[test]
fn showing_the_tasks_panel_closes_the_floating_task_list() {
    let mut browser = browser_with_dock();
    browser.operation_queue.open_panel();

    drop(browser.toggle_dock_panel(DockPanel::TaskLog));

    assert!(browser.right_dock.layout().shows(DockPanel::TaskLog));
    assert!(!browser.operation_queue.is_panel_open());
}

/// Tondo 画的栏自己认手势，交来的是结果：拖着（宽、缝）只改内存，松开、点标签、放下面板才存。
#[test]
fn gestures_finished_on_the_drawn_dock_are_saved_and_drags_are_not() {
    let mut browser = browser_with_dock();
    browser.right_dock.toggle_locked();
    let saved = browser.user_config.right_dock.clone();
    drop(browser.handle_right_dock_message(RightDockMessage::WidthDragged(400.0)));
    drop(browser.handle_right_dock_message(RightDockMessage::SplitDragged(0, 0.2)));
    assert_eq!(browser.right_dock.layout().width(), 400.0);
    assert_eq!(browser.right_dock.layout().groups()[0].portion(), 200);
    assert_eq!(browser.user_config.right_dock, saved, "拖着不存");

    drop(browser.handle_right_dock_message(RightDockMessage::SplitChosen(0, 0.2)));
    assert_eq!(browser.user_config.right_dock, *browser.right_dock.layout());

    drop(browser.handle_right_dock_message(RightDockMessage::PanelMoved(
        DockPanel::Info,
        DropTarget::Join(0),
    )));
    assert_eq!(
        arrangement(&browser),
        vec![vec![DockPanel::Preview, DockPanel::Info]]
    );
    drop(browser.handle_right_dock_message(RightDockMessage::PanelChosen(
        DockPanel::Preview,
    )));
    let layout = browser.right_dock.layout();
    assert_eq!(layout.groups()[0].active_panel(), DockPanel::Preview);
    assert_eq!(browser.user_config.right_dock, *layout);
}
