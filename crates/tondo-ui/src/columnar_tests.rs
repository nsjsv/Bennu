//! 一列列排的列表（[`crate::columnar`]）：从上往下排满一列再换右边一列，整块横着滚。点、键盘、滚轮、拉框、分组都照横着的来。

use tondo::{Application, InputEvent, Key, KeyInput, PointerButton, Rect};

use super::harness::Harness;
use crate::widgets::list::cell::Cell;
use crate::widgets::list::glow::Glow;
use crate::{columnar, fill, space, App, Element, Selection, WindowId, MAIN_WINDOW};

const WIDE: i32 = 100;
const TALL: i32 = 20;
/// 每项左右空出来的，和底下滚动条那一条。
const GAP: i32 = 4;
const BAR: i32 = 14;
/// 一列正好五项，底下还余 7。
const HEIGHT: i32 = 5 * TALL + 7 + BAR;
/// 组名那一截。
const HEAD: i32 = 40;

struct Files {
    count: usize,
    groups: Vec<(&'static str, usize)>,
    selection: Selection,
}

impl App for Files {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let cell = (WIDE as f32, TALL as f32);
        let files = columnar(self.count, cell, |_: &Files, _| {
            space(fill(), fill()).into()
        });
        let files = match self.groups.is_empty() {
            true => files,
            false => files.groups(self.groups.iter().copied()),
        };
        files
            .selection(self.selection.clone())
            .on_select(|app: &mut Files, selection| app.selection = selection)
            .focused(true)
            .into()
    }
}

fn files(count: usize, width: i32, height: i32) -> Harness<Files> {
    let app = Files {
        count,
        groups: Vec::new(),
        selection: Selection::default(),
    };
    let mut harness = Harness::new(app, width as u32, height as u32);
    harness.settle();
    harness
}

fn cells(harness: &Harness<Files>) -> Vec<Rect> {
    harness.runtime.bounds_of::<Cell<Files>>(MAIN_WINDOW)
}

fn chosen(harness: &Harness<Files>) -> Vec<usize> {
    harness.runtime.app().selection.iter().collect()
}

fn press(harness: &mut Harness<Files>, key: Key) -> Option<usize> {
    harness.send(InputEvent::Key(KeyInput {
        key,
        text: None,
        modifiers: Default::default(),
    }));
    harness.settle();
    harness.runtime.app().selection.cursor()
}

/// 第 `column` 列第 `row` 项的正中。
fn middle(column: i32, row: i32) -> (f64, f64) {
    (
        f64::from(column * WIDE + WIDE / 2),
        f64::from(row * TALL + TALL / 2),
    )
}

#[test]
fn a_column_fills_up_before_the_next_one_starts() {
    let harness = files(12, 350, HEIGHT);
    let cells = cells(&harness);
    assert_eq!(cells.len(), 12);
    assert_eq!(cells[0], Rect::new(0, 0, WIDE, TALL));
    assert_eq!(cells[4], Rect::new(0, 4 * TALL, WIDE, TALL));
    assert_eq!(cells[5], Rect::new(WIDE, 0, WIDE, TALL));
    assert_eq!(cells[11], Rect::new(2 * WIDE, TALL, WIDE, TALL));
}

#[test]
fn another_height_fills_the_columns_anew() {
    let mut harness = files(12, 350, HEIGHT);
    let taller = tondo::Size {
        width: 350,
        height: (HEIGHT + TALL) as u32,
    };
    harness.runtime.configure(MAIN_WINDOW, taller, 1.0);
    harness.resize(taller.width, taller.height);
    harness.settle();
    let cells = cells(&harness);
    assert_eq!(cells[5], Rect::new(0, 5 * TALL, WIDE, TALL));
    assert_eq!(cells[6], Rect::new(WIDE, 0, WIDE, TALL));
}

/// 一屏几百项，按一下方向键、选中的底滑过去的每一帧都只重新摆变了的。
#[test]
fn moving_the_cursor_places_only_what_changed() {
    let mut harness = files(5_000, 2000, 40 * TALL + BAR);
    press(&mut harness, Key::Down);
    let everything = harness.tree().collect(|_| true).len();
    assert!(everything > 1_500, "一屏放得下七百多项");
    harness.send(InputEvent::Key(KeyInput {
        key: Key::Down,
        text: None,
        modifiers: Default::default(),
    }));
    let mut frames = 0;
    while harness.wants_frame() {
        harness.frame();
        frames += 1;
        let walked = harness.tree().walked;
        assert!(
            walked < 40,
            "第 {frames} 帧重新摆了 {walked} 个，一共 {everything} 个"
        );
    }
    assert!(frames > 2, "选中的底是滑过去的");
}

#[test]
fn only_the_columns_in_sight_are_built() {
    let mut harness = files(100_000, 350, HEIGHT);
    assert_eq!(cells(&harness).len(), 20, "看得见的四列");
    assert_eq!(press(&mut harness, Key::End), Some(99_999));
    assert!(cells(&harness).len() <= 20);
}

