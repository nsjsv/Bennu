//! 文件区换一种看法（详细列表、网格、分栏）：列头从顶上滑下来、滑回去；两边都有的从旧的那里飞到新的那里，只画一份；
//! 换走的停在原样淡掉。每一帧照样核对两条不变量（见 [`super::harness`]）。

use tondo::Rect;

use super::harness::Harness;
use crate::widgets::layout::{ContainerWidget, Space};
use crate::widgets::list::glow::Glow;
use crate::widgets::list::header::Header;
use crate::widgets::list::outline::Chevron;
use crate::{
    column, container, details, fill, filmstrip, grid, list, morph, row, space, swap, text, App,
    Column, Element, Selection, Tone, WindowId, MAIN_WINDOW,
};

const HEADER: i32 = 32;

#[derive(Clone, Copy, Debug, PartialEq)]
enum View {
    Table,
    Grid,
    /// 放大了的网格。
    LargeGrid,
    Columns,
    /// 前两个在左边一栏，别的在右边一栏。
    Halves,
    /// 横着排在最底下的一条。
    Strip,
}

struct Files {
    view: View,
}

/// 第 `index` 个条目的图标，`side` 见方。
fn icon(index: usize, side: f32) -> Element<Files> {
    let square = container(space(side, side)).background(Tone::Accent);
    morph(index, square).into()
}

impl App for Files {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let content: Element<Self> = match self.view {
            View::Table => {
                let columns = vec![Column::new("名称", 200.0), Column::new("大小", 80.0)];
                details(40, 28.0, columns, |_, index, column| match column {
                    0 => icon(index, 16.0),
                    _ => morph((index, "大小"), text("4 KB")).into(),
                })
                .striped()
                .selection(Selection::only(1))
                .into()
            }
            View::Grid => grid(40, (100.0, 80.0), |_, index| icon(index, 40.0)).into(),
            View::LargeGrid => grid(40, (140.0, 110.0), |_, index| icon(index, 70.0)).into(),
            View::Columns => {
                let first = list(40, 24.0, |files: &Files, index| {
                    assert_eq!(files.view, View::Columns, "换走的不再照应用状态生成");
                    icon(index, 14.0)
                });
                let second = list(40, 24.0, |_, index| icon(100 + index, 14.0));
                row![first.striped().selection(Selection::only(1)), second].into()
            }
            View::Halves => {
                let left = list(2, 24.0, |_, index| icon(index, 14.0));
                let right = list(38, 24.0, |_, index| icon(2 + index, 14.0));
                row![left, right].into()
            }
            View::Strip => {
                let strip = filmstrip(40, (60.0, 60.0), |_, index| icon(index, 40.0));
                column![container(text("")).height(fill()), strip].into()
            }
        };
        let widget = match self.view {
            View::Table | View::Grid | View::LargeGrid => "一个列表",
            View::Columns | View::Halves => "两栏",
            View::Strip => "一条",
        };
        swap(content.key(widget)).flying().into()
    }
}

fn files(view: View) -> Harness<Files> {
    let mut harness = Harness::new(Files { view }, 360, 300);
    harness.settle();
    harness
}

/// 换成 `view`，一帧帧画到停，每帧交给 `look` 看。
fn change<T>(
    harness: &mut Harness<Files>,
    view: View,
    look: impl Fn(&Harness<Files>) -> T,
) -> Vec<T> {
    harness.change(|app| app.view = view);
    let mut seen = Vec::new();
    while harness.wants_frame() && seen.len() < 120 {
        harness.frame();
        seen.push(look(harness));
    }
    assert!(!harness.wants_frame(), "{} 帧以后还在要帧", seen.len());
    seen
}

/// 列头露出来了多少。
fn header_bottom(harness: &Harness<Files>) -> Option<i32> {
    let headers = harness.runtime.bounds_of::<Header<Files>>(MAIN_WINDOW);
    headers.first().map(Rect::bottom)
}

