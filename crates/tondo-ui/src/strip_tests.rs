//! 一排栏：一页均分、照几成排宽，要看得见的栏滑过去（第一次直接跳过去）、滚得最少，拖线报几成、松开报一次，
//! 横着滚。每一帧照样核对两条不变量（见 [`super::harness`]）。

use tondo::{InputEvent, PointerButton, ScrollDelta};

use super::harness::Harness;
use crate::{button, strip, text, App, Element, Text, WindowId, MAIN_WINDOW};

const WIDTH: u32 = 300;
const HEIGHT: u32 = 200;

struct Shelf {
    shares: Vec<f32>,
    page: usize,
    reveal: std::ops::Range<usize>,
    resizing: Vec<(usize, f32)>,
    resized: Vec<(usize, f32)>,
}

impl App for Shelf {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let columns = (0..self.shares.len())
            .map(|column| text(format!("栏 {column}")).into())
            .collect();
        strip(columns, self.page, self.shares.clone())
            .reveal(self.reveal.clone())
            .on_resize(|app: &mut Shelf, column, share| {
                app.shares[column] = share;
                app.resizing.push((column, share));
            })
            .on_resized(|app: &mut Shelf, column, share| app.resized.push((column, share)))
            .into()
    }
}

fn shelf(count: usize, page: usize, reveal: std::ops::Range<usize>) -> Harness<Shelf> {
    let mut harness = Harness::new(
        Shelf {
            shares: vec![1.0 / page as f32; count],
            page,
            reveal,
            resizing: Vec::new(),
            resized: Vec::new(),
        },
        WIDTH,
        HEIGHT,
    );
    harness.settle();
    harness
}

/// 各栏（左边，宽）。
fn columns(harness: &Harness<Shelf>) -> Vec<(i32, i32)> {
    harness
        .runtime
        .bounds_of::<Text>(MAIN_WINDOW)
        .iter()
        .map(|bounds| (bounds.x, bounds.width))
        .collect()
}

#[test]
fn a_page_is_split_evenly_with_a_line_between_columns_and_nothing_to_scroll() {
    let mut harness = shelf(3, 3, 0..1);
    assert_eq!(columns(&harness), [(0, 99), (100, 100), (201, 99)]);
    harness.send(InputEvent::Scroll {
        x: 150.0,
        y: 100.0,
        axis: tondo::Axis::Horizontal,
        delta: ScrollDelta::Steps(3.0),
    });
    harness.settle();
    assert_eq!(columns(&harness)[0].0, 0, "一页正好放下，不滚");
}

#[test]
fn the_revealed_column_comes_into_view_with_the_least_scroll() {
    // 一开始就要看第 5 栏：直接跳过去，不滑。
    let mut harness = Harness::new(
        Shelf {
            shares: vec![1.0 / 3.0; 5],
            page: 3,
            reveal: 4..5,
            resizing: Vec::new(),
            resized: Vec::new(),
        },
        WIDTH,
        HEIGHT,
    );
    harness.frame();
    let last = columns(&harness)[4];
    assert_eq!(last.0 + last.1, WIDTH as i32, "最后一栏贴着右边");
    harness.settle();
    assert_eq!(
        columns(&harness)[4],
        last,
        "第一次直接跳过去，不是滑过去的半路"
    );
    // 要看第 2 栏：滑到它贴着左边。
    harness.change(|app| app.reveal = 1..2);
    harness.settle();
    assert_eq!(columns(&harness)[1].0, 0);
    // 第 2、3 栏已经都看得见：不动。
    harness.change(|app| app.reveal = 1..3);
    harness.settle();
    assert_eq!(columns(&harness)[1].0, 0);
}

