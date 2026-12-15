//! 滚动区、列表、`lazy`：滚动时挪像素、只重画露出来的；列表只生成看得见的行；依赖没变就不重新
//! 生成。每一帧照样核对两条不变量（见 [`super::harness`]）。

use std::cell::Cell;
use std::rc::Rc;

use tondo::Application;

use super::harness::Harness;
use crate::{
    button, column, container, fill, layers, lazy, list, scroll, text, Align, App, ButtonStyle,
    Corner, Element, TextSize, Tone, WindowId, MAIN_WINDOW,
};

const ROWS: usize = 100_000;
const WIDTH: u32 = 360;
const HEIGHT: u32 = 300;

struct Files {
    selected: usize,
}

impl App for Files {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let rows = list(ROWS, 28.0, |app: &Files, index| {
            let style = if index == app.selected {
                ButtonStyle::Primary
            } else {
                ButtonStyle::Plain
            };
            button(format!("文件 {index}"))
                .style(style)
                .on_press(move |app: &mut Files| app.selected = index)
                .into()
        });
        // 浮在列表上面的一块：列表挪像素时它的像素也被挪走了，得重画。
        let badge = container(text("浮层"))
            .padding(8)
            .background(Tone::Raised)
            .corner(Corner::Row);
        layers![rows, badge].align(Align::End).into()
    }
}

/// 列表里生成了多少行（子控件减去选中块和滑块；没在拉框）。
fn materialized_rows(harness: &Harness<Files>) -> usize {
    let tree = &harness.tree();
    let root = tree.hit(crate::tree::Surface::Window, 1.0, 1.0)[0];
    let list = tree.children(root)[0];
    tree.children(list).len() - 2
}

#[test]
fn a_huge_list_only_builds_the_visible_rows() {
    let mut harness = Harness::new(Files { selected: 0 }, WIDTH, HEIGHT);
    harness.settle();
    // 300 / 28 → 11 行露着（最后一行露一半）。
    assert_eq!(materialized_rows(&harness), 11);
}

#[test]
fn scrolling_moves_pixels_and_repaints_only_what_it_must() {
    let mut harness = Harness::new(Files { selected: 0 }, WIDTH, HEIGHT);
    harness.settle();
    let mut blitted = 0;
    for _ in 0..6 {
        harness.wheel(100.0, 100.0, 1.0);
        for _ in 0..30 {
            if !harness.wants_frame() {
                break;
            }
            let damage = harness.frame();
            let repainted = harness.repainted().bounds();
            if damage.bounds().height > repainted.height {
                blitted += 1;
                // 重画的只有露出来的一条、滑块和浮层，不是整个列表。
                let area: i64 = harness
                    .repainted()
                    .rects()
                    .iter()
                    .map(|rect| rect.area())
                    .sum();
                assert!(
                    area < i64::from(WIDTH * HEIGHT) / 2,
                    "重画了 {area} 像素：{:?}",
                    harness.repainted().rects()
                );
            }
        }
    }
    assert!(blitted > 20, "滚动时应该挪像素，只有 {blitted} 帧挪了");
    // 6 格 × 3 行，正好滚了 18 整行：还是 11 行露着，滚出去的删掉了。
    assert_eq!(materialized_rows(&harness), 11);
}

#[test]
fn rows_scrolled_into_view_respond_to_clicks() {
    let mut harness = Harness::new(Files { selected: 0 }, WIDTH, HEIGHT);
    harness.settle();
    for _ in 0..10 {
        harness.wheel(100.0, 100.0, 1.0);
    }
    harness.settle();
    // 每格 3 行、28 像素一行：滚了 30 行，最上面是第 30 行。
    harness.click(40.0, 14.0);
    harness.settle();
    assert_eq!(harness.runtime.app().selected, 30);
    assert!(!harness.wants_frame());
}

#[test]
fn dragging_the_scrollbar_jumps_through_the_list() {
    let mut harness = Harness::new(Files { selected: 0 }, WIDTH, HEIGHT);
    harness.settle();
    let gutter_x = f64::from(WIDTH) - 7.0;
    harness.send(tondo::InputEvent::PointerMoved {
        x: gutter_x,
        y: 10.0,
    });
    harness.send(tondo::InputEvent::PointerPressed {
        x: gutter_x,
        y: 10.0,
        button: tondo::PointerButton::Primary,
    });
    harness.send(tondo::InputEvent::PointerMoved {
        x: gutter_x,
        y: f64::from(HEIGHT),
    });
    harness.send(tondo::InputEvent::PointerReleased {
        x: gutter_x,
        y: f64::from(HEIGHT),
        button: tondo::PointerButton::Primary,
    });
    harness.settle();
    // 拖到底：最后一行贴着底边。
    harness.click(40.0, f64::from(HEIGHT) - 14.0);
    harness.settle();
    assert_eq!(harness.runtime.app().selected, ROWS - 1);
}

struct Feed {
    likes: u32,
}

impl App for Feed {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let posts = (0..40).map(|index| {
            let label = if index == 0 {
                format!("赞 {}", self.likes)
            } else {
                format!("第 {index} 条")
            };
            button(label)
                .width(fill())
                .on_press(|app: &mut Feed| app.likes += 1)
                .into()
        });
        scroll(column(posts.collect()).gap(6.0).padding(10))
            .background(Tone::Card)
            .into()
    }
}

