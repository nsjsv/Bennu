//! 数下面那条说占比的细线：从右边量起，变了长短滑过去，格子矮了也不画到外面。

use super::harness::Harness;
use crate::{column, container, share_line, space, App, Element, WindowId};

const WIDTH: i32 = 100;

/// 占几成，格子多高（里面的数高 10）。
struct Shares(Option<f32>, i32);

impl App for Shares {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let number = share_line(space(20.0, 10.0), self.0);
        let cell = container(number).width(WIDTH as f32);
        // 最外面那个总是占满窗口。
        column![cell.height(self.1 as f32)].into()
    }
}

/// 线画了多长：从右边数过来有几个像素变了颜色，左边都没有。格子外面什么都没画。
fn length(harness: &Harness<Shares>) -> i32 {
    let tall = harness.runtime.app().1;
    let bare = harness.pixel(WIDTH / 2, 0);
    let inked = |x: &i32| (0..tall).any(|y| harness.pixel(*x, y) != bare);
    let outside = (0..WIDTH).any(|x| (tall - 1..tall + 5).any(|y| harness.pixel(x, y) != bare));
    assert!(!outside, "出格了");
    let long = (0..WIDTH).rev().take_while(inked).count() as i32;
    assert!(!(0..WIDTH - long).any(|x| inked(&x)), "是连着的一条");
    long
}

#[test]
fn the_line_is_as_long_as_the_share_and_slides_when_it_changes() {
    let mut harness = Harness::new(Shares(Some(0.5), 30), WIDTH as u32, 40);
    harness.settle();
    assert!((length(&harness) - 50).abs() <= 1);

    harness.change(|shares| shares.0 = None);
    harness.frame();
    harness.frame();
    let on_the_way = length(&harness);
    assert!((1..50).contains(&on_the_way), "{on_the_way}");
    harness.settle();
    assert_eq!(length(&harness), 0);

    harness.change(|shares| shares.0 = Some(0.01));
    harness.settle();
    assert_eq!(length(&harness), 0, "一点点不画");
}

#[test]
fn the_line_stays_inside_a_low_row() {
    let mut harness = Harness::new(Shares(Some(0.5), 12), WIDTH as u32, 40);
    harness.settle();
    assert!((length(&harness) - 50).abs() <= 1);
}
