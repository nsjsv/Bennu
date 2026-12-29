//! 两头放东西、能拖着排的一条：同一头里换顺序、拖过中间换头、手抖不算；松手、多了少了一个时从画着的地方滑到位，
//! 新出现的淡入；条变宽、少动画时直接到位；指针是抓手。每一帧照样核对两条不变量（见 [`super::harness`]）。

use tondo::{
    Application, InputEvent, Key, KeyInput, Modifiers, PointerButton, PointerShape, Rect,
    SystemSettings,
};

use super::harness::Harness;
use crate::tree::Surface;
use crate::{
    column, reorder_bar, space, App, BarEnd, BarSlot, Corner, Element, Theme, WindowId, MAIN_WINDOW,
};

/// 东西多高、同一头里隔多远（逻辑像素，测试窗口缩放是 1）。各个东西宽度不一样，按宽认出是谁。
const HEIGHT: f64 = 20.0;
const GAP: f32 = 4.0;
const WIDTH: u32 = 300;
const Y: f64 = HEIGHT / 2.0;

struct Bar {
    start: Vec<u32>,
    end: Vec<u32>,
    moves: Vec<(BarSlot, BarSlot)>,
}

impl Bar {
    fn side(&mut self, end: BarEnd) -> &mut Vec<u32> {
        match end {
            BarEnd::Start => &mut self.start,
            BarEnd::End => &mut self.end,
        }
    }
}

fn thing(width: &u32) -> Element<Bar> {
    Element::from(space(*width as f32, HEIGHT as f32)).key(*width)
}

impl App for Bar {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let bar = reorder_bar(
            self.start.iter().map(thing).collect(),
            self.end.iter().map(thing).collect(),
        )
        .gap(GAP)
        .corner(Corner::Round)
        .on_move(|app: &mut Bar, from, to| {
            let moved = app.side(from.end).remove(from.index);
            app.side(to.end).insert(to.index, moved);
            app.moves.push((from, to));
        });
        column![bar].into()
    }
}

fn bar(start: &[u32], end: &[u32]) -> Harness<Bar> {
    let mut harness = Harness::new(
        Bar {
            start: start.to_vec(),
            end: end.to_vec(),
            moves: Vec::new(),
        },
        WIDTH,
        100,
    );
    harness.settle();
    harness
}

/// `x` 处画着的那个东西：多宽（就是谁）、左边在哪、画得多浓。
fn at(harness: &Harness<Bar>, x: f64) -> Option<(u32, i32, f32)> {
    let tree = harness.tree();
    let path = tree.hit(Surface::Window, x, Y);
    let bounds = tree.bounds(*path.last()?);
    // 最深的是东西本身，外面一层是包着它的那层（淡入淡出的是它）。
    let grip = path[path.len().checked_sub(2)?];
    (bounds.height == HEIGHT as i32).then(|| (bounds.width as u32, bounds.x, tree.opacity(grip)))
}

/// 宽 `width` 的那个左边现在画在哪。
fn left_of(harness: &Harness<Bar>, width: u32) -> i32 {
    (0..WIDTH * 2)
        .find_map(|x| at(harness, f64::from(x)).filter(|(found, ..)| *found == width))
        .map(|(_, left, _)| left)
        .unwrap_or_else(|| panic!("条上没有宽 {width} 的"))
}

fn press(harness: &mut Harness<Bar>, x: f64) {
    harness.send(InputEvent::PointerMoved { x, y: Y });
    harness.send(InputEvent::PointerPressed {
        x,
        y: Y,
        button: PointerButton::Primary,
    });
}

fn drag(harness: &mut Harness<Bar>, x: f64) {
    harness.send(InputEvent::PointerMoved { x, y: Y });
    harness.settle();
}

fn release(harness: &mut Harness<Bar>, x: f64) {
    harness.send(InputEvent::PointerReleased {
        x,
        y: Y,
        button: PointerButton::Primary,
    });
}

