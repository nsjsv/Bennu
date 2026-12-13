//! 分组的网格：组名一整行、组里另起一行，点、上下键跨组按列、拉框跨组名，很多组也只生成看得见的。
//! 每一帧照样核对两条不变量（见 [`super::harness`]）。

use std::cell::Cell;

use tondo::{InputEvent, Key, KeyInput, Modifiers, PointerButton};

use super::harness::Harness;
use crate::{grid, text, App, Element, Selection, WindowId};

/// 330 宽减去滚动条 14：一行放 3 格（各 105 宽、100 高），组名那一行 40 高。
const WIDTH: u32 = 330;
const HEIGHT: u32 = 400;

struct Shelves {
    groups: Vec<(String, usize)>,
    selection: Selection,
    built: Cell<usize>,
}

impl App for Shelves {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let count = self.groups.iter().map(|(_, count)| count).sum();
        grid(count, (100.0, 100.0), |app: &Shelves, index| {
            app.built.set(app.built.get() + 1);
            text(format!("第{index}")).into()
        })
        .groups(self.groups.iter().cloned())
        .selection(self.selection.clone())
        .on_select(|app: &mut Shelves, selection| app.selection = selection)
        .into()
    }
}

/// 图片 5 个（两行）、视频 0 个、文档 7 个（三行）。行：组名 0..40、40..140、140..240，空组的组名
/// 240..280，组名 280..320、320..420、420..520、520..620。
fn shelves() -> Harness<Shelves> {
    let groups = [("图片", 5), ("视频", 0), ("文档", 7)]
        .map(|(title, count)| (title.to_owned(), count))
        .to_vec();
    let mut harness = Harness::new(
        Shelves {
            groups,
            selection: Selection::default(),
            built: Cell::new(0),
        },
        WIDTH,
        HEIGHT,
    );
    harness.settle();
    harness
}

/// 第 `column` 列、上边在 `top` 那一行的格子正中。
fn cell(column: usize, top: f64) -> (f64, f64) {
    (316.0 / 3.0 * (column as f64 + 0.5), top + 50.0)
}

fn click(harness: &mut Harness<Shelves>, (x, y): (f64, f64)) {
    harness.click(x, y);
    harness.settle();
}

fn press(harness: &mut Harness<Shelves>, key: Key) {
    harness.send(InputEvent::Key(KeyInput {
        key,
        text: None,
        modifiers: Modifiers::default(),
    }));
    harness.settle();
}

fn selected(harness: &Harness<Shelves>) -> Vec<usize> {
    harness.runtime.app().selection.iter().collect()
}

#[test]
fn each_group_starts_on_a_new_line_under_its_title() {
    let mut harness = shelves();
    let title = harness.bounds_at(14.0, 30.0);
    assert!(
        title.y >= 0 && title.bottom() <= 40,
        "组名在第一行：{title:?}"
    );
    assert_eq!(title.x, 12);
    click(&mut harness, cell(1, 140.0));
    assert_eq!(selected(&harness), [4]);
    click(&mut harness, cell(0, 320.0));
    assert_eq!(selected(&harness), [5], "第二组（文档）从新的一行起");
}

#[test]
fn up_and_down_cross_groups_in_the_same_column() {
    let mut harness = shelves();
    click(&mut harness, cell(1, 140.0));
    press(&mut harness, Key::Down);
    assert_eq!(selected(&harness), [6], "跳过空组，落到下一组同一列");
    press(&mut harness, Key::Down);
    assert_eq!(selected(&harness), [9]);
    press(&mut harness, Key::Down);
    assert_eq!(selected(&harness), [11], "最后一行只有一格");
    press(&mut harness, Key::Up);
    assert_eq!(selected(&harness), [8], "往上回到第一列");
    press(&mut harness, Key::Up);
    press(&mut harness, Key::Up);
    assert_eq!(selected(&harness), [3], "上一组最后一行同一列");
}

#[test]
fn a_band_across_a_title_selects_the_cells_it_touches() {
    let mut harness = shelves();
    // 从第一组最后一行下面的空白（组名那一行左边）拉到第二组第一行的字中间。
    let (from, to) = ((2.0, 250.0), (300.0, 372.0));
    harness.send(InputEvent::PointerMoved {
        x: from.0,
        y: from.1,
    });
    harness.send(InputEvent::PointerPressed {
        x: from.0,
        y: from.1,
        button: PointerButton::Primary,
    });
    harness.send(InputEvent::PointerMoved { x: to.0, y: to.1 });
    harness.frames(2);
    harness.send(InputEvent::PointerReleased {
        x: to.0,
        y: to.1,
        button: PointerButton::Primary,
    });
    harness.settle();
    assert_eq!(selected(&harness), [5, 6, 7]);
}

#[test]
fn many_groups_still_build_only_what_shows() {
    // 10 万格分 40 组，滚到很深的地方：生成的只是看得见的几行和那几个组名。
    let groups = (0..40)
        .map(|group| (format!("第 {group} 组"), 2500))
        .collect();
    let mut harness = Harness::new(
        Shelves {
            groups,
            selection: Selection::default(),
            built: Cell::new(0),
        },
        WIDTH,
        HEIGHT,
    );
    harness.settle();
    // 按 End 一下跳到最后（隔得远先跳到离它一屏的地方，再滑最后这一屏，不一路滑过去）。
    click(&mut harness, cell(0, 40.0));
    harness.runtime.app().built.set(0);
    press(&mut harness, Key::End);
    assert_eq!(selected(&harness), [99_999]);
    // 选中变了先把原来看得见的那几格重新描述一遍，跳到离最后一屏的地方、再滑过最后这一屏：三屏（各 5 行）
    // 以内，和跳多远无关。
    let built = harness.runtime.app().built.get();
    assert!(built > 0 && built <= 3 * 3 * 5, "生成了 {built} 格");
}
