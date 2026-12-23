//! 文件区换一种看法（详细列表、网格、分栏）：列头从顶上滑下来、滑回去；两边都有的从旧的那里飞到新的那里，只画一份；
//! 换走的停在原样淡掉。每一帧照样核对两条不变量（见 [`super::harness`]）。

use tondo::Rect;

use super::harness::Harness;
use crate::widgets::layout::Space;
use crate::widgets::list::header::Header;
use crate::{
    container, details, grid, list, morph, row, space, swap, text, App, Column, Element, Morph,
    Selection, Tone, WindowId, MAIN_WINDOW,
};

const HEADER: i32 = 32;

#[derive(Clone, Copy, Debug, PartialEq)]
enum View {
    Table,
    Grid,
    Columns,
    /// 前两个在左边一栏，别的在右边一栏。
    Halves,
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
        };
        swap(content.key(matches!(self.view, View::Columns | View::Halves)))
            .flying()
            .into()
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
            let opacities = harness.runtime.opacities_of::<Morph<Files>>(MAIN_WINDOW);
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

/// 列表换成分栏：飞到右边那一栏的从左边出发，那里归左边那一栏，右边的画不过去；旧的那一份就留在原处淡掉，不一下子没了。
#[test]
fn what_starts_out_of_sight_stays_behind_and_fades() {
    let mut harness = files(View::Table);
    let was = harness.runtime.bounds_of::<Space>(MAIN_WINDOW)[2];
    let center = (was.x + was.width / 2, was.y + was.height / 2);
    let there = harness.pixel(center.0, center.1);
    harness.change(|app| app.view = View::Halves);
    harness.frame();
    let fading = harness.pixel(center.0, center.1);
    harness.settle();
    let gone = harness.pixel(center.0, center.1);
    let off = |a: [u8; 4], b: [u8; 4]| -> i32 {
        (0..3)
            .map(|at| (i32::from(a[at]) - i32::from(b[at])).abs())
            .sum()
    };
    assert!(off(there, gone) > 60, "{there:?} {gone:?}");
    assert!(
        off(fading, gone) > off(there, gone) / 2,
        "{there:?} → {fading:?} → {gone:?}"
    );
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