#[test]
fn dragging_within_an_end_reorders_it() {
    // 左头 30 在 0、40 在 34；右头 60 贴右边在 240，50 在 186。
    let mut harness = bar(&[30, 40], &[50, 60]);
    assert_eq!((left_of(&harness, 30), left_of(&harness, 40)), (0, 34));
    assert_eq!((left_of(&harness, 50), left_of(&harness, 60)), (186, 240));
    // 30 的中线从 15 拖到 60：过了 40 的中线（54），没过条的一半。
    press(&mut harness, 15.0);
    drag(&mut harness, 60.0);
    assert!(harness.runtime.app().moves.is_empty(), "拖着时不报");
    assert_eq!(left_of(&harness, 30), 45, "跟着指针");
    assert_eq!(left_of(&harness, 40), 0, "40 让到前面");
    release(&mut harness, 60.0);
    harness.settle();
    let to = BarSlot {
        end: BarEnd::Start,
        index: 1,
    };
    let from = BarSlot { index: 0, ..to };
    assert_eq!(harness.runtime.app().moves, vec![(from, to)]);
    assert_eq!(harness.runtime.app().start, vec![40, 30]);
    assert_eq!((left_of(&harness, 40), left_of(&harness, 30)), (0, 44));
}

#[test]
fn dragging_past_the_middle_moves_it_to_the_other_end() {
    let mut harness = bar(&[30, 40], &[50, 60]);
    // 30 拖到 175（中线 190）：两头的空位里，排在右头第一个时它在 152，离得最近。
    press(&mut harness, 15.0);
    drag(&mut harness, 190.0);
    assert_eq!(left_of(&harness, 40), 0, "左头的往前补上");
    assert_eq!(left_of(&harness, 50), 186, "右头贴着右边，它排进来不挤别的");
    release(&mut harness, 190.0);
    harness.settle();
    let (from, to) = harness.runtime.app().moves[0];
    assert_eq!(
        (from, to),
        (
            BarSlot {
                end: BarEnd::Start,
                index: 0
            },
            BarSlot {
                end: BarEnd::End,
                index: 0
            }
        )
    );
    assert_eq!(harness.runtime.app().end, vec![30, 50, 60]);
    assert_eq!(left_of(&harness, 30), 152, "右头从右往左排：60、50、30");
}

#[test]
fn dragging_to_either_edge_puts_it_first_or_last() {
    // 拖到头：出不了条，中线最多压在头上那个的中线上；照样排到头上（2026-12-15 用户：「拖动到最边上不会让位置」）。
    let mut harness = bar(&[30, 40], &[50, 60]);
    // 右头第一个（50，中线 211）拖到最右边。
    press(&mut harness, 211.0);
    drag(&mut harness, 400.0);
    release(&mut harness, 400.0);
    harness.settle();
    assert_eq!(harness.runtime.app().end, vec![60, 50]);
    // 左头第二个（40，中线 54）拖到最左边。
    press(&mut harness, 54.0);
    drag(&mut harness, -100.0);
    release(&mut harness, -100.0);
    harness.settle();
    assert_eq!(harness.runtime.app().start, vec![40, 30]);
    assert_eq!((left_of(&harness, 40), left_of(&harness, 60)), (0, 186));
}

#[test]
fn a_press_that_barely_moves_is_not_a_drag() {
    let mut harness = bar(&[30, 40], &[50]);
    press(&mut harness, 15.0);
    drag(&mut harness, 17.0);
    assert_eq!(left_of(&harness, 30), 0, "没过手抖的距离不跟着走");
    release(&mut harness, 17.0);
    harness.settle();
    // 拖开又拖回原处也不报。
    press(&mut harness, 15.0);
    drag(&mut harness, 30.0);
    drag(&mut harness, 16.0);
    release(&mut harness, 16.0);
    harness.settle();
    assert!(harness.runtime.app().moves.is_empty());
    assert_eq!(left_of(&harness, 30), 0);
}