#[test]
fn dragging_a_line_reports_shares_and_the_last_one_once_on_release() {
    let mut harness = shelf(3, 3, 0..1);
    let line = 99.5;
    harness.send(InputEvent::PointerMoved { x: line, y: 50.0 });
    harness.send(InputEvent::PointerPressed {
        x: line,
        y: 50.0,
        button: PointerButton::Primary,
    });
    for x in [110.0, 130.0] {
        harness.send(InputEvent::PointerMoved {
            x: line + x - 99.5,
            y: 50.0,
        });
        harness.settle();
    }
    harness.send(InputEvent::PointerReleased {
        x: 130.0,
        y: 50.0,
        button: PointerButton::Primary,
    });
    harness.settle();
    let app = harness.runtime.app();
    assert_eq!(app.resizing.len(), 2);
    let [(column, share)] = app.resized[..] else {
        panic!("松开报一次：{:?}", app.resized);
    };
    assert_eq!(column, 0);
    assert!((share * 298.0 - 129.5).abs() < 1.0, "拖宽了 30：{share}");
    assert_eq!(columns(&harness)[0].1, 130, "第一栏跟着变宽（99 + 30.5）");
    assert!(
        columns(&harness)[2].0 + columns(&harness)[2].1 > WIDTH as i32,
        "放不下了，能横着滚"
    );
}

/// 栏没放满一页：右边剩下的那块也是应用的，点得着；最后一栏右边那条线还是拖得着。
#[test]
fn the_space_left_of_a_page_belongs_to_the_app() {
    #[derive(Default)]
    struct Half {
        pressed: usize,
        dragged: usize,
    }
    impl App for Half {
        fn view(&self, _window: WindowId) -> Element<Self> {
            strip(vec![text("栏").into()], 3, vec![1.0 / 3.0])
                .rest(
                    button("")
                        .width(crate::fill())
                        .on_press(|app: &mut Half| app.pressed += 1),
                )
                .on_resize(|app: &mut Half, _, _| app.dragged += 1)
                .into()
        }
    }
    let mut harness = Harness::new(Half::default(), WIDTH, HEIGHT);
    harness.settle();
    harness.click(200.0, 10.0);
    harness.settle();
    let line = 99.5;
    harness.send(InputEvent::PointerMoved { x: line, y: 10.0 });
    harness.send(InputEvent::PointerPressed {
        x: line,
        y: 10.0,
        button: PointerButton::Primary,
    });
    harness.send(InputEvent::PointerMoved { x: 120.0, y: 10.0 });
    harness.settle();
    let app = harness.runtime.app();
    assert_eq!((app.pressed, app.dragged), (1, 1));
}

/// 开一栏从左边那栏底下一路拉出来，收一栏照原路推回去，推完才拿掉；收着的停在原样，不再照应用现在的状态生成。
#[test]
fn a_column_is_pulled_out_from_under_its_neighbour_and_pushed_back() {
    let mut harness = shelf(1, 3, 0..1);
    let second = |harness: &Harness<Shelf>| columns(harness).get(1).copied();
    let run = |harness: &mut Harness<Shelf>| {
        let mut seen = Vec::new();
        while harness.wants_frame() {
            harness.frame();
            seen.push(second(harness));
        }
        seen
    };
    harness.change(|app| app.shares.push(1.0 / 3.0));
    let out: Vec<_> = run(&mut harness).into_iter().flatten().collect();
    assert!(out[0].0 < 30, "从左边那栏底下出来：{out:?}");
    assert!(out.is_sorted(), "一路往右：{out:?}");
    assert_eq!(out.last(), Some(&(100, 100)));

    harness.change(|app| {
        app.shares.pop();
    });
    let back = run(&mut harness);
    let gone = back.iter().position(Option::is_none).expect("推完拿掉");
    let back: Vec<_> = back[..gone].iter().flatten().copied().collect();
    assert!(gone > 5 && back.is_sorted_by(|a, b| a >= b), "{back:?}");
    assert!(back[gone - 1].0 < 10, "推到底才拿掉：{back:?}");
}

/// 推回去一半又打开，从半路接着拉。
#[test]
fn a_column_pushed_halfway_back_is_pulled_out_again_from_there() {
    let mut harness = shelf(2, 3, 0..1);
    harness.change(|app| {
        app.shares.pop();
    });
    for _ in 0..8 {
        harness.frame();
    }
    let halfway = columns(&harness)[1].0;
    harness.change(|app| app.shares.push(1.0 / 3.0));
    harness.frame();
    let next = columns(&harness)[1].0;
    assert!((10..90).contains(&halfway) && (next - halfway).abs() < 15);
    harness.settle();
    assert_eq!(columns(&harness)[1], (100, 100));
}
