//! 浮着的侧栏：横着滚的内容从它底下滑过去，糊开了透出来；没有内容在底下时就是它自己的底色。每一帧照样核对两条
//! 不变量（见 [`super::harness`]）：底下的内容滚、侧栏里悬停、滚动，只重画一块也和整窗重画一模一样。

use tondo::{Axis, Backdrop, InputEvent, ScrollDelta};

use super::harness::Harness;
use crate::{
    button, column, container, details, fill, list, scroll, space, split, strip, text, App, Button,
    Column, Corner, Element, Selection, Tone, Window, WindowId, MAIN_WINDOW,
};

const WIDTH: u32 = 500;
const HEIGHT: u32 = 300;
const SEAM: f32 = 140.0;
const MARGIN: f32 = 8.0;
const TOOLBAR: f32 = 40.0;
const ROW: f32 = 30.0;

#[derive(Clone, Copy, PartialEq)]
enum Files {
    Columns,
    Details,
}

struct Browser {
    files: Files,
    /// 侧栏四周空多少：0 是贴着边。
    margin: f32,
    pressed: Vec<&'static str>,
    chosen: Vec<(usize, Selection)>,
}

impl App for Browser {
    fn windows(&self) -> Vec<Window> {
        vec![Window::new(MAIN_WINDOW, "").backdrop(Backdrop::Blurred)]
    }

    fn view(&self, _window: WindowId) -> Element<Self> {
        let place = |label: &'static str| -> Element<Self> {
            button(label)
                .on_press(move |app: &mut Browser| app.pressed.push(label))
                .into()
        };
        let places = column![
            place("主目录"),
            place("文档"),
            place("下载"),
            space(10, 400),
        ]
        .width(fill());
        let rail = container(scroll(places))
            .padding(10.0)
            .width(fill())
            .height(fill());
        let files: Element<Self> = match self.files {
            Files::Columns => strip((0..4).map(files_in).collect(), 2, vec![0.5; 4])
                .slides_under(SEAM)
                .into(),
            Files::Details => details(
                40,
                ROW,
                vec![
                    Column::new("名称", 300.0),
                    Column::new("大小", 150.0),
                    Column::new("修改时间", 150.0),
                ],
                |_, row, column| text(format!("第 {row} 行第 {column} 列")).into(),
            )
            .striped()
            .slides_under(SEAM)
            .into(),
        };
        let sheet = container(column![container(text("工具栏")).height(TOOLBAR), files])
            .background(Tone::Sheet)
            .width(fill())
            .height(fill());
        split(Axis::Horizontal, Element::from(rail), Element::from(sheet))
            .at(SEAM - 2.0 * MARGIN)
            .floating(self.margin, Corner::Popover)
            .on_resize(|_: &mut Browser, _| {})
            .into()
    }
}

/// 第 `column` 栏：几十个条目，选着一个。
fn files_in(column: usize) -> Element<Browser> {
    list(40, ROW, move |_, row| {
        text(format!("第 {column} 栏的文件 {row}")).into()
    })
    .striped()
    .selection(Selection::only(1))
    .on_select(move |app: &mut Browser, selection| app.chosen.push((column, selection.clone())))
    .into()
}

fn browser(files: Files) -> Harness<Browser> {
    let app = Browser {
        files,
        margin: MARGIN,
        pressed: Vec::new(),
        chosen: Vec::new(),
    };
    let mut harness = Harness::new(app, WIDTH, HEIGHT);
    harness.settle();
    harness
}

fn wheel(harness: &mut Harness<Browser>, (x, y): (f64, f64), axis: Axis, distance: f64) {
    harness.send(InputEvent::PointerMoved { x, y });
    harness.send(InputEvent::Scroll {
        x,
        y,
        axis,
        delta: ScrollDelta::Steps(distance),
    });
    harness.settle();
}

/// 面板里没有侧栏的项的那一竖条，从上到下。
fn through_the_glass(harness: &Harness<Browser>) -> Vec<[u8; 4]> {
    (60..260).map(|y| harness.pixel(122, y)).collect()
}

fn whole(harness: &Harness<Browser>) -> Vec<[u8; 4]> {
    (0..HEIGHT as i32)
        .flat_map(|y| (0..WIDTH as i32).map(move |x| (x, y)))
        .map(|(x, y)| harness.pixel(x, y))
        .collect()
}

