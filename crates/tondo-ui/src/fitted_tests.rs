//! 按长宽比放进给的地方（[`crate::fitted`]）：等比缩到放得下，正中，小的也放大。

use super::harness::Harness;
use crate::{
    checkerboard, column, fitted, space, App, Element, Length, Space, WindowId, MAIN_WINDOW,
};

struct Square;

impl App for Square {
    fn view(&self, _window: WindowId) -> Element<Self> {
        fitted(checkerboard(), 4.0, 4.0).into()
    }
}

#[test]
fn a_square_sits_in_the_middle_of_a_wide_room_at_full_height() {
    let mut harness = Harness::new(Square, 100, 50);
    harness.settle();
    let outside = harness.pixel(10, 25);
    assert_ne!(harness.pixel(30, 2), outside, "左边从 25 起，上下顶满");
    assert_ne!(harness.pixel(70, 47), outside, "右边到 75");
    assert_eq!(harness.pixel(80, 25), outside, "两边空着");
}

struct Wide;

impl App for Wide {
    fn view(&self, _window: WindowId) -> Element<Self> {
        fitted(checkerboard(), 2.0, 1.0).into()
    }
}

#[test]
fn a_wide_picture_fills_the_width_and_centers_vertically() {
    let mut harness = Harness::new(Wide, 60, 100);
    harness.settle();
    let outside = harness.pixel(30, 10);
    assert_ne!(harness.pixel(2, 50), outside, "宽顶满，高 30，从 35 起");
    assert_eq!(harness.pixel(30, 90), outside);
}

/// 画面在上、一条在下，整块在窗口里：画面让着下面那条，自己只占画出来的高。
struct Captioned;

impl App for Captioned {
    fn view(&self, _window: WindowId) -> Element<Self> {
        column![
            fitted(checkerboard(), 2.0, 1.0).height(Length::Shrink),
            space(60, 10),
        ]
        .into()
    }
}

#[test]
fn what_follows_a_shrinking_picture_sits_right_under_it() {
    let mut harness = Harness::new(Captioned, 60, 100);
    harness.settle();
    let below = harness.runtime.bounds_of::<Space>(MAIN_WINDOW)[0];
    assert_eq!(below.y, 30);
}