#[test]
fn the_header_slides_down_from_the_top_and_back_up() {
    for other in [View::Grid, View::Columns] {
        let mut harness = files(other);
        let down = change(&mut harness, View::Table, header_bottom);
        let down: Vec<i32> = down.into_iter().map(|at| at.expect("列头在")).collect();
        assert!(down[0] < HEADER / 4, "从顶上出来：{down:?}");
        assert!(down.is_sorted(), "一路往下：{down:?}");
        assert_eq!(down.last(), Some(&HEADER));
    }
    let mut harness = files(View::Table);
    let up = change(&mut harness, View::Grid, header_bottom);
    let gone = up.iter().position(Option::is_none).expect("收完拿掉");
    let up: Vec<i32> = up[..gone].iter().flatten().copied().collect();
    assert!(up.len() > 5 && up[0] > HEADER * 3 / 4, "{up:?}");
    assert!(up.is_sorted_by(|a, b| a >= b), "一路往上：{up:?}");
}

/// 放大缩小时图标还是那一个，自己从原来那么大一路变过来。
#[test]
fn icons_grow_and_shrink_in_step_when_the_grid_zooms() {
    let first_icon = |harness: &Harness<Files>| {
        let icons = harness.runtime.bounds_of::<ContainerWidget>(MAIN_WINDOW);
        icons.iter().map(|at| at.width).max().expect("画着图标")
    };
    let mut harness = files(View::Grid);
    let growing = change(&mut harness, View::LargeGrid, first_icon);
    assert!(
        growing[0] < 50 && growing.is_sorted(),
        "一路变大：{growing:?}"
    );
    assert_eq!(growing.last(), Some(&70));
    let shrinking = change(&mut harness, View::Grid, first_icon);
    assert!(shrinking[0] > 60, "一路变小：{shrinking:?}");
    assert_eq!(shrinking.last(), Some(&40));
}

/// 收到一半又换回来，从半路接着出来，不从头再来。
#[test]
fn a_header_sent_back_halfway_comes_down_again_from_there() {
    let mut harness = files(View::Table);
    harness.change(|app| app.view = View::Grid);
    for _ in 0..8 {
        harness.frame();
    }
    let halfway = header_bottom(&harness).expect("还在收");
    assert!(halfway > 0 && halfway < HEADER, "{halfway}");
    let down = change(&mut harness, View::Table, header_bottom);
    let first = down[0].expect("列头在");
    assert!((first - halfway).abs() < HEADER / 4, "{halfway} → {down:?}");
}

/// 分栏换成列表：第二个条目的图标从栏里那一行飞到列表那一行；飞着的时候栏里那一份不画，只有栏里才有的照画着
/// 淡掉；它在栏里选中着，旧的选中底也不盖住它。
#[test]
fn what_both_views_have_flies_across_and_is_drawn_once() {
    let mut harness = files(View::Columns);
    let icons = |harness: &Harness<Files>| harness.runtime.bounds_of::<Space>(MAIN_WINDOW);
    let was = icons(&harness)[1];
    let accent = harness.pixel(was.x + was.width / 2, was.y + was.height / 2);
    let mut flown = Vec::new();
    harness.change(|app| app.view = View::Table);
    for frame in 0..40 {
        if !harness.wants_frame() {
            break;
        }
        harness.frame();
        let icon = icons(&harness)[1];
        let (x, y) = (icon.x + icon.width / 2, icon.y + icon.height / 2);
        assert_eq!(harness.pixel(x, y), accent, "第 {frame} 帧里没画出来");
        flown.push(icon);
        if frame == 0 {
            let opacities = harness.runtime.opacities_of::<ContainerWidget>(MAIN_WINDOW);
            let hidden = opacities.iter().filter(|opacity| **opacity == 0.0).count();
            // 每行一个「大小」，再加列头的两个标题。
            let rows = harness.runtime.bounds_of::<crate::Text>(MAIN_WINDOW).len() - 2;
            assert_eq!(hidden, rows, "栏里的那一份藏起来，第二栏的照画");
        }
    }
    harness.settle();
    let now = icons(&harness)[1];
    let far = |a: Rect, b: Rect| (a.x - b.x).abs().max((a.y - b.y).abs());
    assert!(far(flown[0], was) <= 4, "{was:?} → {flown:?}");
    assert!(
        flown.windows(2).all(|pair| far(pair[0], pair[1]) < 12),
        "{flown:?}"
    );
    assert_eq!(flown.last(), Some(&now));
    assert_eq!(
        harness
            .runtime
            .bounds_of::<Header<Files>>(MAIN_WINDOW)
            .len(),
        1
    );
}

