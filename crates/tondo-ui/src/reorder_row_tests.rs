//! 能拖着换顺序的一排（标签条）：按下就选上、拖开才算、报从第几挪到第几、中键单独报、里面的关闭按钮照常点、
//! 占满的平分剩下的宽。每一帧照样核对两条不变量（见 [`super::harness`]）。

use tondo::{InputEvent, PointerButton, Rect};

use super::harness::Harness;
use crate::widgets::pulled_tab::PulledTab;
use crate::{
    column, container, fill, icon_button, reorder_row, row, text, App, Element, Icon, IconButton,
    Landing, Pull, WindowId, MAIN_WINDOW,
};

/// 每个多宽、间隔（逻辑像素，测试窗口缩放是 1）；占满时四个平分 `WIDTH`。
const TAB: f64 = 60.0;
const GAP: f64 = 4.0;
const WIDTH: u32 = 400;
const Y: f64 = 15.0;

#[derive(Default)]
struct Tabs {
    names: Vec<&'static str>,
    /// 占满宽（终端的标签）还是按内容宽（每个 `TAB`）。
    filled: bool,
    /// 放不下时最窄缩到多宽。
    least: f32,
    /// 现在是第几个；不说的那几条测试不管它滚到哪。
    current: Option<usize>,
    selected: Vec<usize>,
    closed: Vec<usize>,
    moves: Vec<(usize, usize)>,
    pulls: Vec<(usize, Pull)>,
    /// 拉出去的松手有没有地方收。
    taken: bool,
}

/// 一个标签的样子：名字、关闭按钮。
fn face(name: &'static str) -> Element<Tabs> {
    let close = icon_button(Icon::Close).on_press(|app: &mut Tabs| app.closed.push(99));
    row![container(text(name)).width(fill()), close]
        .height(30.0)
        .into()
}

impl App for Tabs {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let tabs = self
            .names
            .iter()
            .map(|name| {
                let tab = match self.filled {
                    true => container(face(name)).width(fill()),
                    false => container(face(name)).width(TAB as f32),
                };
                Element::from(tab).key(*name)
            })
            .collect();
        let tabs = reorder_row(tabs)
            .gap(GAP as f32)
            .least(self.least)
            .selected(self.current)
            .on_select(|app: &mut Tabs, index| {
                app.selected.push(index);
                app.current = app.current.map(|_| index);
            })
            .on_middle_press(|app: &mut Tabs, index| app.closed.push(index))
            .on_move(|app: &mut Tabs, from, to| {
                let name = app.names.remove(from);
                app.names.insert(to, name);
                app.moves.push((from, to));
            })
            .on_pull(
                |app: &Tabs, index| face(app.names[index]),
                |app: &mut Tabs, index, pull| {
                    app.pulls.push((index, pull));
                    match app.taken {
                        true => {
                            if pull == Pull::Dropped {
                                app.names.remove(index);
                            }
                            Landing::Taken
                        }
                        false => Landing::Refused,
                    }
                },
            );
        column![tabs].width(fill()).into()
    }
}