#[test]
fn a_scroll_area_scrolls_its_content_and_keeps_it_clickable() {
    let mut harness = Harness::new(Feed { likes: 0 }, WIDTH, HEIGHT);
    harness.settle();
    harness.click(40.0, 30.0);
    harness.settle();
    assert_eq!(harness.runtime.app().likes, 1);
    harness.wheel(100.0, 100.0, 2.0);
    harness.settle();
    // 往下滚了 120 像素：原来的第一条已经滚出去了，点同一处点到的是别的。
    let below = harness.bounds_at(40.0, 30.0);
    assert!(below.y < 30 && below.bottom() > 30);
    harness.wheel(100.0, 100.0, -2.0);
    harness.settle();
    harness.click(40.0, 30.0);
    harness.settle();
    assert_eq!(harness.runtime.app().likes, 2);
}

struct Sections {
    header_builds: Rc<Cell<u32>>,
    title: &'static str,
    count: u32,
}

impl App for Sections {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let builds = Rc::clone(&self.header_builds);
        let header = lazy(self.title, move |app: &Sections| {
            builds.set(builds.get() + 1);
            text(app.title).size(TextSize::Title).into()
        });
        column![
            header,
            button(format!("{}", self.count)).on_press(|app: &mut Sections| app.count += 1)
        ]
        .into()
    }
}

#[test]
fn lazy_skips_rebuilding_when_its_dependencies_stay_the_same() {
    let builds = Rc::new(Cell::new(0));
    let app = Sections {
        header_builds: Rc::clone(&builds),
        title: "标题",
        count: 0,
    };
    let mut harness = Harness::new(app, WIDTH, HEIGHT);
    harness.settle();
    assert_eq!(builds.get(), 1);
    let button = harness.bounds_at(10.0, 40.0);
    harness.click(f64::from(button.x) + 5.0, f64::from(button.y) + 5.0);
    harness.settle();
    assert_eq!(harness.runtime.app().count, 1);
    assert_eq!(builds.get(), 1, "标题没变，不该重新生成");
    harness.change(|app| app.title = "新标题");
    harness.settle();
    assert_eq!(builds.get(), 2);
}

/// 2560×1440、缩放 2 下 10 万行列表每帧的开销：`cargo test -p tondo-ui --release list_frame_costs -- --ignored --nocapture`。
#[test]
#[ignore]
fn list_frame_costs() {
    use std::time::Instant;

    let mut harness = Harness::new(Files { selected: 0 }, 2560, 1440);
    harness.runtime.configure(
        MAIN_WINDOW,
        tondo::Size {
            width: 2560,
            height: 1440,
        },
        2.0,
    );
    let mut canvas = tondo::Canvas::new(2560, 1440);
    let mut now = Instant::now();
    let mut frame = |harness: &mut Harness<Files>| {
        let mut damage = tondo::Damage::default();
        let start = Instant::now();
        harness.runtime.paint(
            MAIN_WINDOW,
            tondo::FrameContext {
                now,
                previous_frame: std::time::Duration::ZERO,
            },
            &mut canvas,
            &mut damage,
        );
        now += std::time::Duration::from_micros(16_667);
        start.elapsed()
    };
    let first = frame(&mut harness);
    let mut scrolls = Vec::new();
    for _ in 0..20 {
        harness.wheel(400.0, 400.0, 1.0);
        while harness.wants_frame() {
            scrolls.push(frame(&mut harness));
        }
    }
    scrolls.sort();
    let mut clicks = Vec::new();
    for row in 0..20 {
        harness.click(200.0, 28.0 * 2.0 * row as f64 + 20.0);
        clicks.push(frame(&mut harness));
        while harness.wants_frame() {
            frame(&mut harness);
        }
    }
    clicks.sort();
    println!(
        "首帧 {first:?}；滚动 {} 帧，中位 {:?}，最慢 {:?}；点选后第一帧中位 {:?}，最慢 {:?}",
        scrolls.len(),
        scrolls[scrolls.len() / 2],
        scrolls[scrolls.len() - 1],
        clicks[clicks.len() / 2],
        clicks[clicks.len() - 1]
    );
}

#[test]
fn hovered_rows_that_scroll_away_are_forgotten() {
    let mut harness = Harness::new(Files { selected: 0 }, WIDTH, HEIGHT);
    harness.settle();
    // 指针停在一行上不动，列表滚走很远：那一行被删掉，悬停换到现在指针下面的那行。
    harness.send(tondo::InputEvent::PointerMoved { x: 60.0, y: 20.0 });
    harness.settle();
    for _ in 0..20 {
        harness.wheel(60.0, 20.0, 3.0);
        harness.frames(2);
    }
    harness.settle();
    let hovered = harness.runtime.pane(MAIN_WINDOW).hovered.clone();
    assert!(hovered.iter().all(|id| harness.tree().contains(*id)));
    assert_eq!(
        hovered.last().copied(),
        harness
            .tree()
            .hit(crate::tree::Surface::Window, 60.0, 20.0)
            .last()
            .copied()
    );
}

#[test]
fn rows_repainted_under_an_overlay_keep_the_overlay_on_top() {
    let mut harness = Harness::new(Files { selected: 0 }, WIDTH, HEIGHT);
    harness.settle();
    // 最下面那行右边压着浮层：那一行悬停淡入时只重画那一行，浮层得接着画在上面。
    harness.send(tondo::InputEvent::PointerMoved {
        x: 40.0,
        y: f64::from(HEIGHT) - 20.0,
    });
    harness.settle();
    harness.send(tondo::InputEvent::PointerMoved {
        x: 40.0,
        y: f64::from(HEIGHT) - 50.0,
    });
    harness.settle();
}
