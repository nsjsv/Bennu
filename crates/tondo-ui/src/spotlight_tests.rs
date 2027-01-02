//! 找到的那一样亮一下（[`crate::spotlight`]）：出现时滚到看得见、垫一层底、停一会儿淡掉。

use super::harness::Harness;
use crate::{
    column, container, fill, scroll, space, spotlight, text, App, Element, Spotlight, WindowId,
    MAIN_WINDOW,
};

const WIDTH: u32 = 200;
const HEIGHT: u32 = 200;
const ROWS: usize = 20;

/// 二十行，一屏放不下；找第几行。`turn` 换了是新的一份。
struct Rows {
    sought: Option<usize>,
    turn: u32,
}

impl App for Rows {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let rows = (0..ROWS).map(|row| {
            let line = container(text(format!("{row}"))).width(fill()).height(40.0);
            spotlight(line, move |app: &Rows| app.sought == Some(row)).into()
        });
        let rows = Element::from(column(rows.collect::<Vec<_>>())).key(self.turn);
        scroll(column![rows, space(0, 40)]).height(fill()).into()
    }
}

fn harness(sought: Option<usize>) -> Harness<Rows> {
    Harness::new(Rows { sought, turn: 0 }, WIDTH, HEIGHT)
}

/// 第几行现在在哪。
fn row(harness: &Harness<Rows>, row: usize) -> tondo::Rect {
    harness.runtime.bounds_of::<Spotlight<Rows>>(MAIN_WINDOW)[row]
}

/// 那一行空白处的颜色。
fn ground(harness: &Harness<Rows>, which: usize) -> [u8; 4] {
    let bounds = row(harness, which);
    harness.pixel(bounds.x + bounds.width / 2, bounds.y + bounds.height / 2)
}

#[test]
fn the_sought_row_scrolls_into_view_lights_up_and_fades_away() {
    let mut harness = harness(Some(15));
    let plain = plain_ground();
    let mut lit = false;
    while harness.wants_frame() {
        harness.frame();
        let bounds = row(&harness, 15);
        let shown = bounds.y >= 0 && bounds.y + bounds.height <= HEIGHT as i32;
        lit |= shown && ground(&harness, 15) != plain;
    }
    let bounds = row(&harness, 15);
    assert!(
        bounds.y >= 0 && bounds.y + bounds.height <= HEIGHT as i32,
        "{bounds:?} 滚到看得见"
    );
    assert!(lit, "看得见时亮过");
    harness.wait_for_wakeup();
    harness.settle();
    assert_eq!(ground(&harness, 15), plain, "亮完淡掉");
    assert!(!harness.wants_frame(), "淡完不再要帧");
}

fn plain_ground() -> [u8; 4] {
    let mut harness = harness(None);
    harness.settle();
    ground(&harness, 2)
}

/// 只在出现时问：找的换了、这一份还在，不动；换一个 key 就是新的一份。
#[test]
fn a_new_copy_asks_again() {
    let mut harness = harness(None);
    harness.settle();
    harness.change(|app| app.sought = Some(15));
    harness.settle();
    assert!(row(&harness, 15).y >= HEIGHT as i32, "没换过，不滚");
    harness.change(|app| app.turn = 1);
    harness.settle();
    assert!(row(&harness, 15).y < HEIGHT as i32, "新的一份滚过去了");
}