/// 列表换成分栏：飞到右边那一栏的从左边出发，路上经过左边那一栏也一直看得见，只画一份；到了以后归自己那一栏裁。
#[test]
fn what_flies_in_from_another_lane_is_seen_all_the_way() {
    let mut harness = files(View::Table);
    let icon = |harness: &Harness<Files>| harness.runtime.bounds_of::<Space>(MAIN_WINDOW)[2];
    let was = icon(&harness);
    let center = |at: Rect| (at.x + at.width / 2, at.y + at.height / 2);
    let accent = harness.pixel(center(was).0, center(was).1);
    let path = change(&mut harness, View::Halves, |harness| {
        let at = icon(harness);
        let (x, y) = center(at);
        assert_eq!(harness.pixel(x, y), accent, "飞到 {at:?} 时没画出来");
        at
    });
    let halves = harness.runtime.bounds_of::<crate::List<Files>>(MAIN_WINDOW);
    let lands_in = halves[1];
    assert!((path[0].x - was.x).abs() < 20, "{was:?} → {path:?}");
    assert!(
        path.iter().filter(|at| at.right() < lands_in.x).count() > 3,
        "从左边那一栏里过来：{path:?}，那一栏 {lands_in:?}"
    );
    assert!(lands_in.contains_rect(*path.last().expect("飞了几帧")));
}

/// 网格换成底下一条、换回来：一路都看得见，没有被那一条的边裁掉。
#[test]
fn what_flies_into_a_strip_and_out_again_is_seen_all_the_way() {
    let icon = |harness: &Harness<Files>| harness.runtime.bounds_of::<Space>(MAIN_WINDOW)[2];
    let center = |at: Rect| (at.x + at.width / 2, at.y + at.height / 2);
    let mut harness = files(View::Grid);
    let accent = {
        let (x, y) = center(icon(&harness));
        harness.pixel(x, y)
    };
    for view in [View::Strip, View::Grid] {
        let was = icon(&harness);
        let path = change(&mut harness, view, |harness| {
            let at = icon(harness);
            let (x, y) = center(at);
            assert_eq!(harness.pixel(x, y), accent, "飞到 {at:?} 时没画出来");
            at
        });
        let landed = *path.last().expect("飞了几帧");
        assert!((path[0].y - was.y).abs() < 40, "{was:?} → {path:?}");
        assert!((landed.y - was.y).abs() > 100, "{was:?} → {landed:?}");
    }
}

/// 只有新看法才有的（大小那一列）等飞的走过一半再淡入，不一下子冒出来。
#[test]
fn what_only_the_new_view_has_fades_in() {
    let mut harness = files(View::Grid);
    let sizes = |harness: &Harness<Files>| {
        let texts = harness.runtime.opacities_of::<crate::Text>(MAIN_WINDOW);
        // 前面是行里的，最后两个是列头。
        texts[0]
    };
    let seen = change(&mut harness, View::Table, sizes);
    assert_eq!(seen[0], 0.0, "{seen:?}");
    assert!(seen.is_sorted(), "{seen:?}");
    assert!(seen.iter().any(|opacity| (0.2..0.8).contains(opacity)));
    assert_eq!(seen.last(), Some(&1.0));
}

/// 行换成格子：行里才有的大小留在原地淡掉，不跟着格子跑。
#[test]
fn what_the_new_view_lacks_fades_where_it_was() {
    let mut harness = files(View::Table);
    let was = harness.runtime.bounds_of::<crate::Text>(MAIN_WINDOW)[1];
    let left = |harness: &Harness<Files>| {
        let texts = harness.runtime.bounds_of::<crate::Text>(MAIN_WINDOW);
        texts.contains(&was)
    };
    let seen = change(&mut harness, View::Grid, left);
    let gone = seen.iter().position(|there| !there).expect("淡完拿掉");
    assert!(
        gone > 2 && seen[gone..].iter().all(|there| !there),
        "{seen:?}"
    );
}

/// 图标下面是名字的网格，换成一行一个的栏。
struct Named {
    in_lane: bool,
}

const NAME: f32 = 90.0;

