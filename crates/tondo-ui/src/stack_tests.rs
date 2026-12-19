//! 叠放、包一层的排法：叠在上面的小东西按横竖两个方向分别对齐，只占自己那一块；包一层的能封顶，内容少时按内容高。
//! 每一帧照样核对两条不变量（见 [`super::harness`]）。

use tondo::Rect;

use super::harness::Harness;
use crate::{button, column, container, fill, layers, space, Align, App, Element, Tone, WindowId};

struct Corner {
    rows: usize,
    clicks: usize,
}

impl App for Corner {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let badge = container(space(20, 20)).background(Tone::Accent);
        let under = button("底下")
            .on_press(|app: &mut Corner| app.clicks += 1)
            .width(fill());
        let rows = (0..self.rows)
            .map(|_| container(space(fill(), 30)).into())
            .collect();
        column![
            layers(vec![container(under).height(100).into(), badge.into()])
                .align(Align::Start)
                .align_y(Align::End)
                .width(fill()),
            container(crate::column(rows)).max_height(100.0),
            container(space(fill(), 10)).background(Tone::Raised),
        ]
        .width(fill())
        .into()
    }
}

fn corner(rows: usize) -> Harness<Corner> {
    let mut harness = Harness::new(Corner { rows, clicks: 0 }, 200, 300);
    harness.settle();
    harness
}

#[test]
fn a_layered_badge_sits_in_its_corner_and_leaves_the_rest_to_what_is_under_it() {
    let mut harness = corner(1);
    assert_eq!(
        harness.bounds_at(10.0, 90.0),
        Rect::new(0, 80, 20, 20),
        "左下角"
    );
    harness.click(100.0, 20.0);
    harness.settle();
    assert_eq!(harness.runtime.app().clicks, 1, "别处还点得到底下的按钮");
}

#[test]
fn a_capped_container_hugs_short_content_and_stops_at_its_cap() {
    // 封顶的那块从 100 起，下面跟着一条 10 高的。
    let marker = |rows| corner(rows).bounds_at(100.0, 100.0 + 30.0 * rows as f64 + 5.0);
    assert_eq!(marker(2).y, 160, "两行 60 高，按内容");
    assert_eq!(
        corner(5).bounds_at(100.0, 205.0).y,
        200,
        "五行 150 高，封在 100"
    );
}

/// 占满的一条最宽 200：窗口再宽也只有 200，在给它的地方按对齐放。
struct Capped;

impl App for Capped {
    fn view(&self, _window: WindowId) -> Element<Self> {
        container(
            container(space(fill(), 20.0))
                .background(Tone::Card)
                .width(fill())
                .max_width(200.0),
        )
        .align_x(Align::Center)
        .width(fill())
        .into()
    }
}

#[test]
fn a_capped_width_stops_a_filling_container_and_aligns_it() {
    let mut harness = Harness::new(Capped, 600, 100);
    harness.settle();
    let bar = harness.bounds_at(300.0, 10.0);
    assert_eq!((bar.x, bar.width), (200, 200), "最宽 200，在正中");
}
