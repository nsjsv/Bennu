//! 选中、悬停的底色是会动的果冻块：悬停那块跟着指针滑、从外面进来就地出现，Ctrl 点加上的从原来
//! 那块分出来滑过去，去掉的淡出，Shift 连选那一段伸长，内容在不动的指针底下滚过去时悬停那块
//! 跟着换。每一帧照样核对两条不变量（见 [`super::harness`]）。

use tondo::{Application, InputEvent, Modifiers, PointerButton, Rect};

use super::harness::Harness;
use crate::widgets::list::glow::Glow;
use crate::{list, text, App, Element, Selection};

const WIDTH: u32 = 360;
const HEIGHT: u32 = 300;
const ROW: f64 = 28.0;

#[derive(Default)]
struct Rows {
    selection: Selection,
}

impl App for Rows {
    fn view(&self) -> Element<Self> {
        list(60, ROW as f32, |_: &Rows, index| {
            text(format!("第 {index} 行")).into()
        })
        .selection(self.selection.clone())
        .on_select(|app: &mut Rows, selection| app.selection = selection)
        .into()
    }
}

fn rows() -> Harness<Rows> {
    let mut harness = Harness::new(Rows::default(), WIDTH, HEIGHT);
    harness.settle();
    harness
}

fn middle(row: usize) -> f64 {
    ROW * row as f64 + ROW / 2.0
}

/// 各块底色的范围：选中的在前，悬停那块总在最后。
fn glows(harness: &Harness<Rows>) -> Vec<Rect> {
    harness.runtime.bounds_of::<Glow>()
}

fn hover(harness: &Harness<Rows>) -> Rect {
    *glows(harness).last().expect("悬停那块一直在")
}

fn click(harness: &mut Harness<Rows>, row: usize, ctrl: bool, shift: bool) {
    harness.send(InputEvent::Modifiers(Modifiers {
        ctrl,
        shift,
        ..Modifiers::default()
    }));
    let y = middle(row);
    harness.send(InputEvent::PointerMoved { x: 100.0, y });
    harness.send(InputEvent::PointerPressed {
        x: 100.0,
        y,
        button: PointerButton::Primary,
    });
    harness.send(InputEvent::PointerReleased {
        x: 100.0,
        y,
        button: PointerButton::Primary,
    });
    harness.send(InputEvent::Modifiers(Modifiers::default()));
}

#[test]
fn the_hover_block_slides_between_rows_and_appears_in_place_from_outside() {
    let mut harness = rows();
    // 从外面进来：就在第 2 行，不从别处滑过来。
    harness.send(InputEvent::PointerMoved {
        x: 100.0,
        y: middle(2),
    });
    harness.frame();
    assert_eq!(hover(&harness).y, (ROW * 2.0) as i32);
    harness.settle();
    // 换到第 6 行：滑过去，中途在两行之间。
    harness.send(InputEvent::PointerMoved {
        x: 100.0,
        y: middle(6),
    });
    harness.frames(3);
    let sliding = hover(&harness).y;
    assert!(
        sliding > (ROW * 2.0) as i32 && sliding < (ROW * 6.0) as i32,
        "滑到半路：{sliding}"
    );
    harness.settle();
    assert_eq!(hover(&harness).y, (ROW * 6.0) as i32);
    // 出去：原地淡掉，不再要帧。
    harness.send(InputEvent::PointerLeft);
    harness.settle();
    assert_eq!(hover(&harness).y, (ROW * 6.0) as i32);
    assert!(!harness.runtime.wants_frame());
}