#[test]
fn files_slide_under_the_floating_rail_and_show_through_it_until_they_slide_back() {
    for files in [Files::Columns, Files::Details] {
        let mut harness = browser(files);
        let resting = whole(&harness);
        let clear = through_the_glass(&harness);
        assert!(
            clear.iter().all(|pixel| *pixel == clear[0]),
            "没有内容在底下：一整块底色"
        );
        wheel(&mut harness, (300.0, 150.0), Axis::Horizontal, 3.0);
        let glass = through_the_glass(&harness);
        assert!(glass != clear, "滑过去的透得出来");
        // 糊开了的：上下挨着的像素没有字的那种硬边。
        let step = |pair: &[[u8; 4]]| pair[0][1].abs_diff(pair[1][1]);
        assert!(glass.windows(2).map(step).max() <= Some(6), "{glass:?}");
        // 四周空着的那一圈也糊开，不剩下清清楚楚的碎块。
        let left: Vec<_> = (60..260).map(|y| harness.pixel(3, y)).collect();
        assert!(left.iter().any(|pixel| *pixel != left[0]), "那里也透得出来");
        assert!(left.windows(2).map(step).max() <= Some(6), "{left:?}");
        wheel(&mut harness, (300.0, 150.0), Axis::Horizontal, -30.0);
        harness.send(InputEvent::PointerLeft);
        harness.settle();
        assert!(whole(&harness) == resting, "滑回来和原来一样");
    }
}

/// 面板四周空着的那一圈不归面板：滑过去的内容在那里照样看得清、点得到。盖在面板底下的点不到，点的是面板。
#[test]
fn the_gap_around_the_floating_rail_reaches_the_files_and_the_rail_itself_does_not() {
    let mut harness = browser(Files::Columns);
    wheel(&mut harness, (300.0, 150.0), Axis::Horizontal, 2.0);
    let gap = f64::from(SEAM - MARGIN + 1.0);
    harness.click(gap, 150.0);
    harness.settle();
    let chosen = harness.runtime.app().chosen.len();
    assert!(chosen > 0, "点到了滑过去的那一栏");
    let places = harness.runtime.bounds_of::<Button<Browser>>(MAIN_WINDOW);
    let (x, y) = (places[1].x + 10, places[1].y + 10);
    harness.click(f64::from(x), f64::from(y));
    harness.settle();
    let app = harness.runtime.app();
    assert_eq!(app.pressed, ["文档"]);
    assert_eq!(app.chosen.len(), chosen, "没落到底下的文件上");
}

/// 底下的没变，侧栏里换着悬停只重画悬停底走过的那几块，不把整块玻璃重新糊一遍。
#[test]
fn hovering_on_the_glass_repaints_only_what_is_hovered() {
    let mut harness = browser(Files::Columns);
    wheel(&mut harness, (300.0, 150.0), Axis::Horizontal, 2.0);
    let places = harness.runtime.bounds_of::<Button<Browser>>(MAIN_WINDOW);
    let enter = |harness: &mut Harness<Browser>, place: tondo::Rect| {
        harness.send(InputEvent::PointerMoved {
            x: f64::from(place.x + 5),
            y: f64::from(place.y + 5),
        });
    };
    enter(&mut harness, places[0]);
    harness.settle();
    enter(&mut harness, places[1]);
    while harness.wants_frame() {
        harness.frame();
        let height = harness.repainted().bounds().height;
        assert!(
            height < places[1].bottom() - places[0].y + 20,
            "重画了 {height} 高"
        );
    }
}

/// 内容在底下时，侧栏里悬停、滚动，底下的那一栏上下滚，都只重画该画的，和整窗重画一样（[`Harness::frame`]
/// 每一帧都核对）。
#[test]
fn scrolling_and_hovering_keep_the_glass_in_step_with_the_files_below() {
    for mut harness in [Files::Columns, Files::Details]
        .into_iter()
        .flat_map(|files| [browser(files), browser(files).taking_turns()])
    {
        wheel(&mut harness, (300.0, 150.0), Axis::Horizontal, 1.5);
        let places = harness.runtime.bounds_of::<Button<Browser>>(MAIN_WINDOW);
        for place in places {
            harness.send(InputEvent::PointerMoved {
                x: f64::from(place.x + 5),
                y: f64::from(place.y + 5),
            });
            harness.settle();
        }
        let before = through_the_glass(&harness);
        wheel(
            &mut harness,
            (f64::from(SEAM) + 10.0, 150.0),
            Axis::Vertical,
            2.0,
        );
        assert!(through_the_glass(&harness) != before, "底下跟着滚了");
        wheel(&mut harness, (60.0, 150.0), Axis::Vertical, 2.0);
    }
}

