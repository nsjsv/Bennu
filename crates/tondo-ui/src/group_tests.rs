//! 分组的网格：组名一整行、组里另起一行，点、上下键跨组按列、拉框跨组名，很多组也只生成看得见的。
//! 每一帧照样核对两条不变量（见 [`super::harness`]）。

use std::cell::Cell;
use std::rc::Rc;

use tondo::{InputEvent, Key, KeyInput, Modifiers, PointerButton};

use super::harness::Harness;
use crate::widgets::list::cell;
use crate::{grid, list, text, App, Element, Selection, WindowId, MAIN_WINDOW};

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

struct Regrouped {
    /// 条目按先后，各组几个。
    items: Vec<u32>,
    groups: Vec<usize>,
    cursor: usize,
}

impl App for Regrouped {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let order = Rc::new(self.items.clone());
        let looked_up = Rc::clone(&order);
        let rows = list(self.items.len(), 40.0, |app: &Regrouped, index| {
            text(format!("第{}", app.items[index])).into()
        })
        .order(
            move |index| order[index],
            move |id: &u32| looked_up.iter().position(|item| item == id),
        )
        .selection(Selection::only(self.cursor));
        match self.groups.is_empty() {
            true => rows.into(),
            false => rows
                .groups(self.groups.iter().map(|count| ("组", *count)))
                .into(),
        }
    }
}

fn regrouped(groups: Vec<usize>, cursor: usize) -> Harness<Regrouped> {
    let app = Regrouped {
        items: (0..30).collect(),
        groups,
        cursor,
    };
    let mut harness = Harness::new(app, WIDTH, HEIGHT);
    harness.settle();
    harness
}

/// 最上面那一项画在多高。
fn first_row(harness: &Harness<Regrouped>) -> i32 {
    harness
        .runtime
        .bounds_of::<cell::Cell<Regrouped>>(MAIN_WINDOW)[0]
        .y
}

/// 停在顶上时分了组，第一个组名也看得见。
#[test]
fn grouping_at_the_top_leaves_the_first_title_in_sight() {
    let mut harness = regrouped(Vec::new(), 2);
    harness.change(|app| app.groups = vec![10, 20]);
    harness.settle();
    assert_eq!(first_row(&harness), 40);
}

/// 看得见的最后一行（360..400）是组里最后一个，删了它，光标到下一组的第一个：那一行隔着组名（400..440），也滚进来。
#[test]
fn the_cursor_passed_on_over_a_title_stays_in_sight() {
    let mut harness = regrouped(vec![9, 21], 8);
    assert_eq!(first_row(&harness), 40);
    harness.change(|app| {
        app.items.remove(8);
        app.groups = vec![8, 21];
    });
    harness.settle();
    assert_eq!(first_row(&harness), 0, "滚了一行");
}
