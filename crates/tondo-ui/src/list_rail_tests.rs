//! 分组索引栏：点栏上一组跳到那一组（组名顶到最上面），点栏不选条目；按住往上扫回到前面的组。
//! 每一帧照样核对两条不变量（见 [`super::harness`]）。

use tondo::{InputEvent, PointerButton};

use super::harness::Harness;
use crate::widgets::layout::ContainerWidget;
use crate::{
    container, details, fill, list, space, text, App, Column, Element, Selection, Tone, WindowId,
    MAIN_WINDOW,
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

/// 后两组都只有一行，到不了最上面。
struct Tail;

impl App for Tail {
    fn view(&self, _window: WindowId) -> Element<Self> {
        list(30, 40.0, |_: &Tail, _| space(10, 10).into())
            .groups([("A", 28), ("B", 1), ("C", 1)])
            .group_rail([(0, "A"), (1, "B"), (2, "C")])
            .into()
    }
}

/// 点了哪一组亮哪一组，哪怕它后面不够一屏、到不了最上面；滚开了照滚到的地方亮。
#[test]
fn the_group_picked_on_the_rail_is_the_one_lit() {
    let mut harness = Harness::new(Tail, SIDE, SIDE);
    harness.settle();
    let lit = |harness: &Harness<Tail>| {
        let ground = harness.pixel(RAIL_X as i32, 110);
        let rows = [122, 142, 162].map(|top| harness.pixel(RAIL_X as i32, top) != ground);
        rows.iter().position(|lit| *lit)
    };
    assert_eq!(lit(&harness), Some(0));
    for (row, y) in [(2, 170.0), (1, 150.0), (2, 170.0)] {
        harness.click(RAIL_X, y);
        harness.settle();
        assert_eq!(lit(&harness), Some(row));
    }
    harness.wheel(100.0, 100.0, -1.0);
    harness.settle();
    assert_eq!(lit(&harness), Some(0), "滚开了：看得见的最上面是 A 的");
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

struct Table {
    column: f32,
    selection: Selection,
}

impl App for Table {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let columns = vec![Column::new("名称", self.column).grow()];
        details(30, 40.0, columns, |_: &Table, _, _| space(10, 10).into())
            .groups([("A", 10), ("B", 10), ("C", 10)])
            .group_rail([(0, "A"), (1, "B"), (2, "C")])
            .selection(self.selection.clone())
            .on_select(|app: &mut Table, selection| app.selection = selection)
            .into()
    }
}

/// 让出栏那一条各列就要横着滚时没有栏，那里点到的是条目；放得下了栏回来，点它不选条目。
#[test]
fn a_table_without_room_to_spare_has_no_rail() {
    let sheet = Table {
        column: 280.0,
        selection: Selection::default(),
    };
    let mut harness = Harness::new(sheet, SIDE, SIDE);
    // 栏在列头下面居中。
    let middle = f64::from(SIDE) / 2.0 + 14.0;
    for (column, chosen) in [(280.0, true), (200.0, false), (280.0, true)] {
        harness.change(|app| {
            app.column = column;
            app.selection = Selection::default();
        });
        harness.settle();
        harness.click(RAIL_X, middle);
        harness.settle();
        let selection = &harness.runtime.app().selection;
        assert_eq!(selection.iter().next().is_some(), chosen, "列宽 {column}");
    }
}