#[test]
fn after_the_drop_it_slides_from_where_it_was_let_go() {
    let mut harness = bar(&[30, 40], &[50, 60]);
    press(&mut harness, 15.0);
    drag(&mut harness, 190.0);
    release(&mut harness, 190.0);
    harness.frames(1);
    // 松手的那一帧已经是新顺序：它从松手的地方（175）往排好的地方（152）走了一截，没跳过去。
    assert_eq!(harness.runtime.app().end, vec![30, 50, 60]);
    let left = left_of(&harness, 30);
    assert!((153..175).contains(&left), "画在 {left}");
    harness.settle();
    assert_eq!(left_of(&harness, 30), 152);
}

#[test]
fn the_dropped_one_stays_above_its_card_until_the_card_has_faded() {
    let mut harness = bar(&[30, 40], &[50, 60]);
    press(&mut harness, 15.0);
    drag(&mut harness, 200.0);
    release(&mut harness, 200.0);
    // 卡片垫在它底下淡掉：一路上指针按到的都是东西本身（外面包的一层、它自己），不是卡片。
    while harness.wants_frame() {
        harness.frames(1);
        let tree = harness.tree();
        // 根是一列，里面是这一条，它的第一个子控件是卡片。
        let bar = tree.children(tree.hit(Surface::Window, 0.0, Y)[0])[0];
        let card = tree.children(bar)[0];
        for x in 0..WIDTH {
            let path = tree.hit(Surface::Window, f64::from(x), Y);
            assert!(!path.contains(&card), "x = {x} 按到了卡片");
        }
    }
}

#[test]
fn a_new_one_fades_in_and_its_neighbours_slide_over() {
    let mut harness = bar(&[30], &[50]);
    assert_eq!(
        at(&harness, 5.0).map(|(.., shown)| shown),
        Some(1.0),
        "一开始就在的不淡入"
    );
    // 换了描述以后排版时才定下谁该在哪，下一帧起动（动画先推、后排版）。
    harness.change(|app| app.start.insert(0, 40));
    harness.frames(2);
    let (width, left, shown) = at(&harness, 5.0).expect("40 出现在最左边");
    assert_eq!((width, left), (40, 0), "新的直接在自己的地方");
    assert!(shown > 0.0 && shown < 1.0, "淡入着：{shown}");
    let slid = left_of(&harness, 30);
    assert!((1..44).contains(&slid), "30 往右滑着让开：{slid}");
    harness.settle();
    assert_eq!(left_of(&harness, 30), 44);
    assert_eq!(at(&harness, 5.0).map(|(.., shown)| shown), Some(1.0));
    // 拿掉一个，旁边的滑回去补上。
    harness.change(|app| {
        app.start.remove(0);
    });
    harness.frames(2);
    let slid = left_of(&harness, 30);
    assert!((1..44).contains(&slid), "30 往左滑回去：{slid}");
    harness.settle();
    assert_eq!(left_of(&harness, 30), 0);
}

#[test]
fn a_wider_bar_puts_everything_in_place_at_once() {
    let mut harness = bar(&[30], &[50]);
    let size = tondo::Size {
        width: 400,
        height: 100,
    };
    harness.runtime.configure(MAIN_WINDOW, size, 1.0);
    harness.resize(400, 100);
    harness.frames(1);
    assert_eq!(
        left_of(&harness, 50),
        350,
        "贴着新的右边，不从原来的地方飞过去"
    );
    assert!(!harness.wants_frame());
}

#[test]
fn with_reduced_motion_the_drop_lands_in_one_frame() {
    let mut harness = bar(&[30, 40], &[50, 60]);
    harness.runtime.system_settings(SystemSettings {
        reduced_motion: true,
        ..SystemSettings::default()
    });
    press(&mut harness, 15.0);
    drag(&mut harness, 190.0);
    release(&mut harness, 190.0);
    harness.frames(1);
    assert_eq!(left_of(&harness, 30), 152);
    tondo::set_reduced_motion(false);
}

