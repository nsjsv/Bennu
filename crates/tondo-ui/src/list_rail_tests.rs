//! 分组索引栏：点栏上一组跳到那一组（组名顶到最上面），点栏不选条目；按住往上扫回到前面的组。
//! 每一帧照样核对两条不变量（见 [`super::harness`]）。

use tondo::{InputEvent, PointerButton};

use super::harness::Harness;
use crate::widgets::layout::ContainerWidget;
use crate::{
    container, fill, list, space, text, App, Element, Selection, Tone, WindowId, MAIN_WINDOW,
};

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

struct Rows {
    grouped: bool,
}

impl App for Rows {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let bar = |_: &Rows, _| container(space(fill(), 10)).background(Tone::Accent).into();
        let rows = list(30, 40.0, bar);
        match self.grouped {
            true => rows
                .groups([("A", 10), ("B", 10), ("C", 10)])
                .group_rail([(0, "很长的名字"), (1, "B"), (2, "C")])
                .into(),
            false => rows.into(),
        }
    }
}

/// 栏不压着行：行在它左边收住，分组、不分了时一点点让、一点点放宽，栏跟着淡入淡出。
#[test]
fn rows_make_room_for_the_rail_and_take_it_back() {
    let mut harness = Harness::new(Rows { grouped: false }, SIDE, SIDE);
    harness.settle();
    let right = |harness: &Harness<Rows>| {
        let bars = harness.runtime.bounds_of::<ContainerWidget>(MAIN_WINDOW);
        let widest = bars.iter().max_by_key(|bar| bar.width).expect("画着行");
        widest.right()
    };
    let whole = right(&harness);
    let mut change = |grouped: bool| -> Vec<i32> {
        harness.change(|app| app.grouped = grouped);
        let mut seen = Vec::new();
        while harness.wants_frame() {
            harness.frame();
            seen.push(right(&harness));
        }
        seen
    };
    let narrowing = change(true);
    let widening = change(false);
    let narrow = *narrowing.last().expect("动了几帧");
    assert!(whole - narrow > 50, "让出整个名字那么宽：{narrowing:?}");
    assert!(
        narrowing.is_sorted_by(|a, b| a >= b) && narrowing[0] > narrow + 20,
        "{narrowing:?}"
    );
    assert!(
        widening.is_sorted() && widening[0] < whole - 20,
        "{widening:?}"
    );
    assert_eq!(widening.last(), Some(&whole));
}
