//! 选中、悬停的底色是会动的果冻块：悬停那块跟着指针滑、从外面进来就地出现，Ctrl 点加上的从原来
//! 那块分出来滑过去，去掉的淡出，Shift 连选那一段伸长，内容在不动的指针底下滚过去时悬停那块
//! 跟着换。每一帧照样核对两条不变量（见 [`super::harness`]）。

use tondo::{InputEvent, Key, KeyInput, Modifiers, PointerButton, Rect};

use super::harness::Harness;
use crate::widgets::list::cell::Cell;
use crate::widgets::list::glow::Glow;
use crate::{column, list, text, App, Element, Selection, WindowId, MAIN_WINDOW};

const WIDTH: u32 = 360;
const HEIGHT: u32 = 300;
const ROW: f64 = 28.0;

#[derive(Default)]
struct Rows {
    selection: Selection,
}

impl App for Rows {
    fn view(&self, _window: WindowId) -> Element<Self> {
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
    harness.runtime.bounds_of::<Glow>(MAIN_WINDOW)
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
    assert!(!harness.wants_frame());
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

/// 窗口里 `y` 处那一行点一下（滚过以后行号对不上 [`middle`]）。
fn click_at(harness: &mut Harness<Rows>, y: f64, ctrl: bool) {
    harness.send(InputEvent::Modifiers(Modifiers {
        ctrl,
        ..Modifiers::default()
    }));
    harness.send(InputEvent::PointerMoved { x: 100.0, y });
    for event in [
        InputEvent::PointerPressed {
            x: 100.0,
            y,
            button: PointerButton::Primary,
        },
        InputEvent::PointerReleased {
            x: 100.0,
            y,
            button: PointerButton::Primary,
        },
    ] {
        harness.send(event);
    }
    harness.send(InputEvent::Modifiers(Modifiers::default()));
    harness.send(InputEvent::PointerLeft);
}

/// 一帧帧画到停，记下第 `index` 块选中的上边。
fn tops_until_settled(harness: &mut Harness<Rows>, index: usize) -> Vec<i32> {
    let mut tops = Vec::new();
    while harness.wants_frame() && tops.len() < 120 {
        harness.frame();
        tops.push(glows(harness)[index].y);
    }
    tops
}

#[test]
fn a_selection_scrolled_out_of_sight_still_slides_in_from_its_side() {
    let mut harness = rows();
    click(&mut harness, 1, false, false);
    harness.send(InputEvent::PointerLeft);
    harness.settle();
    harness.wheel(100.0, 150.0, 6.0);
    harness.settle();
    assert_eq!(glows(&harness).len(), 1, "滚出去的那块不在了，只剩悬停那块");
    // 原来选中的第 1 行在上面看不见的地方：新的那块从上边外面滑进来，不是原地冒出来。
    click_at(&mut harness, 150.0, false);
    let tops = tops_until_settled(&mut harness, 0);
    let landed = *tops.last().expect("滑了几帧");
    assert!(tops[0] < landed - ROW as i32, "从上面滑下来：{tops:?}");
    assert!(
        tops[0] < 0 || tops.iter().any(|top| *top < 0),
        "从上边外面进来：{tops:?}"
    );
    assert!(
        tops.windows(2).take(4).all(|pair| pair[0] <= pair[1]),
        "一路往下：{tops:?}"
    );
    assert_eq!(glows(&harness).len(), 2, "一块选中、一块悬停");
}

#[test]
fn a_ctrl_click_whose_source_scrolled_away_flies_in_from_that_side() {
    let mut harness = rows();
    click(&mut harness, 1, false, false);
    harness.send(InputEvent::PointerLeft);
    harness.settle();
    harness.wheel(100.0, 150.0, 6.0);
    harness.settle();
    click_at(&mut harness, 150.0, true);
    let tops = tops_until_settled(&mut harness, 0);
    let landed = *tops.last().expect("飞了几帧");
    assert!(tops[0] < landed - ROW as i32, "从上面飞下来：{tops:?}");
}

fn press(harness: &mut Harness<Rows>, key: Key, text: Option<&str>, ctrl: bool) {
    harness.send(InputEvent::Key(KeyInput {
        key,
        text: text.map(str::to_owned),
        modifiers: Modifiers {
            ctrl,
            ..Modifiers::default()
        },
    }));
}

#[test]
fn blocks_that_appear_because_the_selection_changed_fade_in() {
    let mut harness = rows();
    // 点一下拿焦点，再 Ctrl 点掉：什么都没选。
    click(&mut harness, 2, false, false);
    click(&mut harness, 2, true, false);
    harness.send(InputEvent::PointerLeft);
    harness.settle();
    let blank = harness.pixel(330, middle(4) as i32);
    // 全选：看得见的那一大块就地淡入，不是一下就在。
    press(&mut harness, Key::Other, Some("a"), true);
    harness.frame();
    let early = harness.pixel(330, middle(4) as i32);
    harness.settle();
    let full = harness.pixel(330, middle(4) as i32);
    assert_ne!(blank, full, "全选了");
    let distance = |a: [u8; 4], b: [u8; 4]| {
        a.iter()
            .zip(b)
            .map(|(a, b)| (i32::from(*a) - i32::from(b)).abs())
            .sum::<i32>()
    };
    assert!(
        distance(early, blank) < distance(full, blank),
        "第一帧还淡：{blank:?} {early:?} {full:?}"
    );
}

#[test]
fn jumping_far_slides_the_last_screen_and_the_highlight_follows_from_the_edge() {
    let mut harness = rows();
    click(&mut harness, 1, false, false);
    harness.send(InputEvent::PointerLeft);
    harness.settle();
    // End：隔了好几屏，先跳到离最后一屏的地方再滑；选中那块从上边外面滑进来，好几帧才到。
    press(&mut harness, Key::End, None, false);
    let tops = tops_until_settled(&mut harness, 0);
    let landed = *tops.last().expect("滑了几帧");
    assert!(tops.len() > 5, "滑了好几帧：{tops:?}");
    assert!(tops[0] < landed, "从上面来：{tops:?}");
    assert_eq!(
        landed,
        HEIGHT as i32 - ROW as i32,
        "停在最后一行（贴着底边）"
    );
}

/// 指针不动、滚轮滚过好几行：每一帧悬停那块都在指针下面那一行上，不被内容带走一大截再追回来（2026-12-14 用户：
/// 「鼠标放在一个地方，控件被框选后，滚动画面高亮会错位」）。
#[test]
fn the_hover_stays_under_a_still_pointer_while_the_list_scrolls() {
    let mut harness = rows();
    let y = middle(4);
    harness.send(InputEvent::PointerMoved { x: 100.0, y });
    harness.settle();
    harness.wheel(100.0, y, 3.0);
    let mut tops = Vec::new();
    while harness.wants_frame() && tops.len() < 240 {
        harness.frame();
        let cell = harness
            .runtime
            .bounds_of::<Cell<Rows>>(MAIN_WINDOW)
            .into_iter()
            .find(|cell| cell.contains(100.0, y))
            .expect("指针下面有一行");
        let block = hover(&harness);
        assert_eq!(
            (block.y, block.bottom()),
            (cell.y, cell.bottom()),
            "第 {} 帧",
            tops.len()
        );
        tops.push(cell.y);
    }
    assert!(tops.len() > 5, "滚了好几帧");
}

struct Folded {
    selection: Selection,
}

impl App for Folded {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let rows = list(60, ROW as f32, |_: &Folded, index| {
            text(format!("第 {index} 行")).into()
        });
        let above = column![].height(HEIGHT as f32);
        column![above, rows.selection(self.selection.clone())].into()
    }
}

/// 列表收得一行都露不出来时（窗格正在收起）又加选了一个：没有哪块要画，也没有哪一行好从旁边滑进来。
#[test]
fn choosing_one_more_while_no_row_shows_draws_nothing() {
    let selection = Selection::only(1);
    let mut harness = Harness::new(Folded { selection }, WIDTH, HEIGHT);
    harness.settle();
    harness.change(|app| app.selection = app.selection.toggled(6));
    harness.settle();
    let blocks = harness.runtime.bounds_of::<Glow>(MAIN_WINDOW);
    assert_eq!(blocks.len(), 1, "只有悬停那块");
}
