//! 单独的滚动条（[`crate::scroll_bar`]）：滑块按给的位置、长度摆；按着拖到底交回 1，没按着时跟着应用给的位置走。

use tondo::{InputEvent, PointerButton};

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
            scroll_bar(self.position, 0.25).on_drag(|app: &mut Bar, at| {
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
