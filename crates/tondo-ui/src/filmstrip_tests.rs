//! 胶片条（[`crate::filmstrip`]）：同一个列表横过来排。光标那一项在正中，点、键盘、滚轮、拖放、换位置都照横着的来。

use tondo::{
    Application, Axis, DragOrigin, InputEvent, Key, KeyInput, PointerButton, Rect, Transfer,
    TransferKinds,
};

use super::harness::Harness;
use crate::widgets::list::cell::Cell;
use crate::widgets::list::glow::Glow;
use crate::{filmstrip, space, App, Element, Selection, WindowId, MAIN_WINDOW};

const WIDTH: i32 = 500;
const CELL: i32 = 60;
const TALL: i32 = 50;
/// 一条连滚动条多高。
const STRIP: u32 = 64;

struct Film {
    /// 排着的各张，认得出谁是谁。
    pictures: Vec<usize>,
    selection: Selection,
    dropped: Vec<usize>,
}

impl App for Film {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let order = std::rc::Rc::new(self.pictures.clone());
        let places = std::rc::Rc::clone(&order);
        filmstrip(
            self.pictures.len(),
            (CELL as f32, TALL as f32),
            |_: &Film, _| space(40, 40).into(),
        )
        .order(
            move |at| order[at],
            move |picture| places.iter().position(|other| other == picture),
        )
        .selection(self.selection.clone())
        .on_select(|app: &mut Film, selection| app.selection = selection)
        .drop_into(
            |_, _, _| Some(TransferKinds::FILES),
            |app: &mut Film, at, _, _| app.dropped.push(at),
        )
        .focused(true)
        .into()
    }
}

fn film(count: usize, chosen: usize) -> Harness<Film> {
    let app = Film {
        pictures: (0..count).collect(),
        selection: Selection::only(chosen),
        dropped: Vec::new(),
    };
    let mut harness = Harness::new(app, WIDTH as u32, STRIP);
    harness.settle();
    harness
}

/// 选中的底（只选着一个时排在最前面）。
fn chosen(harness: &Harness<Film>) -> Rect {
    harness.runtime.bounds_of::<Glow>(MAIN_WINDOW)[0]
}

fn cells(harness: &Harness<Film>) -> Vec<Rect> {
    harness.runtime.bounds_of::<Cell<Film>>(MAIN_WINDOW)
}

fn cursor(harness: &Harness<Film>) -> Option<usize> {
    harness.runtime.app().selection.cursor()
}

fn press(harness: &mut Harness<Film>, key: Key) {
    harness.send(InputEvent::Key(KeyInput {
        key,
        text: None,
        modifiers: Default::default(),
    }));
}

/// 一帧帧画到停，每帧交给 `look` 看。
fn watch<T>(harness: &mut Harness<Film>, look: impl Fn(&Harness<Film>) -> T) -> Vec<T> {
    let mut seen = Vec::new();
    while harness.wants_frame() && seen.len() < 240 {
        harness.frame();
        seen.push(look(harness));
    }
    seen
}

const MIDDLE: i32 = (WIDTH - CELL) / 2;

#[test]
fn the_cursor_sits_in_the_middle_except_at_the_ends() {
    assert_eq!(chosen(&film(1000, 0)), Rect::new(0, 0, CELL, TALL));
    let last = chosen(&film(1000, 999));
    assert_eq!(last, Rect::new(WIDTH - CELL, 0, CELL, TALL));
    let mut harness = film(1000, 500);
    assert_eq!(chosen(&harness), Rect::new(MIDDLE, 0, CELL, TALL));
    // 变宽了，正中的还是它，不用滑过去。
    let wider = tondo::Size {
        width: WIDTH as u32 + 200,
        height: STRIP,
    };
    harness.runtime.configure(MAIN_WINDOW, wider, 1.0);
    harness.resize(wider.width, wider.height);
    harness.frame();
    assert_eq!(chosen(&harness).x, MIDDLE + 100);
    harness.settle();
    assert_eq!(chosen(&harness).x, MIDDLE + 100);
}

#[test]
fn a_strip_that_fits_sits_in_the_middle() {
    let mut harness = film(3, 0);
    let start = (WIDTH - 3 * CELL) / 2;
    assert_eq!(cells(&harness)[0], Rect::new(start, 0, CELL, TALL));
    harness.click(f64::from(start + 2 * CELL + 30), 20.0);
    assert_eq!(cursor(&harness), Some(2));
    harness.settle();
    assert_eq!(chosen(&harness).x, start + 2 * CELL);
    harness.click(f64::from(start - 10), 20.0);
    assert_eq!(cursor(&harness), None, "两头空着的是空白");
}