#[test]
fn up_and_down_walk_on_into_the_next_column_and_sideways_keeps_the_row() {
    let mut harness = files(12, 350, HEIGHT);
    let (x, y) = middle(0, 3);
    harness.click(x, y);
    assert_eq!(press(&mut harness, Key::Down), Some(4));
    assert_eq!(press(&mut harness, Key::Down), Some(5), "到底了接着下一列");
    assert_eq!(press(&mut harness, Key::Up), Some(4));
    assert_eq!(press(&mut harness, Key::Right), Some(9), "还在第五行");
    assert_eq!(press(&mut harness, Key::Right), Some(11), "那一列没这么长");
    assert_eq!(press(&mut harness, Key::Right), Some(11));
    assert_eq!(press(&mut harness, Key::Left), Some(6));
    assert_eq!(press(&mut harness, Key::Left), Some(1));
    assert_eq!(press(&mut harness, Key::Left), Some(1));
}

#[test]
fn stepping_out_of_sight_brings_the_column_in() {
    let mut harness = files(1000, 350, HEIGHT);
    let (x, y) = middle(2, 0);
    harness.click(x, y);
    assert_eq!(press(&mut harness, Key::Right), Some(15));
    let shown = harness.runtime.bounds_of::<Glow>(MAIN_WINDOW)[0];
    assert_eq!(shown.right(), 350, "刚好整列露出来：{shown:?}");
    assert_eq!(press(&mut harness, Key::PageDown), Some(30), "三列半一屏");
}

#[test]
fn turning_the_wheel_slides_it_a_column_sideways() {
    let mut harness = files(1000, 350, HEIGHT);
    let (x, y) = middle(2, 1);
    harness.click(x, y);
    harness.wheel(x, y, 1.0);
    harness.settle();
    let chosen = harness.runtime.bounds_of::<Glow>(MAIN_WINDOW)[0];
    assert_eq!((chosen.x, chosen.y), (WIDE, TALL));
}

/// 横着滚也只画露出来的那几列：像素整块挪过去，不是每一帧把一屏几百项重画一遍。
#[test]
fn sliding_sideways_moves_the_pixels_and_repaints_only_what_it_must() {
    let (width, height) = (2000, 40 * TALL + BAR);
    let mut harness = files(5_000, width, height);
    let mut frames = 0;
    for _ in 0..4 {
        harness.wheel(1000.0, 400.0, 1.0);
        while harness.wants_frame() {
            let changed = harness.frame().bounds();
            let repainted = harness.repainted();
            if repainted.bounds().width == changed.width {
                continue;
            }
            frames += 1;
            // 中间的那些整块平移，只有左右两头（被裁着、外面多备着）的要重新摆。
            let everything = harness.tree().collect(|_| true).len();
            let walked = harness.tree().walked;
            assert!(
                walked < everything / 2,
                "重新摆了 {walked} 个，一共 {everything} 个"
            );
            let area: i64 = repainted.rects().iter().map(|rect| rect.area()).sum();
            assert!(
                area < i64::from(width * height) / 4,
                "重画了 {area} 像素：{:?}",
                repainted.rects()
            );
        }
    }
    assert!(frames > 10, "横着滚时应该挪像素，只有 {frames} 帧挪了");
}

#[test]
fn a_box_from_the_gap_between_columns_takes_what_it_touches() {
    let mut harness = files(1000, 350, HEIGHT);
    let gap = f64::from(WIDE);
    harness.click(gap, 30.0);
    assert!(chosen(&harness).is_empty(), "两列中间是空白");
    harness.send(InputEvent::PointerPressed {
        x: gap,
        y: 30.0,
        button: PointerButton::Primary,
    });
    for x in [gap + 20.0, gap + f64::from(WIDE) + 20.0] {
        harness.send(InputEvent::PointerMoved { x, y: 50.0 });
    }
    assert_eq!(chosen(&harness), [6, 7, 11, 12]);
    harness.send(InputEvent::PointerReleased {
        x: 220.0,
        y: 50.0,
        button: PointerButton::Primary,
    });
}

#[test]
fn the_tint_covers_exactly_what_can_be_clicked() {
    let mut harness = files(12, 350, HEIGHT);
    let edge = f64::from(WIDE + GAP);
    harness.click(edge - 0.5, 30.0);
    assert!(chosen(&harness).is_empty());
    harness.click(edge + 0.5, 30.0);
    assert_eq!(chosen(&harness), [6]);
    harness.settle();
    // 圆角以内的一行上看。
    let tinted = |x: i32| harness.pixel(x, 30) != harness.pixel(WIDE, 30);
    assert!(!tinted(WIDE + GAP - 1));
    assert!(tinted(WIDE + GAP));
    assert!(tinted(2 * WIDE - GAP - 1));
    assert!(!tinted(2 * WIDE - GAP));
}

#[test]
fn each_group_starts_a_column_below_its_name() {
    let mut harness = files(10, 550, HEIGHT + HEAD);
    harness.change(|app| app.groups = vec![("照片", 7), ("文档", 3)]);
    harness.settle();
    let cells = cells(&harness);
    assert_eq!(cells[0], Rect::new(0, HEAD, WIDE, TALL));
    assert_eq!(cells[4].y, HEAD + 4 * TALL);
    assert_eq!(cells[5], Rect::new(WIDE, HEAD, WIDE, TALL));
    let next = cells[7];
    assert_eq!(next.y, HEAD, "另起一列");
    assert!(next.x > 2 * WIDE, "和前一组空开一点");
    harness.click(f64::from(next.x + 20), 20.0);
    assert!(chosen(&harness).is_empty(), "组名上是空白");
    harness.click(f64::from(next.x + 20), f64::from(HEAD + 10));
    assert_eq!(chosen(&harness), [7]);
    assert_eq!(press(&mut harness, Key::Left), Some(5), "跨组还在第一行");
}
