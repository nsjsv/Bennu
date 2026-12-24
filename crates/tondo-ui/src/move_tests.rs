//! 拖着换顺序的列表：松手落在线画的地方、拖到边上自己滚、没拖开的按下和行里的按钮不挪。每一帧照样核对
//! 两条不变量（见 [`super::harness`]）。

use tondo::{InputEvent, PointerButton};

use super::harness::Harness;
use crate::{button, fill, list, row, text, App, Button, Element, WindowId, MAIN_WINDOW};

const WIDTH: u32 = 300;
const HEIGHT: u32 = 300;
const ROW: f64 = 28.0;
/// 按、拖都在这一列：行里的字那儿，不在按钮上。
const X: f64 = 40.0;

struct Queue {
    names: Vec<usize>,
    moves: Vec<(usize, usize)>,
    pressed: Vec<usize>,
}

impl App for Queue {
    fn view(&self, _window: WindowId) -> Element<Self> {
        list(self.names.len(), ROW as f32, |app: &Queue, index| {
            let name = app.names[index];
            row![
                text(format!("第 {name} 项")).width(fill()),
                button("删").on_press(move |app: &mut Queue| app.pressed.push(name)),
            ]
            .into()
        })
        .on_move(|app: &mut Queue, from, to| {
            let name = app.names.remove(from);
            app.names.insert(to, name);
            app.moves.push((from, to));
        })
        .into()
    }
}

fn queue(count: usize) -> Harness<Queue> {
    let mut harness = Harness::new(
        Queue {
            names: (0..count).collect(),
            moves: Vec::new(),
            pressed: Vec::new(),
        },
        WIDTH,
        HEIGHT,
    );
    harness.settle();
    harness
}

fn press(harness: &mut Harness<Queue>, (x, y): (f64, f64)) {
    harness.send(InputEvent::PointerMoved { x, y });
    harness.send(InputEvent::PointerPressed {
        x,
        y,
        button: PointerButton::Primary,
    });
}

fn release(harness: &mut Harness<Queue>, (x, y): (f64, f64)) {
    harness.send(InputEvent::PointerReleased {
        x,
        y,
        button: PointerButton::Primary,
    });
    harness.settle();
}

#[test]
fn a_dragged_row_lands_where_the_line_shows() {
    let mut harness = queue(20);
    let line = (X as i32, 3 * ROW as i32);
    let plain = harness.pixel(line.0, line.1);
    press(&mut harness, (X, 1.5 * ROW));
    // 拖到第 2、3 行中间偏下：线画在第 3 行的上边。
    harness.send(InputEvent::PointerMoved {
        x: X,
        y: 3.0 * ROW + 4.0,
    });
    harness.settle();
    assert_ne!(harness.pixel(line.0, line.1), plain, "第 2、3 行中间画了线");
    release(&mut harness, (X, 3.0 * ROW + 4.0));
    let app = harness.runtime.app();
    assert_eq!(app.moves, [(1, 2)], "第 1 个挪到线那里，挪好以后排第 2");
    assert_eq!(app.names[..4], [0, 2, 1, 3]);
    assert_eq!(harness.pixel(line.0, line.1), plain, "松手线就没了");
}

#[test]
fn a_drag_held_at_the_bottom_edge_scrolls_and_lands_past_the_rows_first_shown() {
    let mut harness = queue(100);
    let shown = (f64::from(HEIGHT) / ROW) as usize;
    press(&mut harness, (X, ROW / 2.0));
    let bottom = (X, f64::from(HEIGHT) - 4.0);
    harness.send(InputEvent::PointerMoved {
        x: bottom.0,
        y: bottom.1,
    });
    harness.frames(30);
    release(&mut harness, bottom);
    let moves = &harness.runtime.app().moves;
    assert!(
        moves.len() == 1 && moves[0].0 == 0 && moves[0].1 > shown,
        "滚下去了，落在起初看不见的地方：{moves:?}"
    );
    assert!(!harness.wants_frame(), "松开就不滚了");
}

#[test]
fn a_press_that_does_not_move_and_a_press_on_a_button_move_nothing() {
    let mut harness = queue(20);
    press(&mut harness, (X, 2.5 * ROW));
    release(&mut harness, (X, 2.5 * ROW));
    let delete = harness.runtime.bounds_of::<Button<Queue>>(MAIN_WINDOW)[0];
    let on_delete = (
        f64::from(delete.x + delete.width / 2),
        f64::from(delete.y + delete.height / 2),
    );
    press(&mut harness, on_delete);
    harness.send(InputEvent::PointerMoved {
        x: on_delete.0,
        y: on_delete.1 + 3.0 * ROW,
    });
    release(&mut harness, (on_delete.0, on_delete.1 + 3.0 * ROW));
    let app = harness.runtime.app();
    assert!(app.moves.is_empty(), "没挪：{:?}", app.moves);
    assert_eq!(app.names, (0..20).collect::<Vec<_>>());
}