impl App for Named {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let icon = |index: usize, side: f32| {
            morph(index, container(space(side, side)).background(Tone::Accent))
        };
        let name = |index: usize| {
            let block = container(space(NAME, 14.0)).background(Tone::Danger);
            morph((index, "名字"), block).keep_size()
        };
        let content: Element<Self> = match self.in_lane {
            true => {
                let lane = list(6, 24.0, move |_: &Named, index| {
                    row![icon(index, 14.0), name(index)].into()
                });
                row![lane, space(200.0, 10.0)].into()
            }
            false => grid(6, (110.0, 80.0), move |_: &Named, index| {
                crate::column![icon(index, 40.0), name(index)].into()
            })
            .into(),
        };
        swap(content.key(self.in_lane)).flying().into()
    }
}

/// 一排收成一列，路上后一个的图标从前一个的名字上过：名字一直在上面，看得全。
#[test]
fn icons_passing_by_never_cover_a_name() {
    let mut harness = Harness::new(Named { in_lane: false }, 360, 300);
    harness.settle();
    let blocks = |harness: &Harness<Named>| -> (Vec<Rect>, Vec<Rect>) {
        let all = harness.runtime.bounds_of::<Space>(MAIN_WINDOW);
        let shown = all
            .into_iter()
            .filter(|at| at.height > 10 && at.width < 200);
        shown.partition(|at| at.width == NAME as i32)
    };
    let (names, _) = blocks(&harness);
    let red = harness.pixel(names[0].x + 2, names[0].y + 2);
    harness.change(|app| app.in_lane = true);
    let mut crossed = 0;
    while harness.wants_frame() {
        harness.frame();
        let (names, icons) = blocks(&harness);
        for name in &names[..5] {
            for over in icons.iter().map(|icon| icon.intersect(*name)) {
                if !over.is_empty() {
                    crossed += 1;
                    let at = (over.x + over.width / 2, over.y + over.height / 2);
                    assert_eq!(harness.pixel(at.0, at.1), red, "{at:?} 被图标盖住了");
                }
            }
        }
    }
    assert!(crossed > 10, "路上真有叠着的：{crossed}");
}

struct Tree {
    tall: bool,
}

impl App for Tree {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let height = if self.tall { 40.0 } else { 20.0 };
        let mark = |index: usize| morph(index, container(space(10, 10)).background(Tone::Accent));
        let rows = list(30, height, move |_, index| mark(index).into()).outline(
            |_, _| crate::Branch {
                depth: 0,
                fold: crate::Fold::Closed,
            },
            |_, _| {},
        );
        let rows = rows
            .selection(Selection::only(5))
            .arrows_fly_as(|_, index| crate::morph_tag((index, "箭头")));
        rows.width(fill()).height(fill()).into()
    }
}

/// 放大缩小时图标、展开的箭头和选中那一块一起走，一路对得齐。
#[test]
fn fold_arrows_stay_beside_their_row_while_the_list_zooms() {
    let mut harness = Harness::new(Tree { tall: false }, 360, 300);
    harness.settle();
    harness.change(|app| app.tall = true);
    let mut apart = Vec::new();
    while harness.wants_frame() {
        harness.frame();
        let middle = |at: &Rect| at.y + at.height / 2;
        let icons = harness.runtime.bounds_of::<ContainerWidget>(MAIN_WINDOW);
        let arrows = harness.runtime.bounds_of::<Chevron<Tree>>(MAIN_WINDOW);
        let chosen = harness.runtime.bounds_of::<Glow>(MAIN_WINDOW)[0];
        let pairs = icons.iter().zip(&arrows).take(6);
        let arrows = pairs.map(|(icon, arrow)| middle(icon) - middle(arrow));
        // 放大以后上面几行滚出去了：选中的那一行不再是第六个。
        let from_chosen = icons.iter().map(|icon| middle(icon) - middle(&chosen));
        let chosen = from_chosen
            .min_by_key(|apart| apart.abs())
            .expect("画着几行");
        apart.push(arrows.chain([chosen]).collect::<Vec<_>>());
    }
    let most = apart.iter().flatten().map(|apart| apart.abs()).max();
    assert!(most <= Some(1), "{apart:?}");
}
