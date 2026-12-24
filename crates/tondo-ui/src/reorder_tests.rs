//! 拖着换顺序的一列：拖开才算、报从第几挪到第几、拖着的那行在上面、行里的开关照常点。每一帧照样核对两条不变量
//! （见 [`super::harness`]）。

use tondo::{InputEvent, PointerButton};

use super::harness::Harness;
use crate::{container, fill, reorder, switch, text, App, Element, WindowId};

/// 行高、行间隔（逻辑像素，测试窗口缩放是 1）。
const ROW: f64 = 30.0;
const GAP: f64 = 4.0;

struct Rows {
    names: Vec<&'static str>,
    moves: Vec<(usize, usize)>,
    toggled: usize,
    divided: bool,
}

impl App for Rows {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let rows = self
            .names
            .iter()
            .map(|name| {
                let row = match *name {
                    "开关" => Element::from(
                        switch(*name, false)
                            .on_toggle(|app: &mut Rows, _| app.toggled += 1)
                            .width(fill()),
                    ),
                    _ => text(*name).into(),
                };
                container(row).height(ROW as f32).width(fill()).into()
            })
            .collect();
        let list = reorder(rows).gap(GAP as f32);
        let list = match self.divided {
            true => list.divided(0.0),
            false => list,
        };
        list.on_move(|app: &mut Rows, from, to| {
            let name = app.names.remove(from);
            app.names.insert(to, name);
            app.moves.push((from, to));
        })
        .into()
    }
}