#[test]
fn a_ctrl_click_splits_a_block_off_and_a_removed_one_fades() {
    let mut harness = rows();
    click(&mut harness, 1, false, false);
    harness.send(InputEvent::PointerLeft);
    harness.settle();
    assert_eq!(glows(&harness).len(), 2, "一块选中、一块悬停");
    let full = glows(&harness)[0].width;
    click(&mut harness, 6, true, false);
    harness.send(InputEvent::PointerLeft);
    // 一帧帧看：先从第 1 行那块里伸出来（还连着、原来那块被拽得鼓出去），再细成一滴飞过去，到了撑开。
    let (mut attached, mut tugged, mut thinnest) = (false, false, full);
    for _ in 0..60 {
        harness.frame();
        let blocks = glows(&harness);
        let (origin, drop) = (blocks[0], blocks[1]);
        attached |= drop.y < (ROW * 2.0) as i32 && drop.bottom() > (ROW * 2.0) as i32;
        tugged |= origin.bottom() > (ROW * 2.0) as i32 + 3;
        thinnest = thinnest.min(drop.width);
    }
    assert!(attached, "刚伸出来时后头还埋在原来那块里");
    assert!(tugged, "原来那块被拽的那一头鼓出去过");
    assert!(
        thinnest * 10 < full * 6,
        "半路细成一滴：最细 {thinnest}，整行 {full}"
    );
    harness.settle();
    let blocks = glows(&harness);
    assert_eq!(blocks.len(), 3);
    assert_eq!(
        blocks[0],
        Rect::new(0, (ROW * 1.0) as i32, full, ROW as i32)
    );
    assert_eq!(
        blocks[1],
        Rect::new(0, (ROW * 6.0) as i32, full, ROW as i32),
        "到了撑开，填满第 6 行"
    );
    // Ctrl 再点第 1 行：去掉，淡出几帧以后没了。
    click(&mut harness, 1, true, false);
    harness.frames(2);
    assert_eq!(glows(&harness).len(), 3, "淡出中还在");
    harness.settle();
    let blocks = glows(&harness);
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0].y, (ROW * 6.0) as i32);
}

#[test]
fn shift_stretches_the_same_block_and_scrolling_moves_the_hover() {
    let mut harness = rows();
    click(&mut harness, 1, false, false);
    harness.settle();
    click(&mut harness, 4, false, true);
    harness.frames(2);
    assert_eq!(glows(&harness).len(), 2, "还是那一块，伸长了");
    harness.settle();
    let block = glows(&harness)[0];
    assert_eq!(
        (block.y, block.bottom()),
        ((ROW * 1.0) as i32, (ROW * 5.0) as i32)
    );
    // 指针停在第 4 行上不动，滚下去一格（三行）：悬停那块换到现在指针底下的第 7 行。
    harness.wheel(100.0, middle(4), 1.0);
    harness.settle();
    assert_eq!(hover(&harness).y, (ROW * 4.0) as i32);
    assert_eq!(harness.runtime.app().selection.len(), 4);
}

/// 侧栏：六项。
struct Side {
    place: usize,
}

impl App for Side {
    fn view(&self) -> Element<Self> {
        let entries = (0..6).map(|index| (format!("第 {index} 项"), crate::Icon::Home, index));
        crate::nav(self.place)
            .section("位置", entries)
            .on_select(|app: &mut Side, place| app.place = place)
            .into()
    }
}

#[test]
fn the_sidebar_hover_slides_between_items_too() {
    let mut harness = Harness::new(Side { place: 0 }, 260, 340);
    harness.settle();
    let hover =
        |harness: &Harness<Side>| harness.runtime.bounds_of::<crate::widgets::nav::NavHover>()[0];
    // 第一项的上边：顶上空 4、小标题 30；每项 40 高、隔 2。
    let item = |index: usize| 34.0 + 42.0 * index as f64;
    harness.send(InputEvent::PointerMoved {
        x: 100.0,
        y: item(1) + 20.0,
    });
    harness.frame();
    assert_eq!(hover(&harness).y, item(1) as i32, "从外面进来就地出现");
    harness.settle();
    harness.send(InputEvent::PointerMoved {
        x: 100.0,
        y: item(5) + 20.0,
    });
    harness.frames(3);
    let sliding = hover(&harness).y;
    assert!(
        sliding > item(1) as i32 && sliding < item(5) as i32,
        "滑到半路：{sliding}"
    );
    harness.settle();
    assert_eq!(hover(&harness).y, item(5) as i32);
}
