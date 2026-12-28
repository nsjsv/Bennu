//! 单独的滚动条（[`crate::scroll_bar`]）：滑块按给的位置、长度摆；按着拖到底交回 1，没按着时跟着应用给的位置走。

use tondo::{Axis, InputEvent, PointerButton};

use super::harness::Harness;
use crate::{row, scroll_bar, space, App, Element, WindowId};

struct Bar {
    position: f64,
    dragged: Vec<f64>,
}

impl App for Bar {
    fn view(&self, _window: WindowId) -> Element<Self> {
        row![
            space(100.0, 200.0),
            scroll_bar(Axis::Vertical, self.position, 0.25).on_drag(|app: &mut Bar, at| {
                app.position = at;
                app.dragged.push(at);
            }),
        ]
        .into()
    }
}

#[test]
fn dragging_the_thumb_to_the_bottom_reports_the_end() {
    let mut harness = Harness::new(
        Bar {
            position: 0.0,
            dragged: Vec::new(),
        },
        114,
        200,
    );
    harness.settle();
    // 滑块在最上面：滑槽缩进 4，滑块 50 长。
    harness.send(InputEvent::PointerMoved { x: 107.0, y: 20.0 });
    harness.send(InputEvent::PointerPressed {
        x: 107.0,
        y: 20.0,
        button: PointerButton::Primary,
    });
    harness.send(InputEvent::PointerMoved { x: 107.0, y: 400.0 });
    harness.send(InputEvent::PointerReleased {
        x: 107.0,
        y: 400.0,
        button: PointerButton::Primary,
    });
    harness.settle();
    let last = *harness.runtime.app().dragged.last().expect("交回了位置");
    assert!((last - 1.0).abs() < 1e-6, "拖到底是 1：{last}");
}

/// 横着的一条：放不下了滑块淡入，拖到最右交回 1，又放得下了淡出，不是一下没了。
#[test]
fn a_bar_across_fades_in_when_needed_drags_and_fades_out() {
    struct Across {
        share: f64,
        at: f64,
    }
    impl App for Across {
        fn view(&self, _window: WindowId) -> Element<Self> {
            scroll_bar(Axis::Horizontal, self.at, self.share)
                .on_drag(|app: &mut Across, at| app.at = at)
                .into()
        }
    }
    let mut harness = Harness::new(
        Across {
            share: 1.0,
            at: 0.0,
        },
        200,
        14,
    );
    harness.settle();
    let blank = harness.pixel(20, 7);

    harness.change(|app| app.share = 0.25);
    harness.frame();
    harness.frame();
    let entering = harness.pixel(20, 7);
    harness.settle();
    let thumb = harness.pixel(20, 7);
    assert_ne!(thumb, blank, "放不下了有滑块");
    assert_ne!(entering, thumb, "淡着进来");

    harness.send(InputEvent::PointerMoved { x: 20.0, y: 7.0 });
    harness.send(InputEvent::PointerPressed {
        x: 20.0,
        y: 7.0,
        button: PointerButton::Primary,
    });
    harness.send(InputEvent::PointerMoved { x: 500.0, y: 7.0 });
    harness.send(InputEvent::PointerReleased {
        x: 500.0,
        y: 60.0,
        button: PointerButton::Primary,
    });
    harness.settle();
    assert!((harness.runtime.app().at - 1.0).abs() < 1e-6);
    assert_eq!(harness.pixel(20, 7), blank, "滑块到最右了");
    let thumb = harness.pixel(180, 7);

    harness.change(|app| app.share = 1.0);
    harness.frame();
    harness.frame();
    let leaving = harness.pixel(180, 7);
    assert!(leaving != thumb && leaving != blank, "淡着出去");
    harness.settle();
    assert_eq!(harness.pixel(180, 7), blank);
}
