//! 横着放不下的一条：第一次就在最右；滚轮上下转是横着滚；`end_on` 的键换了滑回最右；放得下时不滚。
//! 每一帧照样核对两条不变量（见 [`super::harness`]）。

use super::harness::Harness;
use crate::{row, scroll_across, space, App, Element, WindowId};

/// 一段多宽（逻辑像素），一共几段。
const PIECE: f32 = 100.0;
const PIECES: usize = 5;

struct Path {
    key: u64,
}

impl App for Path {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let pieces = (0..PIECES).map(|_| space(PIECE, 20.0).into()).collect();
        scroll_across(row(pieces))
            .min_width(PIECE * PIECES as f32)
            .end_on(self.key)
            .into()
    }
}

/// 窗口最右那一点下面那一段的右边。
fn right_edge(harness: &Harness<Path>) -> i32 {
    harness.bounds_at(299.0, 10.0).right()
}

#[test]
fn starts_at_the_end_scrolls_with_the_wheel_and_goes_back_on_a_new_key() {
    let mut harness = Harness::new(Path { key: 0 }, 300, 40);
    harness.settle();
    // 一共 500 宽、看得见 300：在最右，最后一段的右边贴着窗口右边。
    assert_eq!(right_edge(&harness), 300);

    // 往前推滚轮（往上）：往左滚，最右那一点下面换成了还没到头的一段。
    harness.wheel(150.0, 10.0, -1.0);
    harness.settle();
    assert_ne!(right_edge(&harness), 300, "往上转往左滚");

    harness.change(|app| app.key = 1);
    harness.settle();
    assert_eq!(right_edge(&harness), 300, "换了键回到最右");
}

#[test]
fn fits_without_scrolling() {
    let mut harness = Harness::new(Path { key: 0 }, 600, 40);
    harness.settle();
    assert_eq!(harness.bounds_at(1.0, 10.0).x, 0);
    harness.wheel(150.0, 10.0, 1.0);
    harness.settle();
    assert_eq!(harness.bounds_at(1.0, 10.0).x, 0, "放得下不滚");
}
