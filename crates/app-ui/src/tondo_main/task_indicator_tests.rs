use file_operations::{QueuedFileOperation, QueuedTransfer};
use tondo::{Application, Axis, InputEvent, ScrollDelta, Size};
use tondo_ui::MAIN_WINDOW;

use crate::model::BrowserViewMode;
use crate::tondo_main::preview_window::tests::shell;
use crate::tondo_main::test_window::Window;
use crate::tondo_main::MainShell;

#[derive(PartialEq)]
enum Task {
    None,
    BeforeScrolling,
    /// 侧栏已经在底了圆钮才冒出来。
    AtTheEnd,
}

/// 窗口矮、侧栏放不下：有任务时滚到底，最后一行停在圆钮上头，不被它压着；没有任务时不多空一截。
#[test]
fn the_last_place_in_the_sidebar_scrolls_clear_of_the_task_button() {
    let copy = |shell: &mut MainShell| {
        let transfers = vec![QueuedTransfer::new("/files/a".into(), "/files/b".into())];
        let queue = &mut shell.browser.operation_queue;
        queue.enqueue(QueuedFileOperation::Copy { transfers });
    };
    let lowest_place = |task: Task| {
        let mut shell = shell();
        if task == Task::BeforeScrolling {
            copy(&mut shell);
        }
        let mut window = Window::of(shell, BrowserViewMode::List, Vec::new());
        let size = Size {
            width: 1400,
            height: 360,
        };
        window.runtime.configure(MAIN_WINDOW, size, 1.0);
        window.canvas = tondo::Canvas::new(size.width, size.height);
        window.settle();
        window.send(InputEvent::Scroll {
            x: 100.0,
            y: 200.0,
            axis: Axis::Vertical,
            delta: ScrollDelta::Pixels(5000.0),
        });
        window.settle();
        if task == Task::AtTheEnd {
            window.change(copy);
            window.settle();
        }
        let tree = window.runtime.accessibility_tree(MAIN_WINDOW);
        let mut button = None;
        let mut last = 0.0;
        for (_, node) in &tree.nodes {
            let label = node.label().or(node.value());
            let Some((label, bounds)) = label.zip(node.bounds()) else {
                continue;
            };
            if label == "Tasks" {
                button = Some(bounds.y0);
            } else if bounds.x1 < 200.0 && last < bounds.y1 {
                last = bounds.y1;
            }
        }
        (last, button)
    };
    for task in [Task::BeforeScrolling, Task::AtTheEnd] {
        let (last, button) = lowest_place(task);
        assert!(last <= button.expect("有圆钮"), "{last} {button:?}");
    }
    let (last, button) = lowest_place(Task::None);
    assert!(button.is_none());
    assert!(last > 330.0, "贴着底：{last}");
}