/// 东西自己有底色（窗口按钮的小圆）：悬停底隔开一道、照它的形状包着它，不在它后面垫一块方的。
#[test]
fn hovering_a_thing_rings_it_in_its_own_shape() {
    let mut harness = bar(&[30], &[50]);
    harness.send(InputEvent::PointerMoved { x: 15.0, y: Y });
    harness.settle();
    let thing = Rect::new(0, 0, 30, HEIGHT as i32);
    assert_eq!(
        harness.runtime.glow_rects(MAIN_WINDOW)[1],
        Some(thing.inset(-7))
    );
    assert_eq!(harness.runtime.glow_ring(MAIN_WINDOW), Some(4.0));
    // 一圈的圆角和它两头的半圆同心。
    let tree = harness.tree();
    let path = tree.hit(Surface::Window, 15.0, Y);
    let grip = path[path.len() - 2];
    let spot = tree
        .widget(grip)
        .hover_spot(tree.bounds(grip), 1.0, &Theme::default())
        .expect("拖得动的东西要悬停底");
    assert_eq!(spot.radius, HEIGHT as f32 / 2.0 + 7.0);
}

#[test]
fn the_pointer_stays_an_arrow_over_a_thing_that_can_only_be_dragged() {
    let mut harness = bar(&[30], &[50]);
    let shape = |harness: &Harness<Bar>| harness.runtime.pointer_shape(MAIN_WINDOW);
    harness.send(InputEvent::PointerMoved { x: 15.0, y: Y });
    assert_eq!(shape(&harness), PointerShape::Default);
    press(&mut harness, 15.0);
    drag(&mut harness, 60.0);
    assert_eq!(shape(&harness), PointerShape::Default);
}

#[test]
fn escape_puts_a_dragged_thing_back() {
    let mut harness = bar(&[30, 40], &[50, 60]);
    press(&mut harness, 15.0);
    drag(&mut harness, 190.0);
    harness.escape();
    assert_eq!((left_of(&harness, 30), left_of(&harness, 40)), (0, 34));
    release(&mut harness, 190.0);
    assert!(harness.runtime.app().moves.is_empty());
}

/// Alt+←/→：焦点在哪个上就挪哪个，过了中间到另一头，焦点跟着它，滑过去；到头了不动。
#[test]
fn alt_and_the_arrows_move_the_thing_that_holds_the_focus() {
    let mut harness = bar(&[20, 30], &[40]);
    let key = |harness: &mut Harness<Bar>, key: Key, alt: bool| {
        let modifiers = Modifiers {
            alt,
            ..Modifiers::default()
        };
        harness.send(InputEvent::Key(KeyInput {
            key,
            text: None,
            modifiers,
        }));
    };
    let order = |harness: &Harness<Bar>| {
        let app = harness.runtime.app();
        (app.start.clone(), app.end.clone())
    };
    key(&mut harness, Key::Tab, false);
    harness.settle();

    key(&mut harness, Key::Right, true);
    assert_eq!(order(&harness), (vec![30, 20], vec![40]));
    harness.frames(2);
    let sliding = left_of(&harness, 20);
    assert!(sliding > 0 && sliding < 34, "滑过去，不跳：{sliding}");
    harness.settle();
    key(&mut harness, Key::Right, true);
    harness.settle();
    assert_eq!(order(&harness), (vec![30], vec![20, 40]));
    for _ in 0..2 {
        key(&mut harness, Key::Right, true);
        harness.settle();
    }
    assert_eq!(order(&harness), (vec![30], vec![40, 20]), "到头了不动");
    let shown = harness.runtime.shown_focus_bounds(MAIN_WINDOW).unwrap();
    assert_eq!((shown.x, shown.width), (WIDTH as i32 - 20, 20));
    for _ in 0..4 {
        key(&mut harness, Key::Left, true);
        harness.settle();
    }
    assert_eq!(order(&harness), (vec![20, 30], vec![40]));
}
