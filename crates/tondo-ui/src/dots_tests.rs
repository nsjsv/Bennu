//! 一簇颜色点：一个点 8 宽，多一个往右错开 4；没有颜色时不占地方。每一帧照样核对两条不变量（见 [`super::harness`]）。

use super::harness::Harness;
use crate::{dots, row, space, App, Dot, Element, WindowId};

struct Cluster {
    dots: Vec<Dot>,
}

impl App for Cluster {
    fn view(&self, _window: WindowId) -> Element<Self> {
        // 后面垫一块，量得出点那一簇占多宽。
        row![dots(self.dots.clone()), space(20.0, 8.0)].into()
    }
}

/// 后面垫的那一块从哪起（量的那一点三种情况都落在它上面）。
fn after(dots: Vec<Dot>) -> i32 {
    let mut harness = Harness::new(Cluster { dots }, 100, 20);
    harness.settle();
    harness.bounds_at(19.0, 4.0).x
}

#[test]
fn dots_overlap_and_take_no_room_when_empty() {
    assert_eq!(after(vec![]), 0);
    assert_eq!(after(vec![Dot::Gray]), 8);
    assert_eq!(after(vec![Dot::Hue(22.0), Dot::Hue(250.0), Dot::Gray]), 16);
}
