//! 分成两块、中间一条能拖的缝：拖着报前一块多大、夹在最小最大里，窗口窄了先保两边的最小，光标。
//! 每一帧照样核对两条不变量（见 [`super::harness`]）。

use tondo::{Application, Axis, InputEvent, PointerButton, PointerShape};

use super::harness::Harness;
use crate::{container, fill, space, split, App, Element, Tone, WindowId, MAIN_WINDOW};

const HEIGHT: u32 = 200;
const GAP: f64 = 12.0;

struct Panes {
    axis: Axis,
    at: f32,
    /// 应用管的是后一块（右边的面板栏）。
    held_end: bool,
    reports: Vec<f32>,
    /// 松开时报的（存设置的那一次）。
    kept: Vec<f32>,
}

fn pane<S: 'static>(tone: Tone) -> Element<S> {
    container(space(0, 0))
        .background(tone)
        .width(fill())
        .height(fill())
        .into()
}

impl App for Panes {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let split = split(self.axis, pane(Tone::Card), pane(Tone::Raised));
        let split = match self.held_end {
            true => split.end_at(self.at),
            false => split.at(self.at),
        };
        split
            .gap(GAP as f32)
            .min(100.0, 120.0)
            .max(250.0)
            .on_resize(|app: &mut Panes, at| {
                app.at = at;
                app.reports.push(at);
            })
            .on_resized(|app: &mut Panes, at| app.kept.push(at))
            .into()
    }
}

fn panes(axis: Axis, width: u32) -> Harness<Panes> {
    let mut harness = Harness::new(
        Panes {
            axis,
            at: 200.0,
            held_end: false,
            reports: Vec::new(),
            kept: Vec::new(),
        },
        width,
        HEIGHT,
    );
    harness.settle();
    harness
}

fn drag_to(harness: &mut Harness<Panes>, x: f64) {
    harness.send(InputEvent::PointerMoved { x, y: 100.0 });
    harness.settle();
}

#[test]
fn dragging_the_gap_reports_the_size_kept_between_the_limits() {
    let mut harness = panes(Axis::Horizontal, 500);
    assert_eq!(harness.bounds_at(10.0, 10.0).width, 200);
    // 缝在 200..212。
    harness.send(InputEvent::PointerMoved { x: 206.0, y: 100.0 });
    assert_eq!(
        harness.runtime.pointer_shape(MAIN_WINDOW),
        PointerShape::ColumnResize
    );
    harness.send(InputEvent::PointerPressed {
        x: 206.0,
        y: 100.0,
        button: PointerButton::Primary,
    });
    drag_to(&mut harness, 236.0);
    assert_eq!(harness.bounds_at(10.0, 10.0).width, 230, "跟着指针");
    assert_eq!(harness.bounds_at(300.0, 10.0).x, 242, "后一块从缝后面起");
    drag_to(&mut harness, 400.0);
    drag_to(&mut harness, 420.0);
    drag_to(&mut harness, 10.0);
    harness.send(InputEvent::PointerReleased {
        x: 10.0,
        y: 100.0,
        button: PointerButton::Primary,
    });
    harness.settle();
    assert_eq!(
        harness.runtime.app().reports,
        [230.0, 250.0, 100.0],
        "最大 250、最小 100；夹住以后再拖不报"
    );
    assert_eq!(harness.bounds_at(10.0, 10.0).width, 100);
}

#[test]
fn a_narrow_window_keeps_the_end_minimum_first() {
    // 300 宽：后一块至少 120、缝 12，前一块最多 168。
    let harness = panes(Axis::Horizontal, 300);
    assert_eq!(harness.bounds_at(10.0, 10.0).width, 168);
    assert_eq!(harness.bounds_at(290.0, 10.0).width, 120);
}

#[test]
fn a_vertical_split_stacks_the_panes_with_an_up_down_cursor() {
    let mut harness = panes(Axis::Vertical, 300);
    // 200 高：前一块最多 200 - 12 - 120 = 68，最小 100 先保前一块。
    assert_eq!(harness.bounds_at(10.0, 10.0).height, 100);
    assert_eq!(harness.bounds_at(10.0, 150.0).y, 112);
    harness.send(InputEvent::PointerMoved { x: 150.0, y: 106.0 });
    assert_eq!(
        harness.runtime.pointer_shape(MAIN_WINDOW),
        PointerShape::RowResize
    );
}

