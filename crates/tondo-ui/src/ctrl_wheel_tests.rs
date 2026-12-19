//! 按着 Ctrl 转滚轮：滚动区不滚，交到外面只接 Ctrl 滚轮的那一层（文件区改疏密）；没按 Ctrl 照常滚，那一层收不到。
//! 每一帧照样核对两条不变量（见 [`super::harness`]）。

use tondo::{InputEvent, Modifiers};

use super::harness::Harness;
use crate::{column, container, gestures, scroll, text, App, Element, Wheel, WindowId};

const ROW: f32 = 40.0;

#[derive(Default)]
struct Rows {
    /// 收到的 Ctrl+滚轮，每次转了几格（往上是正的）。
    zooms: Vec<Wheel>,
}

impl App for Rows {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let rows = (0..40)
            .map(|index| container(text(format!("第 {index} 行"))).height(ROW).into())
            .collect();
        gestures(scroll(column(rows)))
            .on_wheel(|app: &mut Rows, wheel, _, _| app.zooms.push(wheel))
            .wheel_needs_ctrl()
            .into()
    }
}

fn hold_ctrl(harness: &mut Harness<Rows>, ctrl: bool) {
    harness.send(InputEvent::Modifiers(Modifiers {
        ctrl,
        ..Modifiers::default()
    }));
}

/// 窗口顶上那一行现在是第几行的顶边（滚过以后是负的）。
fn first_row_top(harness: &Harness<Rows>) -> i32 {
    harness.bounds_at(20.0, 5.0).y
}

#[test]
fn ctrl_and_the_wheel_go_to_the_app_and_leave_the_scroll_alone() {
    let mut harness = Harness::new(Rows::default(), 300, 200);
    harness.settle();
    let top = first_row_top(&harness);
    hold_ctrl(&mut harness, true);
    // 往前推一格：框架报往下是正的，应用收到往上是正的。
    harness.wheel(100.0, 100.0, -1.0);
    harness.settle();
    assert_eq!(harness.runtime.app().zooms, vec![Wheel::Steps(1.0)]);
    assert_eq!(first_row_top(&harness), top, "按着 Ctrl 不滚");

    hold_ctrl(&mut harness, false);
    harness.wheel(100.0, 100.0, 1.0);
    harness.settle();
    assert_eq!(
        harness.runtime.app().zooms,
        vec![Wheel::Steps(1.0)],
        "没按 Ctrl 收不到"
    );
    assert_ne!(first_row_top(&harness), top, "没按 Ctrl 照常滚");
}