/// 换成贴着边的样子、再换回来：一路收回去、浮起来，不跳。侧栏里的项上下一点不动，底下的内容一帧比一帧淡，贴着边以后
/// 一点不透；换回来和原来一模一样。
#[test]
fn the_rail_settles_against_the_edge_and_lifts_off_again_without_a_jump() {
    let mut harness = browser(Files::Columns);
    wheel(&mut harness, (300.0, 150.0), Axis::Horizontal, 2.0);
    harness.send(InputEvent::PointerLeft);
    harness.settle();
    let floating = whole(&harness);
    let place =
        |harness: &Harness<Browser>| harness.runtime.bounds_of::<Button<Browser>>(MAIN_WINDOW)[0];
    let shows = |harness: &Harness<Browser>| {
        let greens: Vec<u8> = through_the_glass(harness).iter().map(|p| p[1]).collect();
        let (least, most) = (greens.iter().min(), greens.iter().max());
        most.zip(least).map_or(0, |(most, least)| most - least)
    };
    let (start, shown) = (place(&harness), shows(&harness));
    let mut seen = vec![(start.x, shown)];
    harness.change(|app| app.margin = 0.0);
    while harness.wants_frame() {
        harness.frame();
        assert_eq!(place(&harness).y, start.y);
        seen.push((place(&harness).x, shows(&harness)));
    }
    assert_eq!(seen.last(), Some(&(start.x - MARGIN as i32, 0)));
    // 糊开的颜色取整会差一。
    let smooth = |pair: &[(i32, u8)]| {
        let (before, after) = (pair[0], pair[1]);
        after.0 <= before.0 && after.1 <= before.1 + 1 && before.1 <= after.1 + shown / 2
    };
    assert!(seen.windows(2).all(smooth), "{seen:?}");
    harness.change(|app| app.margin = MARGIN);
    harness.settle();
    assert!(whole(&harness) == floating, "换回来和原来一样");
}

/// 侧栏里滚动的那一块一直铺到面板的边：设置窗口的分类栏就是这样。
struct Places;

impl App for Places {
    fn windows(&self) -> Vec<Window> {
        vec![Window::new(MAIN_WINDOW, "").backdrop(Backdrop::Blurred)]
    }

    fn view(&self, _window: WindowId) -> Element<Self> {
        let places = (0..12).map(|_| button("位置").on_press(|_: &mut Places| ()).into());
        let rail = scroll(column(places.collect()).padding(20.0).width(fill())).height(fill());
        let sheet = container(space(10, 10))
            .background(Tone::Sheet)
            .width(fill())
            .height(fill());
        split(Axis::Horizontal, Element::from(rail), Element::from(sheet))
            .at(SEAM - 2.0 * MARGIN)
            .floating(MARGIN, Corner::Popover)
            .into()
    }
}

/// 滚动的那一块铺到面板的边，也不把圆角盖方：停着、滚着、悬停时四个角外面都露着纸。
#[test]
fn a_scroll_area_reaching_the_edge_leaves_the_corners_of_the_rail_round() {
    let mut harness = Harness::new(Places, WIDTH, HEIGHT);
    harness.settle();
    let round = |harness: &Harness<Places>| {
        let (left, right) = (MARGIN as i32, (SEAM - MARGIN) as i32 - 1);
        let (top, bottom) = (MARGIN as i32, HEIGHT as i32 - MARGIN as i32 - 1);
        let paper = harness.pixel(2, HEIGHT as i32 / 2);
        for (x, y) in [(left, top), (right, top), (left, bottom), (right, bottom)] {
            assert_eq!(harness.pixel(x, y), paper, "({x}, {y})");
        }
        assert!(harness.pixel(left, HEIGHT as i32 / 2) != paper);
    };
    round(&harness);
    for steps in [1.0, 0.5, 30.0, -2.0] {
        harness.wheel(60.0, 150.0, steps);
        while harness.wants_frame() {
            harness.frame();
            round(&harness);
        }
    }
    harness.send(InputEvent::PointerMoved {
        x: f64::from(MARGIN) + 3.0,
        y: f64::from(HEIGHT) - f64::from(MARGIN) - 3.0,
    });
    harness.settle();
    round(&harness);
}

/// 侧栏里的悬停底只有一层，底下有没有内容滑过来都一样深。
#[test]
fn hovering_in_the_rail_is_as_strong_with_files_below_as_without() {
    let hovered = |slid: f64| {
        let mut harness = browser(Files::Columns);
        wheel(&mut harness, (300.0, 150.0), Axis::Horizontal, slid);
        harness.send(InputEvent::PointerLeft);
        harness.settle();
        let place = harness.runtime.bounds_of::<Button<Browser>>(MAIN_WINDOW)[2];
        // 悬停底包着按钮，比它宽出一圈：按钮外面、侧栏里面的那一点。
        let (x, y) = (place.right() + 5, place.y + place.height / 2);
        let before = harness.pixel(x, y)[1];
        harness.send(InputEvent::PointerMoved {
            x: f64::from(place.x + 10),
            y: f64::from(y),
        });
        harness.settle();
        i32::from(harness.pixel(x, y)[1]) - i32::from(before)
    };
    let (clear, glass) = (hovered(0.0), hovered(2.0));
    assert!(clear != 0 && (clear - glass).abs() <= 1, "{clear} {glass}");
}