/// 拖的半路每动一下都报，松开时只报一次最后多大：要写设置的在松开时写。
#[test]
fn releasing_the_gap_reports_the_final_size_once() {
    let mut harness = panes(Axis::Horizontal, 500);
    harness.send(InputEvent::PointerMoved { x: 206.0, y: 100.0 });
    harness.send(InputEvent::PointerPressed {
        x: 206.0,
        y: 100.0,
        button: PointerButton::Primary,
    });
    drag_to(&mut harness, 226.0);
    drag_to(&mut harness, 226.0);
    assert!(harness.runtime.app().kept.is_empty(), "拖着时不报");
    // 最后一下挪了紧接着松开，排版还没跟上：报的还是指针最后那儿。
    harness.send(InputEvent::PointerMoved { x: 236.0, y: 100.0 });
    harness.send(InputEvent::PointerReleased {
        x: 236.0,
        y: 100.0,
        button: PointerButton::Primary,
    });
    harness.settle();
    assert_eq!(harness.runtime.app().kept, vec![230.0]);
}

/// 右边的面板栏：窗口变宽是前一块跟着变，往前拖缝是后一块变宽，最大管的也是它。
#[test]
fn an_end_held_split_keeps_the_end_size_and_grows_it_when_dragged_toward_the_start() {
    let mut harness = panes(Axis::Horizontal, 500);
    harness.change(|app| app.held_end = true);
    harness.settle();
    // 后一块 200、缝 12：前一块 288，缝在 288..300。
    assert_eq!(harness.bounds_at(10.0, 10.0).width, 288);
    assert_eq!(harness.bounds_at(450.0, 10.0).x, 300);
    harness.send(InputEvent::PointerMoved { x: 294.0, y: 100.0 });
    harness.send(InputEvent::PointerPressed {
        x: 294.0,
        y: 100.0,
        button: PointerButton::Primary,
    });
    drag_to(&mut harness, 264.0);
    drag_to(&mut harness, 10.0);
    harness.send(InputEvent::PointerReleased {
        x: 10.0,
        y: 100.0,
        button: PointerButton::Primary,
    });
    harness.settle();
    assert_eq!(harness.runtime.app().reports, [230.0, 250.0], "最大 250");
    harness.runtime.configure(
        MAIN_WINDOW,
        tondo::Size {
            width: 600,
            height: HEIGHT,
        },
        1.0,
    );
    harness.resize(600, HEIGHT);
    harness.settle();
    assert_eq!(harness.bounds_at(10.0, 10.0).width, 338, "后一块还是 250");
}

/// 收着的面板：后一块是 0、拖不动。边上那一条不挡着前一块：点得到前一块贴着边的地方。
#[test]
fn a_split_that_cannot_be_dragged_leaves_its_edge_to_the_start() {
    struct Folded {
        clicks: usize,
    }
    impl App for Folded {
        fn view(&self, _window: WindowId) -> Element<Self> {
            let start = crate::button("文件")
                .on_press(|app: &mut Folded| app.clicks += 1)
                .width(fill());
            split(
                Axis::Horizontal,
                container(start).height(fill()),
                space(0, 0),
            )
            .end_at(0.0)
            .into()
        }
    }
    let mut harness = Harness::new(Folded { clicks: 0 }, 300, HEIGHT);
    harness.settle();
    harness.click(298.0, 10.0);
    harness.settle();
    assert_eq!(harness.runtime.app().clicks, 1);
}

/// 按几成分的两块（分屏的两个窗格）。
struct Halves {
    share: f32,
    kept: Vec<f32>,
}

impl App for Halves {
    fn view(&self, _window: WindowId) -> Element<Self> {
        split(Axis::Horizontal, pane(Tone::Card), pane(Tone::Raised))
            .share(self.share)
            .lined()
            .min(100.0, 100.0)
            .on_resize(|app: &mut Halves, share| app.share = share)
            .on_resized(|app: &mut Halves, share| app.kept.push(share))
            .into()
    }
}

#[test]
fn a_shared_split_reports_shares_and_keeps_them_when_the_window_changes() {
    let halves = |share, width| {
        let app = Halves {
            share,
            kept: Vec::new(),
        };
        let mut harness = Harness::new(app, width, HEIGHT);
        harness.settle();
        harness
    };
    let mut harness = halves(0.5, 401);
    assert_eq!(harness.bounds_at(10.0, 10.0).width, 200);
    assert_eq!(harness.bounds_at(300.0, 10.0).x, 201, "中间留一像素的线");

    harness.send(InputEvent::PointerPressed {
        x: 200.0,
        y: 100.0,
        button: PointerButton::Primary,
    });
    harness.send(InputEvent::PointerMoved { x: 300.0, y: 100.0 });
    harness.settle();
    assert_eq!(harness.bounds_at(10.0, 10.0).width, 300, "跟着指针");
    harness.send(InputEvent::PointerReleased {
        x: 300.0,
        y: 100.0,
        button: PointerButton::Primary,
    });
    let [kept] = harness.runtime.app().kept[..] else {
        panic!("松开报一次");
    };
    assert_eq!(kept, 0.75);
    assert_eq!(halves(kept, 801).bounds_at(10.0, 10.0).width, 600);
}
