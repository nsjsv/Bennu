use file_operations::{FileOperationFinish, Landing, QueuedFileOperation, QueuedTransfer};
use tondo::accesskit::Role;
use tondo::{Application, Axis, InputEvent, ScrollDelta, Size};
use tondo_ui::MAIN_WINDOW;

use crate::config::default_user_config;
use crate::model::BrowserViewMode;
use crate::tondo_main::preview_window::tests::{shell, shell_with};
use crate::tondo_main::test_window::Window;
use crate::tondo_main::MainShell;
use crate::toolbar::ToolbarLayout;

const LOW: Size = Size {
    width: 1400,
    height: 360,
};

fn start(shell: &mut MainShell) {
    let transfers = vec![QueuedTransfer::new("/files/a".into(), "/files/b".into())];
    let queue = &mut shell.browser.operation_queue;
    queue.enqueue(QueuedFileOperation::Copy { transfers });
}

/// 窗口矮，侧栏放不下。
fn low_window(shell: MainShell) -> Window {
    let mut window = Window::of(shell, BrowserViewMode::List, Vec::new());
    window.runtime.configure(MAIN_WINDOW, LOW, 1.0);
    window.canvas = tondo::Canvas::new(LOW.width, LOW.height);
    window.settle();
    window
}

/// 任务那一条的按钮写着什么、上沿在哪；侧栏里最低的一行到哪。
fn strip_and_lowest_place(window: &mut Window) -> (Option<(String, f64)>, f64) {
    let tree = window.runtime.accessibility_tree(MAIN_WINDOW);
    let labelled = tree.nodes.iter().filter_map(|(_, node)| {
        let button = node.role() == Role::Button;
        Some((button, node.label()?.to_owned(), node.bounds()?))
    });
    let (strip, others): (Vec<_>, Vec<_>) =
        labelled.partition(|(_, label, _)| label.contains("Copy b") || label.contains("running"));
    let strip = strip.into_iter().find(|(button, ..)| *button);
    let strip = strip.map(|(_, label, bounds)| (label, bounds.y0));
    let places = others.iter().filter(|(_, _, bounds)| bounds.x1 < 200.0);
    let lowest = places.map(|(_, _, bounds)| bounds.y1);
    (strip, lowest.fold(0.0, f64::max))
}

/// 任务那一条自己占一条：侧栏滚到底，最后一行停在它上头；已经在底了它才来，侧栏跟着往上让。没有任务时不空一截。
#[test]
fn the_last_place_in_the_sidebar_stays_clear_of_the_task_strip() {
    let to_the_end = |window: &mut Window| {
        window.send(InputEvent::Scroll {
            x: 100.0,
            y: 200.0,
            axis: Axis::Vertical,
            delta: ScrollDelta::Pixels(5000.0),
        });
        window.settle();
    };
    let mut window = low_window(shell());
    to_the_end(&mut window);
    let (strip, lowest) = strip_and_lowest_place(&mut window);
    assert_eq!(strip, None);
    assert!(lowest > 330.0, "贴着底：{lowest}");

    window.change(start);
    window.settle();
    let (strip, lowest) = strip_and_lowest_place(&mut window);
    let (_, strip) = strip.expect("有任务");
    assert!(lowest <= strip && lowest > strip - 30.0, "{lowest} {strip}");
}

/// 侧栏藏着时在底部条里，用户一样都没排也有这一条，文件区停在它上头。
#[test]
fn with_the_sidebar_hidden_the_tasks_sit_in_the_bottom_bar() {
    let mut config = default_user_config();
    config.sidebar_visible = false;
    config.toolbars = ToolbarLayout::from_storage_names([&[], &[]], [&[], &[]]).0;
    let mut window = low_window(shell_with(config));
    assert_eq!(strip_and_lowest_place(&mut window).0, None);
    window.change(start);
    window.settle();
    let (_, strip) = strip_and_lowest_place(&mut window).0.expect("有任务");
    let bar = f64::from(LOW.height as f32 - window.browser().bottom_drawer_height());
    assert!(bar < f64::from(LOW.height) && strip >= bar, "{strip} {bar}");
}

/// 写着在做什么；同时好几件时说几件；都做完了说最近那一件。
#[test]
fn the_strip_says_what_is_being_done() {
    let mut window = low_window(shell());
    let says = |window: &mut Window| strip_and_lowest_place(window).0.expect("有任务").0;
    window.change(start);
    window.settle();
    assert_eq!(says(&mut window), "Copy b to files");
    window.change(start);
    window.settle();
    assert!(says(&mut window).contains("2 tasks running"));
    window.change(|shell| {
        let queue = &mut shell.browser.operation_queue;
        let tasks: Vec<u64> = queue.tasks().iter().map(|task| task.id).collect();
        for task in tasks {
            queue.finish(task, FileOperationFinish::Succeeded(Landing::Nowhere));
        }
    });
    window.settle();
    assert!(says(&mut window).starts_with("Copy b to files"));
}
