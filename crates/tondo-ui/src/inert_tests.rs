//! 只给人看的几项（空文件夹下面那句「没有项目」、还在传进来的文件）：方向键跳过，点上去和点空白一样，
//! 拉框、全选、Shift 连选都不带上它们。

use std::ops::Range;

use tondo::{InputEvent, Key, KeyInput, Modifiers, PointerButton};

use super::harness::Harness;
use crate::{list, text, App, Element, Selection, WindowId};

const WIDTH: u32 = 300;
const HEIGHT: u32 = 200;
const ROW: f64 = 24.0;
/// 0、2、3、5 只给人看。
const INERT: [Range<usize>; 3] = [0..1, 2..4, 5..6];

struct Rows {
    selection: Selection,
}

impl App for Rows {
    fn view(&self, _window: WindowId) -> Element<Self> {
        list(6, ROW as f32, |_: &Rows, index| {
            text(format!("第 {index} 行")).into()
        })
        .inert(INERT)
        .selection(self.selection.clone())
        .on_select(|app: &mut Rows, selection| app.selection = selection)
        .into()
    }
}

fn rows() -> Harness<Rows> {
    let mut harness = Harness::new(
        Rows {
            selection: Selection::default(),
        },
        WIDTH,
        HEIGHT,
    );
    harness.settle();
    harness
}

fn middle(index: usize) -> f64 {
    ROW * index as f64 + ROW / 2.0
}

fn press(harness: &mut Harness<Rows>, key: Key, text: Option<&str>, modifiers: Modifiers) {
    harness.send(InputEvent::Key(KeyInput {
        key,
        text: text.map(String::from),
        modifiers,
    }));
    harness.settle();
}

fn selected(harness: &Harness<Rows>) -> (Vec<usize>, Option<usize>) {
    let selection = &harness.runtime.app().selection;
    (selection.iter().collect(), selection.cursor())
}

#[test]
fn the_keyboard_steps_over_inert_rows_and_never_rests_on_them() {
    let mut harness = rows();
    harness.click(20.0, middle(4));
    harness.click(20.0, middle(2));
    harness.settle();
    assert_eq!(
        selected(&harness),
        (vec![], None),
        "点在只给人看的上面是点空白"
    );
    let plain = Modifiers::default();
    press(&mut harness, Key::Down, None, plain);
    assert_eq!(
        selected(&harness),
        (vec![1], Some(1)),
        "没有焦点时落在第一个能选的"
    );
    press(&mut harness, Key::Down, None, plain);
    assert_eq!(selected(&harness).1, Some(4), "跳过连着的两项");
    press(&mut harness, Key::Down, None, plain);
    assert_eq!(selected(&harness).1, Some(4), "下面只剩只给人看的，不动");
    press(&mut harness, Key::Home, None, plain);
    assert_eq!(selected(&harness).1, Some(1));
    press(&mut harness, Key::Up, None, plain);
    assert_eq!(selected(&harness).1, Some(1));
    press(&mut harness, Key::End, None, plain);
    assert_eq!(selected(&harness).1, Some(4));
    let shift = Modifiers {
        shift: true,
        ..plain
    };
    press(&mut harness, Key::Up, None, shift);
    assert_eq!(
        selected(&harness),
        (vec![1, 4], Some(1)),
        "连选跨过去，不带上"
    );
    press(&mut harness, Key::Down, None, plain);
    let ctrl = Modifiers {
        ctrl: true,
        ..plain
    };
    press(&mut harness, Key::Other, Some("a"), ctrl);
    assert_eq!(selected(&harness).0, [1, 4], "全选");
}

#[test]
fn a_band_started_on_an_inert_row_selects_only_the_rows_that_can_be_chosen() {
    let mut harness = rows();
    let (from, to) = ((5.0, middle(5)), (10.0, middle(0)));
    harness.send(InputEvent::PointerMoved {
        x: from.0,
        y: from.1,
    });
    harness.send(InputEvent::PointerPressed {
        x: from.0,
        y: from.1,
        button: PointerButton::Primary,
    });
    for step in 1..=4 {
        let t = f64::from(step) / 4.0;
        harness.send(InputEvent::PointerMoved {
            x: from.0 + (to.0 - from.0) * t,
            y: from.1 + (to.1 - from.1) * t,
        });
        harness.frame();
    }
    harness.send(InputEvent::PointerReleased {
        x: to.0,
        y: to.1,
        button: PointerButton::Primary,
    });
    harness.settle();
    assert_eq!(selected(&harness).0, [1, 4]);
}