fn tabs(names: &[&'static str], filled: bool) -> Harness<Tabs> {
    let mut harness = Harness::new(
        Tabs {
            names: names.to_vec(),
            filled,
            ..Tabs::default()
        },
        WIDTH,
        100,
    );
    harness.settle();
    harness
}

/// 按内容宽时第 `index` 个左半边的横坐标（排好时；右半边是关闭按钮）。
fn left_half(index: usize) -> f64 {
    index as f64 * (TAB + GAP) + 10.0
}

fn press(harness: &mut Harness<Tabs>, x: f64, button: PointerButton) {
    harness.send(InputEvent::PointerMoved { x, y: Y });
    harness.send(InputEvent::PointerPressed { x, y: Y, button });
}

fn drag(harness: &mut Harness<Tabs>, x: f64) {
    harness.send(InputEvent::PointerMoved { x, y: Y });
    harness.settle();
}

fn release(harness: &mut Harness<Tabs>, x: f64, button: PointerButton) {
    harness.send(InputEvent::PointerReleased { x, y: Y, button });
    harness.settle();
}

#[test]
fn pressing_a_tab_chooses_it_and_dragging_it_past_others_moves_it() {
    let mut harness = tabs(&["一", "二", "三", "四"], false);
    press(&mut harness, left_half(0), PointerButton::Primary);
    assert_eq!(
        harness.runtime.app().selected,
        vec![0],
        "按下就选上，不等松开"
    );
    // 拖过二、三：左边到了第三个的位置再往右一点。
    drag(&mut harness, left_half(2) + 4.0);
    assert!(harness.runtime.app().moves.is_empty(), "拖着时不报");
    let lifted = harness.bounds_at(left_half(2) + 4.0, Y);
    assert_eq!(lifted.x, (left_half(2) + 4.0 - 10.0) as i32, "跟着指针");
    release(&mut harness, left_half(2) + 4.0, PointerButton::Primary);
    assert_eq!(harness.runtime.app().moves, vec![(0, 2)]);
    assert_eq!(harness.runtime.app().names, vec!["二", "三", "一", "四"]);
    for index in 0..4 {
        assert_eq!(
            harness.bounds_at(left_half(index), Y).x,
            (index as f64 * (TAB + GAP)) as i32,
            "第 {index} 个落回排好的位置"
        );
    }
}

#[test]
fn a_press_that_does_not_move_only_chooses() {
    let mut harness = tabs(&["一", "二", "三"], false);
    press(&mut harness, left_half(1), PointerButton::Primary);
    drag(&mut harness, left_half(1) + 2.0);
    release(&mut harness, left_half(1) + 2.0, PointerButton::Primary);
    assert_eq!(harness.runtime.app().selected, vec![1]);
    assert!(harness.runtime.app().moves.is_empty());
    // 拖到头：出不了这一排，照样排到最后。
    press(&mut harness, left_half(0), PointerButton::Primary);
    drag(&mut harness, f64::from(WIDTH));
    release(&mut harness, f64::from(WIDTH), PointerButton::Primary);
    assert_eq!(harness.runtime.app().moves, vec![(0, 2)]);
}

#[test]
fn a_middle_press_reports_the_tab_without_choosing_it() {
    let mut harness = tabs(&["一", "二", "三"], false);
    press(&mut harness, left_half(2), PointerButton::Middle);
    release(&mut harness, left_half(2), PointerButton::Middle);
    let app = harness.runtime.app();
    assert_eq!(app.closed, vec![2]);
    assert!(app.selected.is_empty(), "中键不算选上");
}

#[test]
fn the_close_button_takes_its_own_press() {
    let mut harness = tabs(&["一", "二"], false);
    // 关闭按钮贴着第二个的右边。
    let close = TAB + GAP + TAB - 12.0;
    press(&mut harness, close, PointerButton::Primary);
    drag(&mut harness, close + 30.0);
    release(&mut harness, close + 30.0, PointerButton::Primary);
    let app = harness.runtime.app();
    assert!(app.selected.is_empty(), "按在关闭按钮上不算选上");
    assert!(app.moves.is_empty(), "从关闭按钮上拖不起来");
}

#[test]
fn filled_tabs_share_the_width_and_still_move() {
    let mut harness = tabs(&["一", "二", "三", "四"], true);
    let each = (f64::from(WIDTH) - 3.0 * GAP) / 4.0;
    let left = |index: usize| index as f64 * (each + GAP);
    for index in 0..4 {
        let bounds = harness.bounds_at(left(index) + 10.0, Y);
        assert_eq!(bounds.x, left(index) as i32, "第 {index} 个从这里起");
    }
    press(&mut harness, left(3) + 10.0, PointerButton::Primary);
    drag(&mut harness, 5.0);
    release(&mut harness, 5.0, PointerButton::Primary);
    assert_eq!(harness.runtime.app().moves, vec![(3, 0)]);
    assert_eq!(harness.runtime.app().names, vec!["四", "一", "二", "三"]);
}

/// 放不下时缩到最窄为止，再多就横着滚：选着的那个一直看得见，点到的、滚轮换到的都是看着的那一个。
#[test]
fn too_many_tabs_scroll_and_keep_the_selected_one_in_view() {
    let names = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"];
    let mut harness = Harness::new(
        Tabs {
            names: names.to_vec(),
            filled: true,
            least: TAB as f32,
            current: Some(9),
            ..Tabs::default()
        },
        WIDTH,
        100,
    );
    harness.settle();
    // 十个 60 宽、隔 4：一共 636，看得见 400，滚在最右；最右边那一点是最后一个。
    let right = f64::from(WIDTH) - 1.0;
    assert_eq!(harness.bounds_at(right, Y).right(), WIDTH as i32);

    // 滚轮往上转一格换到前一个；半格攒着。
    let turn = |harness: &mut Harness<Tabs>, steps: f64| {
        harness.wheel(200.0, Y, steps);
        harness.settle();
    };
    turn(&mut harness, -1.0);
    turn(&mut harness, 0.5);
    assert_eq!(harness.runtime.app().selected, [8]);
    turn(&mut harness, 0.5);
    turn(&mut harness, 1.0);
    assert_eq!(harness.runtime.app().selected, [8, 9], "到头为止");

    // 换到最前面那个：滑回最左。按着的位置照滚了多少认。
    harness.change(|app| app.current = Some(0));
    harness.settle();
    press(&mut harness, left_half(1), PointerButton::Primary);
    assert_eq!(harness.runtime.app().selected, [8, 9, 1]);
}

#[test]
fn a_tab_pulled_off_the_row_reports_where_it_is_and_keeps_the_order() {
    let mut harness = tabs(&["一", "二", "三"], false);
    press(&mut harness, left_half(0), PointerButton::Primary);
    let mut move_to = |x, y| {
        harness.send(InputEvent::PointerMoved { x, y });
        harness.settle();
    };
    // 横着挪、手歪一点都还是排顺序。
    move_to(left_half(1), 44.0);
    move_to(200.0, 130.0);
    move_to(left_half(0), Y);
    move_to(210.0, 140.0);
    harness.send(InputEvent::PointerReleased {
        x: 210.0,
        y: 140.0,
        button: PointerButton::Primary,
    });
    harness.settle();
    let app = harness.runtime.app();
    assert_eq!(
        app.pulls,
        [
            (0, Pull::At(200.0, 130.0)),
            (0, Pull::Back),
            (0, Pull::At(210.0, 140.0)),
            (0, Pull::Dropped)
        ]
    );
    assert!(app.moves.is_empty(), "松在外面不换顺序");
}

/// 多一个标签从零撑开，少一个收到零，旁边的一帧一帧地让，不跳；收着的点不到，序号照还在的数。
#[test]
fn tabs_grow_in_and_shrink_away_while_the_others_make_room() {
    for filled in [false, true] {
        let mut harness = tabs(&["一", "二", "三"], filled);
        // 各个的关闭按钮贴着自己的右边。
        let edges = |harness: &Harness<Tabs>| -> Vec<i32> {
            let closes = harness.runtime.bounds_of::<IconButton<Tabs>>(MAIN_WINDOW);
            closes.iter().map(|close| close.right()).collect()
        };
        let resting = edges(&harness);
        harness.change(|app| {
            app.names.insert(1, "新");
        });
        harness.frame();
        let mut seen = vec![edges(&harness)];
        while harness.wants_frame() {
            harness.frame();
            seen.push(edges(&harness));
        }
        let last = |at: usize| -> Vec<i32> { seen.iter().map(|edges| edges[at]).collect() };
        let farthest = |edges: Vec<i32>| {
            let steps = edges.windows(2).map(|pair| (pair[1] - pair[0]).abs());
            steps.max()
        };
        assert!(farthest(last(3)) < Some(TAB as i32 / 2), "{seen:?}");
        assert_eq!(seen.last().map(Vec::len), Some(4));

        harness.change(|app| {
            app.names.remove(1);
        });
        harness.frame();
        harness.frame();
        // 正收着的那个后面的「二」：点它报的是现在的第几个。
        let second = edges(&harness)[2];
        harness.click(f64::from(second) - 45.0, Y);
        harness.settle();
        assert_eq!(harness.runtime.app().selected, vec![1]);
        assert_eq!(edges(&harness), resting, "收完和原来一样");
    }
}

/// 选着的底下那块：换了选着的，它从那边一路滑过来，不一下子换过去；停稳时正好垫满选着的那个。
#[test]
fn the_block_under_the_chosen_tab_slides_to_the_next_one() {
    // 名字是空白的：只看得见那一块。
    let mut harness = tabs(&[" ", "  ", "   "], false);
    harness.change(|app| app.current = Some(0));
    harness.settle();
    let block = harness.pixel(TAB as i32 / 2, 2);
    let left_edge =
        |harness: &Harness<Tabs>| (0..WIDTH as i32).find(|x| harness.pixel(*x, Y as i32) == block);
    let start = |index: i32| Some(index * (TAB + GAP) as i32);
    assert_eq!(left_edge(&harness), start(0));
    harness.change(|app| app.current = Some(2));
    let mut lefts = Vec::new();
    while harness.wants_frame() {
        harness.frame();
        lefts.push(left_edge(&harness));
    }
    assert!(
        lefts
            .iter()
            .any(|left| *left > start(0) && *left < start(2)),
        "{lefts:?}"
    );
    assert_eq!(left_edge(&harness), start(2));
}

/// 飞着的那个画在哪（窗口坐标）；没有拉出去的是 `None`。
fn flying(harness: &Harness<Tabs>) -> Option<Rect> {
    let tree = harness.tree();
    let found = tree.collect(|widget| widget.as_any().is::<PulledTab<Tabs>>());
    found.first().map(|id| tree.bounds(*id))
}

/// 每一帧飞着的那个画在哪，一直到停。
fn flight(harness: &mut Harness<Tabs>) -> Vec<Option<Rect>> {
    let mut path = Vec::new();
    while harness.wants_frame() {
        harness.frame();
        path.push(flying(harness));
    }
    path
}

/// 一路上哪一帧都没有一下子跳出去一大截。
fn assert_glides(path: &[Option<Rect>]) {
    let steps = path
        .windows(2)
        .filter_map(|pair| Some((pair[0]?, pair[1]?)));
    for (before, after) in steps {
        let jump = (after.x - before.x).abs().max((after.y - before.y).abs());
        assert!(jump <= 30, "{before:?} → {after:?}");
    }
}

/// 往下拉出去的离开原位跟着指针走；松手没地方收它，它飞回去，停稳时原位上又是它。
#[test]
fn a_pulled_tab_follows_the_pointer_and_flies_back_home() {
    let mut harness = tabs(&["一", "二"], true);
    let before = harness.pixel(100, Y as i32);
    let resting: Vec<_> = (0..200).map(|x| harness.pixel(x, Y as i32)).collect();
    press(&mut harness, 90.0, PointerButton::Primary);
    harness.settle();
    let away = |x, y| InputEvent::PointerMoved { x, y };
    harness.send(away(120.0, 70.0));
    harness.frame();
    let start = flying(&harness).expect("拉出去了");
    assert!(start.y < 20, "从原来的地方出发：{start:?}");
    assert_glides(&flight(&mut harness));
    let carried = flying(&harness).expect("还拉着");
    assert!(carried.contains(120.0, 70.0), "在指针底下：{carried:?}");
    assert_eq!(carried.y + carried.height / 2, 70);

    // 再挪，它一直贴着指针。
    harness.send(away(220.0, 75.0));
    harness.frame();
    assert_eq!(flying(&harness).map(|drawn| drawn.x), Some(carried.x + 100));

    harness.send(InputEvent::PointerReleased {
        x: 220.0,
        y: 75.0,
        button: PointerButton::Primary,
    });
    let path = flight(&mut harness);
    assert_glides(&path);
    let landed = path.iter().flatten().last().expect("飞了一会儿");
    assert!(
        (landed.x, landed.y) == (0, 0),
        "到了原位才换回来：{landed:?}"
    );
    assert_eq!(flying(&harness), None);
    harness.send(away(300.0, 90.0));
    harness.settle();
    let after: Vec<_> = (0..200).map(|x| harness.pixel(x, Y as i32)).collect();
    assert_eq!(harness.pixel(100, Y as i32), before);
    assert_eq!(after, resting, "和拉出去之前一样");
}

/// 拉出去又拉回这一排：滑回指针底下接着排顺序。
#[test]
fn a_tab_pulled_back_goes_on_reordering_from_where_it_was() {
    let mut harness = tabs(&["一", "二", "三"], false);
    press(&mut harness, left_half(0), PointerButton::Primary);
    harness.send(InputEvent::PointerMoved { x: 40.0, y: 70.0 });
    harness.settle();
    harness.send(InputEvent::PointerMoved {
        x: left_half(1) + 20.0,
        y: Y,
    });
    assert_glides(&flight(&mut harness));
    assert_eq!(flying(&harness), None, "回到了这一排里");
    release(&mut harness, left_half(1) + 20.0, PointerButton::Primary);
    assert_eq!(harness.runtime.app().moves, [(0, 1)]);
    assert_eq!(harness.runtime.app().names, ["二", "一", "三"]);
}

/// 松手有地方收它：不飞回来，就地淡掉，原位收拢时也不再露出来。
#[test]
fn a_tab_taken_elsewhere_fades_where_it_was_dropped() {
    let mut harness = tabs(&["一", "二", "三"], false);
    harness.change(|app| app.taken = true);
    harness.settle();
    press(&mut harness, left_half(0), PointerButton::Primary);
    harness.send(InputEvent::PointerMoved { x: 200.0, y: 70.0 });
    harness.settle();
    let carried = flying(&harness).expect("拉着");
    harness.send(InputEvent::PointerReleased {
        x: 200.0,
        y: 70.0,
        button: PointerButton::Primary,
    });
    let path = flight(&mut harness);
    assert!(path.iter().flatten().all(|drawn| *drawn == carried));
    assert_eq!(flying(&harness), None);
    assert_eq!(harness.runtime.app().names, ["二", "三"]);
}

/// 拖到一半按 Esc：还在这一排里的滑回原位，拉出去的飞回来；松手都不算。
#[test]
fn escape_puts_a_dragged_tab_back() {
    for (to, pulls) in [((left_half(2), Y), 0), ((200.0, 80.0), 2)] {
        let mut harness = tabs(&["一", "二", "三"], false);
        press(&mut harness, left_half(0), PointerButton::Primary);
        harness.send(InputEvent::PointerMoved { x: to.0, y: to.1 });
        harness.settle();
        harness.escape();
        assert_eq!(flying(&harness), None);
        for index in 0..3 {
            let left = harness.bounds_at(left_half(index), Y).x;
            assert_eq!(left, (index as f64 * (TAB + GAP)) as i32, "第 {index} 个");
        }
        release(&mut harness, to.0, PointerButton::Primary);
        let app = harness.runtime.app();
        assert!(app.moves.is_empty());
        assert_eq!(app.pulls.len(), pulls);
        assert!(app.pulls.last().is_none_or(|(_, last)| *last == Pull::Back));
    }
}
