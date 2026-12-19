//! 透明图片底下的棋盘格（[`crate::checkerboard`]）：浅深相间，格子从自己的左上角数起。

use super::harness::Harness;
use crate::{checkerboard, column, App, Element, WindowId};

struct Board;

impl App for Board {
    fn view(&self, _window: WindowId) -> Element<Self> {
        column![checkerboard().width(32.0).height(32.0)]
            .padding(4)
            .into()
    }
}

#[test]
fn squares_alternate_from_the_top_left_corner() {
    let mut harness = Harness::new(Board, 64, 64);
    harness.settle();
    let at = |x, y| harness.pixel(4 + x, 4 + y);
    let light = at(2, 2);
    let dark = at(10, 2);
    assert_ne!(light, dark);
    assert_eq!(at(2, 10), dark, "下一行从深的起");
    assert_eq!(at(10, 10), light);
    assert_eq!(at(18, 2), light, "一格隔一格");
    assert_ne!(harness.pixel(40, 40), light, "只铺自己那块");
}