fn rows(names: &[&'static str]) -> Harness<Rows> {
    let mut harness = Harness::new(
        Rows {
            names: names.to_vec(),
            moves: Vec::new(),
            toggled: 0,
            divided: false,
        },
        300,
        300,
    );
    harness.settle();
    harness
}

/// 第 `index` 行中间的竖坐标（排好时）。
fn middle(index: usize) -> f64 {
    index as f64 * (ROW + GAP) + ROW / 2.0
}

fn press(harness: &mut Harness<Rows>, y: f64) {
    harness.send(InputEvent::PointerMoved { x: 100.0, y });
    harness.send(InputEvent::PointerPressed {
        x: 100.0,
        y,
        button: PointerButton::Primary,
    });
}

fn drag(harness: &mut Harness<Rows>, y: f64) {
    harness.send(InputEvent::PointerMoved { x: 100.0, y });
    harness.settle();
}

fn release(harness: &mut Harness<Rows>, y: f64) {
    harness.send(InputEvent::PointerReleased {
        x: 100.0,
        y,
        button: PointerButton::Primary,
    });
    harness.settle();
}

#[test]
fn dragging_a_row_past_others_reports_the_move_and_lands_in_place() {
    let mut harness = rows(&["一", "二", "三", "四"]);
    press(&mut harness, middle(0));
    // 拖到第三行中线下面一点：一越过了二、三。
    drag(&mut harness, middle(2) + 4.0);
    assert!(harness.runtime.app().moves.is_empty(), "拖着时不报");
    // 拖着的那行跟着指针、盖在别的行上面：点下去先点到它。
    let lifted = harness.bounds_at(100.0, middle(2) + 4.0);
    assert_eq!(lifted.y, (middle(2) + 4.0 - ROW / 2.0) as i32, "跟着指针");
    // 让开的二、三挪上去了。
    assert_eq!(harness.bounds_at(100.0, middle(0) + 2.0).height, ROW as i32);
    release(&mut harness, middle(2) + 4.0);
    assert_eq!(harness.runtime.app().moves, vec![(0, 2)]);
    assert_eq!(harness.runtime.app().names, vec!["二", "三", "一", "四"]);
    for index in 0..4 {
        assert_eq!(
            harness.bounds_at(100.0, middle(index)).y,
            (index as f64 * (ROW + GAP)) as i32,
            "第 {index} 行落回排好的位置"
        );
    }
}

#[test]
fn the_dropped_row_stays_above_its_card_until_the_card_has_faded() {
    let mut harness = rows(&["一", "二", "三", "四"]);
    press(&mut harness, middle(0));
    drag(&mut harness, middle(2) + 4.0);
    harness.send(InputEvent::PointerReleased {
        x: 100.0,
        y: middle(2) + 4.0,
        button: PointerButton::Primary,
    });
    // 卡片垫在它底下淡掉：一路上指针按到的都是行（行本身或里面的字），不是卡片。
    while harness.wants_frame() {
        harness.frames(1);
        let tree = harness.tree();
        // 根就是这一列，它的第一个子控件是卡片。
        let card = tree.children(tree.hit(crate::tree::Surface::Window, 0.0, 0.0)[0])[0];
        for y in 0..4 * (ROW + GAP) as i32 {
            let path = tree.hit(crate::tree::Surface::Window, 100.0, f64::from(y));
            assert!(!path.contains(&card), "y = {y} 按到了卡片");
        }
    }
}

#[test]
fn dragging_a_row_to_the_bottom_makes_it_the_last() {
    // 拖到头：它出不了这一列，中线最多压在最后一行的中线上；照样排到最后（2026-12-15 用户：「拖动到最边上不会让
    // 位置」）。
    let mut harness = rows(&["一", "二", "三", "四"]);
    press(&mut harness, middle(0));
    drag(&mut harness, middle(3) + 40.0);
    release(&mut harness, middle(3) + 40.0);
    assert_eq!(harness.runtime.app().moves, vec![(0, 3)]);
    press(&mut harness, middle(3));
    drag(&mut harness, 0.0);
    release(&mut harness, 0.0);
    assert_eq!(harness.runtime.app().moves, vec![(0, 3), (3, 0)]);
}

#[test]
fn a_press_that_does_not_move_is_not_a_drag() {
    let mut harness = rows(&["一", "二", "三"]);
    press(&mut harness, middle(1));
    drag(&mut harness, middle(1) + 2.0);
    release(&mut harness, middle(1) + 2.0);
    assert!(harness.runtime.app().moves.is_empty());
    // 拖回原位也不报。
    press(&mut harness, middle(1));
    drag(&mut harness, middle(1) + 12.0);
    release(&mut harness, middle(1) + 12.0);
    assert!(harness.runtime.app().moves.is_empty());
    assert_eq!(harness.runtime.app().names, vec!["一", "二", "三"]);
}

#[test]
fn controls_in_a_row_take_their_own_presses() {
    let mut harness = rows(&["一", "开关", "三"]);
    // 开关在行的右边（文字在左，开关贴右）。
    harness.click(280.0, middle(1));
    harness.settle();
    assert_eq!(harness.runtime.app().toggled, 1);
    assert!(harness.runtime.app().moves.is_empty());
}

#[test]
fn dividers_sit_between_neighbouring_rows_and_follow_them() {
    let mut harness = rows(&["一", "二", "三"]);
    harness.change(|app| app.divided = true);
    harness.settle();
    let background = harness.pixel(280, 2);
    let gap_middle = |index: usize| (middle(index) + ROW / 2.0 + GAP / 2.0) as i32 - 1;
    for index in 0..2 {
        let line = (gap_middle(index) - 1..=gap_middle(index) + 1)
            .any(|y| harness.pixel(280, y) != background);
        assert!(line, "第 {index}、{} 行中间有线", index + 1);
    }
    assert_eq!(
        harness.pixel(280, gap_middle(2)),
        background,
        "最后一行下面没有线"
    );
    // 拖着走的每一帧照样过两条不变量（线跟着挪，挪开的地方没留下旧线）；放下以后线还在行与行中间。
    press(&mut harness, middle(0));
    for step in 1..=8 {
        harness.send(InputEvent::PointerMoved {
            x: 100.0,
            y: middle(0) + f64::from(step) * 10.0,
        });
        harness.frames(1);
    }
    release(&mut harness, middle(0) + 80.0);
    assert_eq!(harness.runtime.app().names, vec!["二", "三", "一"]);
    for index in 0..2 {
        let line = (gap_middle(index) - 1..=gap_middle(index) + 1)
            .any(|y| harness.pixel(280, y) != background);
        assert!(line, "放下以后第 {index}、{} 行中间有线", index + 1);
    }
}
