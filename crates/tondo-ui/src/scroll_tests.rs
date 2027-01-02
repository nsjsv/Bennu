//! 滚动区、列表、`lazy`：滚动时挪像素、只重画露出来的；列表只生成看得见的行；依赖没变就不重新
//! 生成。每一帧照样核对两条不变量（见 [`super::harness`]）。

use std::cell::Cell;
use std::rc::Rc;

use tondo::Application;

use super::harness::Harness;
use crate::{
    button, column, container, fill, layers, lazy, list, scroll, text, Align, App, ButtonStyle,
    Corner, Element, Length, TextSize, Tone, WindowId, MAIN_WINDOW,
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
        container(scroll(column(posts.collect()).gap(6.0).padding(10)))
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
        let header = lazy(self.title, move |_: &Sections, title| {
            builds.set(builds.get() + 1);
            text(*title).size(TextSize::Title).into()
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
    let checked = u32::from(cfg!(debug_assertions));
    assert_eq!(builds.get(), 1 + checked, "标题没变，只有核对时再描述一遍");
    harness.change(|app| app.title = "新标题");
    harness.settle();
    assert_eq!(builds.get(), 2 + checked);
}

/// 描述时看了应用里别的，又没算进依赖。
struct Forgetful(&'static str);

impl App for Forgetful {
    fn view(&self, _window: WindowId) -> Element<Self> {
        column![lazy((), |app: &Forgetful, _| text(app.0).into())].into()
    }
}

#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "看了没算进依赖的东西")]
fn lazy_says_when_something_it_shows_is_not_in_its_dependencies() {
    let mut harness = Harness::new(Forgetful("旧"), WIDTH, HEIGHT);
    harness.settle();
    harness.change(|app| app.0 = "新");
    harness.settle();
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

/// 滚动条那一条上的滑块（右边 14 宽的那一条里）。
fn thumb(harness: &Harness<Feed>) -> tondo::Rect {
    harness
        .runtime
        .bounds_of::<crate::widgets::scroll_rail::Thumb>(MAIN_WINDOW)[0]
}

fn feed() -> Harness<Feed> {
    let mut harness = Harness::new(Feed { likes: 0 }, WIDTH, HEIGHT);
    harness.settle();
    harness
}

/// 指针在滚动条那一条上：右边 14 宽的那一条正中。
const ON_RAIL: (f64, f64) = (WIDTH as f64 - 7.0, 150.0);

#[test]
fn the_scrollbar_brings_the_hover_glow_as_a_trough_and_its_thumb_swells() {
    let mut harness = feed();
    let thin = thumb(&harness).width;
    assert_eq!(thin, 6);
    harness.send(tondo::InputEvent::PointerMoved {
        x: ON_RAIL.0,
        y: ON_RAIL.1,
    });
    let mut widths = Vec::new();
    while harness.wants_frame() {
        harness.frame();
        widths.push(thumb(&harness).width);
    }
    assert_eq!(thumb(&harness).width, 10, "变粗好拖：{widths:?}");
    assert!(
        widths.iter().any(|width| *width > thin && *width < 10),
        "一路变粗，不是一下跳过去：{widths:?}"
    );
    // 窗口那一块悬停底飞过来，铺成滚动条那一条里的一条滑槽：横着各让一像素，两头各缩两像素。
    let trough = harness.runtime.glow_rects(MAIN_WINDOW)[1].expect("悬停底到了滚动条上");
    assert_eq!(
        trough,
        tondo::Rect::new(WIDTH as i32 - 13, 2, 12, HEIGHT as i32 - 4)
    );
    // 指针走了：滑块变回细的。
    harness.send(tondo::InputEvent::PointerMoved { x: 100.0, y: 150.0 });
    harness.settle();
    assert_eq!(thumb(&harness).width, thin);
}

#[test]
fn a_list_scrolled_under_its_hovered_scrollbar_moves_pixels_but_not_the_trough() {
    let mut harness = Harness::new(Files { selected: 0 }, WIDTH, HEIGHT);
    harness.settle();
    harness.send(tondo::InputEvent::PointerMoved {
        x: ON_RAIL.0,
        y: ON_RAIL.1,
    });
    harness.settle();
    let trough = harness.runtime.glow_rects(MAIN_WINDOW)[1].expect("悬停底到了滚动条上");
    // 列表挪像素：滚动条那一条不在挪的那块里，滑槽（悬停底）照原样，每一帧照样过两条不变量。
    let mut blitted = 0;
    harness.wheel(ON_RAIL.0, ON_RAIL.1, 2.0);
    while harness.wants_frame() {
        let damage = harness.frame();
        blitted += usize::from(damage.bounds().height > harness.repainted().bounds().height);
    }
    assert!(blitted > 3, "滚的时候挪了像素：{blitted} 帧");
    assert_eq!(harness.runtime.glow_rects(MAIN_WINDOW)[1], Some(trough));
}

#[test]
fn scrolling_with_the_pointer_on_the_scrollbar_keeps_the_trough_still() {
    let mut harness = feed();
    harness.send(tondo::InputEvent::PointerMoved {
        x: ON_RAIL.0,
        y: ON_RAIL.1,
    });
    harness.settle();
    let trough = harness.runtime.glow_rects(MAIN_WINDOW)[1];
    let top = thumb(&harness).y;
    // 滚的每一帧照样过两条不变量：内容挪了像素，滚动条那一条（滑槽）没跟着挪花。
    harness.wheel(ON_RAIL.0, ON_RAIL.1, 3.0);
    harness.settle();
    assert!(thumb(&harness).y > top, "滑块跟着往下走了");
    assert_eq!(
        harness.runtime.glow_rects(MAIN_WINDOW)[1],
        trough,
        "滑槽不动"
    );
}

#[test]
fn holding_the_thumb_darkens_it_until_it_is_let_go() {
    let mut harness = feed();
    harness.send(tondo::InputEvent::PointerMoved {
        x: ON_RAIL.0,
        y: 20.0,
    });
    harness.settle();
    let middle = |harness: &Harness<Feed>| {
        let thumb = thumb(harness);
        harness.pixel(thumb.x + thumb.width / 2, thumb.y + thumb.height / 2)
    };
    let hovered = middle(&harness);
    harness.send(tondo::InputEvent::PointerPressed {
        x: ON_RAIL.0,
        y: 20.0,
        button: tondo::PointerButton::Primary,
    });
    harness.settle();
    let held = middle(&harness);
    // 往字的颜色靠：浅色主题里更深，深色主题里更亮，都是和底更分得开。
    let text = harness.runtime.common.shared.theme.palette.text;
    let ink = [text.r, text.g, text.b].map(|value| (value * 255.0).round());
    let distance = |pixel: [u8; 4]| -> f32 {
        pixel[..3]
            .iter()
            .zip(ink)
            .map(|(channel, ink)| (f32::from(*channel) - ink).abs())
            .sum()
    };
    assert!(
        distance(held) < distance(hovered) - 30.0,
        "按住时再往字的颜色靠一档：{hovered:?} → {held:?}"
    );
    harness.send(tondo::InputEvent::PointerReleased {
        x: ON_RAIL.0,
        y: 20.0,
        button: tondo::PointerButton::Primary,
    });
    harness.settle();
    assert_eq!(middle(&harness), hovered);
}

/// 对话框中间那块：跟着内容高矮，窗口矮了才滚。
struct Card {
    rows: usize,
    height: Length,
}

impl App for Card {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let rows = (0..self.rows).map(|index| button(format!("{index}")).width(fill()).into());
        column![scroll(column(rows.collect())).height(self.height)].into()
    }
}

#[test]
fn a_hugging_scroll_area_leaves_room_for_a_scrollbar_only_when_it_scrolls() {
    let row_width = |rows, height| {
        let mut harness = Harness::new(Card { rows, height }, WIDTH, HEIGHT);
        harness.settle();
        harness
            .runtime
            .bounds_of::<crate::Button<Card>>(MAIN_WINDOW)[0]
            .width
    };
    for height in [Length::Hug, Length::Shrink] {
        assert_eq!(
            row_width(2, height),
            WIDTH as i32,
            "放得下：和外面的右边对齐"
        );
        assert_eq!(
            row_width(200, height),
            WIDTH as i32 - crate::SCROLL_GUTTER as i32
        );
    }
}

/// 贴着滚动区四边的输入框。
struct Form {
    rows: usize,
}

impl App for Form {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let fields = (0..self.rows).map(|_| {
            crate::text_input("")
                .on_change(|_: &mut Self, _| {})
                .width(fill())
                .into()
        });
        let body = scroll(column(fields.collect()).gap(20.0)).height(Length::Shrink);
        container(column![text("标题"), body.flush()].gap(12.0))
            .padding(20)
            .into()
    }
}

#[test]
fn a_flush_scroll_area_lines_up_with_its_surroundings_and_cuts_no_outline() {
    let mut harness = Harness::new(Form { rows: 2 }, WIDTH, HEIGHT);
    harness.settle();
    assert_eq!(harness.runtime.cut_outlines(MAIN_WINDOW), []);
    let title = harness.runtime.bounds_of::<crate::Text>(MAIN_WINDOW)[0];
    let field = harness
        .runtime
        .bounds_of::<crate::TextInput<Form>>(MAIN_WINDOW)[0];
    assert_eq!((title.x, field.x, field.y), (20, 20, title.bottom() + 12));
    assert_eq!(field.right(), WIDTH as i32 - 20, "放得下时和外面的右边对齐");

    // 放不下就滚，不撑出窗口。
    let mut harness = Harness::new(Form { rows: 20 }, WIDTH, HEIGHT);
    harness.settle();
    let area = harness
        .runtime
        .bounds_of::<crate::Scroll<Form>>(MAIN_WINDOW)[0];
    assert!(area.bottom() <= HEIGHT as i32 - 20 + 8, "{area:?}");
}

/// 侧栏那样的：比看得见的地方长，滚动条平时藏着。
struct Side;

impl App for Side {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let rows = (0..40).map(|index| button(format!("{index}")).width(fill()).into());
        scroll(column(rows.collect())).hiding_bar(10.0).into()
    }
}

/// 滚动条平时藏着：滚起来、指针到了那一条上才出来，停下一会儿淡掉；指针留在那一条上时不走。它在内容右边给它的
/// 那块空白里，不压着行。
#[test]
fn a_hiding_scrollbar_shows_only_while_it_is_used() {
    let mut harness = Harness::new(Side, WIDTH, HEIGHT);
    harness.settle();
    let row = harness.bounds_at(100.0, 20.0);
    let bar = harness
        .runtime
        .bounds_of::<crate::widgets::scroll_rail::Thumb>(MAIN_WINDOW)[0];
    assert_eq!(row.right(), WIDTH as i32 - 10);
    assert!(bar.x > row.right() && bar.right() < WIDTH as i32, "{bar:?}");
    let opacity = |harness: &Harness<Side>| {
        harness
            .runtime
            .opacities_of::<crate::widgets::scroll_rail::Rail>(MAIN_WINDOW)[0]
    };
    assert_eq!(opacity(&harness), 0.0);

    harness.wheel(100.0, 100.0, 1.0);
    harness.settle();
    assert_eq!(opacity(&harness), 1.0, "滚轮滚了");
    harness.wait_for_wakeup();
    harness.settle();
    assert_eq!(opacity(&harness), 0.0, "停下一会儿");

    let slide = |harness: &mut Harness<Side>| {
        harness.send(tondo::InputEvent::Scroll {
            x: 100.0,
            y: 100.0,
            axis: tondo::Axis::Vertical,
            delta: tondo::ScrollDelta::Pixels(5.0),
        });
    };
    slide(&mut harness);
    harness.settle();
    slide(&mut harness);
    harness.settle();
    assert_eq!(opacity(&harness), 1.0, "触控板挪了");
    harness.wait_for_wakeup();
    harness.settle();
    assert_eq!(opacity(&harness), 0.0, "触控板停下一会儿");

    harness.send(tondo::InputEvent::PointerMoved {
        x: ON_RAIL.0,
        y: ON_RAIL.1,
    });
    harness.settle();
    assert_eq!(opacity(&harness), 1.0, "指针到了那一条上");
    assert!(!harness.wants_frame(), "停在那里不白画");
    harness.send(tondo::InputEvent::PointerMoved { x: 100.0, y: 100.0 });
    harness.settle();
    assert_eq!(opacity(&harness), 1.0, "刚离开还留着");
    harness.wait_for_wakeup();
    harness.settle();
    assert_eq!(opacity(&harness), 0.0);
}