#[test]
fn stepping_slides_the_strip_under_the_cursor() {
    let mut harness = film(1000, 500);
    press(&mut harness, Key::Right);
    assert_eq!(cursor(&harness), Some(501));
    let slid = watch(&mut harness, |harness| cells(harness)[0].x.rem_euclid(CELL));
    assert!(slid.len() > 5, "滑过去的，不是跳过去的");
    assert_eq!(chosen(&harness).x, MIDDLE);
    press(&mut harness, Key::Left);
    press(&mut harness, Key::Up);
    assert_eq!(cursor(&harness), Some(499));
    harness.settle();
    assert_eq!(chosen(&harness).x, MIDDLE);
}

#[test]
fn a_held_key_keeps_the_strip_moving_one_way() {
    let mut harness = film(1000, 300);
    let mut path = Vec::new();
    for _ in 0..12 {
        press(&mut harness, Key::Right);
        for _ in 0..2 {
            harness.frame();
            path.push(cells(&harness)[0].x);
        }
    }
    // 每帧往左滑一截，滑出去一格再从下一格起：没有往回走的。
    for pair in path.windows(2) {
        let step = (pair[0] - pair[1]).rem_euclid(CELL);
        assert!(step < CELL / 2 + CELL / 4, "一路往左：{path:?}");
    }
    harness.settle();
    assert_eq!(chosen(&harness).x, MIDDLE);
}

#[test]
fn the_wheel_and_a_drag_near_the_edge_slide_it_sideways() {
    let mut harness = film(1000, 0);
    harness.wheel(250.0, 20.0, 1.0);
    harness.settle();
    assert_eq!(chosen(&harness).x, -3 * CELL, "一格滚三张");
    let (x, y) = (f64::from(WIDTH) - 4.0, 20.0);
    harness.send(InputEvent::DragEntered {
        x,
        y,
        offered: TransferKinds::FILES,
        origin: DragOrigin::OtherApp,
    });
    harness.frames(30);
    let glow = *harness
        .runtime
        .bounds_of::<Glow>(MAIN_WINDOW)
        .last()
        .expect("亮着的那块");
    assert!(glow.contains(x, y), "亮的是指针下面那张：{glow:?}");
    harness.send(InputEvent::Dropped {
        x,
        y,
        transfer: Ok(Transfer::Files(vec!["file:///a".into()].into())),
        origin: DragOrigin::OtherApp,
    });
    let landed = harness.runtime.app().dropped[0] as i32;
    let before = 3 + x as i32 / CELL;
    assert!(landed > before, "拖在边上自己往那边滚：放进了 {landed}");
}

#[test]
fn a_new_order_slides_along_the_strip() {
    let mut harness = film(5, 0);
    let before = cells(&harness);
    harness.change(|app| app.pictures.reverse());
    let path = watch(&mut harness, |harness| cells(harness)[0]);
    assert!((path[0].x - before[4].x).abs() < CELL, "从原来那一头出发");
    assert!(path.iter().all(|cell| cell.y == 0), "只横着走：{path:?}");
    assert_eq!(path.last(), Some(&before[0]));
}

#[test]
fn the_bar_lies_along_the_bottom() {
    let mut harness = film(1000, 0);
    let bottom = f64::from(TALL) + 7.0;
    harness.send(InputEvent::PointerPressed {
        x: 20.0,
        y: bottom,
        button: PointerButton::Primary,
    });
    harness.send(InputEvent::PointerMoved {
        x: f64::from(WIDTH) - 5.0,
        y: bottom,
    });
    harness.send(InputEvent::PointerReleased {
        x: f64::from(WIDTH) - 5.0,
        y: bottom,
        button: PointerButton::Primary,
    });
    harness.settle();
    let last = *cells(&harness).last().expect("有格子");
    assert_eq!(last.right(), WIDTH, "拖到头是最后一张");
    harness.send(InputEvent::Scroll {
        x: 20.0,
        y: 20.0,
        axis: Axis::Horizontal,
        delta: tondo::ScrollDelta::Steps(-1.0),
    });
    harness.settle();
    harness.click(f64::from(WIDTH) - 10.0, 20.0);
    assert_eq!(cursor(&harness), Some(996), "横着转也滚，回了三张");
}
