//! 分组索引栏：点栏上一组跳到那一组（组名顶到最上面），点栏不选条目；按住往上扫回到前面的组。
//! 每一帧照样核对两条不变量（见 [`super::harness`]）。

use tondo::{InputEvent, PointerButton};

use super::harness::Harness;
use crate::{list, text, App, Element, Selection, WindowId};

/// 300 宽、300 高；每组 10 行、每行 40 高，组名那一行 40 高。组名的上边：A 0、B 440、C 880。栏三格各 20 高，
/// 竖着居中（120..180），贴着右边让开滚动条（14）再空 6。
const SIDE: u32 = 300;
const RAIL_X: f64 = 290.0 - 14.0;

struct Shelf {
    selection: Selection,
}

impl App for Shelf {
    fn view(&self, _window: WindowId) -> Element<Self> {
        list(30, 40.0, |_: &Shelf, index| {
            text(format!("第{index}")).into()
        })
        .groups([("A", 10), ("B", 10), ("C", 10)])
        .group_rail([(0, "A"), (1, "B"), (2, "C")])
        .selection(self.selection.clone())
        .on_select(|app: &mut Shelf, selection| app.selection = selection)
        .into()
    }
}

fn selected(harness: &Harness<Shelf>) -> Vec<usize> {
    harness.runtime.app().selection.iter().collect()
}

#[test]
fn the_rail_jumps_to_a_group_without_choosing_an_item() {
    let mut harness = Harness::new(
        Shelf {
            selection: Selection::default(),
        },
        SIDE,
        SIDE,
    );
    harness.settle();
    // 栏上第三格：跳到 C，不选。
    harness.click(RAIL_X, 170.0);
    harness.settle();
    assert!(selected(&harness).is_empty(), "点栏不选条目");
    // C 的组名顶到最上面，下面一行是第 20 个。
    harness.click(100.0, 60.0);
    harness.settle();
    assert_eq!(selected(&harness), [20]);

    // 按住第三格往上扫到第一格：回到 A。
    harness.send(InputEvent::PointerMoved {
        x: RAIL_X,
        y: 170.0,
    });
    harness.send(InputEvent::PointerPressed {
        x: RAIL_X,
        y: 170.0,
        button: PointerButton::Primary,
    });
    harness.send(InputEvent::PointerMoved {
        x: RAIL_X,
        y: 125.0,
    });
    harness.send(InputEvent::PointerReleased {
        x: RAIL_X,
        y: 125.0,
        button: PointerButton::Primary,
    });
    harness.settle();
    harness.click(100.0, 60.0);
    harness.settle();
    assert_eq!(selected(&harness), [0]);
}
