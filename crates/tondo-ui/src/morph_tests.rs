//! 换了样子还是同一个东西（[`crate::morph`]）：列表换成网格时标了的那块从行里的样子一路变到格子里的
//! 样子，换回来再变回去；一直在的（滚动时跟着行走的、滚进来的）不飞。每一帧照样核对两条不变量（见
//! [`super::harness`]）。

use tondo::{Image, Rect};

use super::harness::Harness;
use crate::widgets::layout::Space;
use crate::{
    column, fill, grid, image, list, morph, row, space, swap, text, App, Element, WindowId,
};

const WIDTH: u32 = 360;
const HEIGHT: u32 = 300;
const COUNT: usize = 200;
/// 标了的那块在一行里、一格里多大。
const SMALL: i32 = 16;
const LARGE: i32 = 40;

struct Files {
    grid: bool,
}

impl App for Files {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let small = SMALL as f32;
        let large = LARGE as f32;
        match self.grid {
            true => grid(COUNT, (100.0, 80.0), move |_: &Files, index| {
                column![morph(index, space(large, large)), text("名字")].into()
            }),
            false => list(COUNT, 28.0, move |_: &Files, index| {
                row![morph(index, space(small, small)), text("名字")].into()
            }),
        }
        .into()
    }
}

/// 标了的那几块，按条目排第几（换走了、正淡掉的那一份不算）。
fn marked(harness: &Harness<Files>) -> Vec<Rect> {
    let tree = harness.tree();
    tree.collect(|widget| widget.as_any().is::<Space>())
        .into_iter()
        .filter(|id| !tree.is_inert(*id))
        .map(|id| tree.bounds(id))
        .collect()
}

/// 一帧帧画到停，每帧记下第二个条目标了的那块。
fn fly(harness: &mut Harness<Files>) -> Vec<Rect> {
    let mut seen = Vec::new();
    while harness.wants_frame() && seen.len() < 120 {
        harness.frame();
        seen.push(marked(harness)[1]);
    }
    assert!(!harness.wants_frame(), "{} 帧以后还在要帧", seen.len());
    seen
}

#[test]
fn a_marked_part_grows_and_shrinks_between_row_and_cell() {
    let mut harness = Harness::new(Files { grid: false }, WIDTH, HEIGHT);
    harness.settle();
    let in_row = marked(&harness)[1];
    assert_eq!((in_row.width, in_row.height), (SMALL, SMALL));
    harness.change(|app| app.grid = true);
    let seen = fly(&mut harness);
    let in_cell = *seen.last().expect("飞了几帧");
    assert_eq!((in_cell.width, in_cell.height), (LARGE, LARGE));
    assert!(seen[0].width < 24, "从行里那么小出发：{seen:?}");
    assert!(
        seen.iter().any(|rect| rect.width > 24 && rect.width < 36),
        "一路变大：{seen:?}"
    );
    let jump = |a: Rect, b: Rect| (a.x - b.x).abs().max((a.y - b.y).abs());
    assert!(
        jump(seen[0], in_row) < 20,
        "从原来的地方出发：{in_row:?} → {seen:?}"
    );
    assert!(
        seen.windows(2).all(|pair| jump(pair[0], pair[1]) < 30),
        "一路走过去，不跳：{seen:?}"
    );
    // 换回来：一路变回行里那么小。
    harness.change(|app| app.grid = false);
    let back = fly(&mut harness);
    assert!(
        back.iter().any(|rect| rect.width > 24 && rect.width < 36),
        "{back:?}"
    );
    assert_eq!(*back.last().expect("飞了几帧"), in_row);
}

#[test]
fn marked_parts_that_stay_or_scroll_in_do_not_fly() {
    let mut harness = Harness::new(Files { grid: false }, WIDTH, HEIGHT);
    harness.settle();
    for _ in 0..3 {
        harness.wheel(100.0, 100.0, 1.0);
        let mut frames = 0;
        while harness.wants_frame() && frames < 60 {
            harness.frame();
            frames += 1;
            for rect in marked(&harness) {
                assert_eq!((rect.width, rect.height), (SMALL, SMALL), "第 {frames} 帧");
            }
        }
    }
}

/// 一张图，`arrived` 以后才有。
struct Album {
    arrived: bool,
    picture: Image,
}

impl App for Album {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let content: Element<Self> = match self.arrived {
            true => {
                let picture = image(self.picture.clone()).width(fill()).height(fill());
                morph("图", picture).into()
            }
            false => space(fill(), fill()).into(),
        };
        swap(content.key(self.arrived)).flying().into()
    }
}

/// 淡入到一半，图换成更清楚的一张（缩略图读到了）：接着淡入，中间不空。
#[test]
fn a_picture_replaced_while_it_fades_in_stays_on_screen() {
    let square = |side: u32| {
        let pixels = [0, 0, 255, 255].repeat((side * side) as usize);
        Image::from_rgba(side, side, pixels).expect("每像素四个字节")
    };
    let album = Album {
        arrived: false,
        picture: square(16),
    };
    let mut harness = Harness::new(album, 100, 100);
    harness.settle();
    harness.change(|app| app.arrived = true);
    let mut blue = Vec::new();
    while harness.wants_frame() && blue.len() < 200 {
        harness.frame();
        blue.push(harness.pixel(50, 50)[2]);
        if blue.len() == 5 {
            harness.change(|app| app.picture = square(64));
        }
    }
    assert!(blue.is_sorted(), "一路变浓：{blue:?}");
    assert!(blue.iter().any(|blue| (80..220).contains(blue)), "{blue:?}");
    assert_eq!(blue.last(), Some(&255));
}
