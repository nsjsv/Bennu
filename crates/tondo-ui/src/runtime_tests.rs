//! 排版、点击、自动算重画区域（每一帧的核对在 [`super::harness`] 里）。

use super::harness::Harness;
use crate::{
    button, column, container, fill, row, share, space, text, App, Corner, Element, Space, Text,
    TextSize, Tone, WindowId, MAIN_WINDOW,
};

struct Counter {
    count: u32,
}

impl App for Counter {
    fn view(&self, _window: WindowId) -> Element<Self> {
        column![
            text(format!("点了 {} 次", self.count)).size(TextSize::Headline),
            row![
                button("加一")
                    .primary()
                    .on_press(|app: &mut Counter| app.count += 1),
                button("清零").on_press(|app: &mut Counter| app.count = 0),
            ]
            .gap(8.0),
            container(text("卡片"))
                .padding(12)
                .background(Tone::Card)
                .corner(Corner::Card)
                .width(fill()),
        ]
        .gap(12.0)
        .padding(16)
        .into()
    }
}

#[test]
fn clicking_buttons_updates_the_view_and_repaints_cleanly() {
    let mut harness = Harness::new(Counter { count: 0 }, 400, 260);
    harness.settle();
    // 「加一」在标题下面那一行的最左边。
    let plus = harness.bounds_at(30.0, 80.0);
    assert!(plus.width > 40 && plus.height == 36, "{plus:?}");
    let (x, y) = (f64::from(plus.x) + 10.0, f64::from(plus.y) + 10.0);
    for _ in 0..3 {
        harness.click(x, y);
        harness.frames(4);
    }
    harness.settle();
    assert_eq!(harness.runtime.app().count, 3);
    let clear = harness.bounds_at(f64::from(plus.right()) + 20.0, y);
    harness.click(f64::from(clear.x) + 10.0, y);
    harness.settle();
    assert_eq!(harness.runtime.app().count, 0);
    assert!(!harness.wants_frame());
}

#[test]
fn a_state_change_that_keeps_the_view_repaints_nothing() {
    let mut harness = Harness::new(Counter { count: 5 }, 400, 260);
    harness.settle();
    harness.change(|_| {});
    let damage = harness.frame();
    assert!(
        damage.is_empty(),
        "描述没变就不该重画：{:?}",
        damage.rects()
    );
}

struct Weights;

impl App for Weights {
    fn view(&self, _window: WindowId) -> Element<Self> {
        row![space(fill(), 10), space(share(2.0), 10), space(30, 10)]
            .gap(10.0)
            .width(fill())
            .into()
    }
}

#[test]
fn fill_children_split_the_leftover_by_weight() {
    let mut harness = Harness::new(Weights, 340, 50);
    harness.settle();
    // 340 - 30（固定）- 2 × 10（间距）= 290，按 1:2 分。
    let first = harness.bounds_at(5.0, 5.0);
    let second = harness.bounds_at(f64::from(first.right()) + 15.0, 5.0);
    assert_eq!(first.width, 97);
    assert_eq!(second.width, 193);
}

/// 定了宽的一列、一块，里面占满的子控件按它的宽来，不按外面给的上限撑出去。
struct FixedWidths;

impl App for FixedWidths {
    fn view(&self, _window: WindowId) -> Element<Self> {
        column![
            column![space(fill(), 10)].padding(10).width(120),
            container(space(fill(), 10)).padding(10).width(120),
            row![space(10, fill())].padding(10).height(40),
        ]
        .into()
    }
}

#[test]
fn fill_children_stay_inside_a_parent_with_a_fixed_width() {
    let mut harness = Harness::new(FixedWidths, 340, 100);
    harness.settle();
    assert_eq!(
        harness.bounds_at(15.0, 15.0).width,
        100,
        "一列：120 减两边 10"
    );
    assert_eq!(harness.bounds_at(15.0, 45.0).width, 100, "一块：同上");
    assert_eq!(
        harness.bounds_at(15.0, 75.0).height,
        20,
        "定了高的一行：40 减上下 10"
    );
}

#[test]
fn releasing_on_a_button_pressed_elsewhere_does_not_click_it() {
    let mut harness = Harness::new(Counter { count: 0 }, 400, 260);
    harness.settle();
    let plus = harness.bounds_at(30.0, 80.0);
    let (x, y) = (f64::from(plus.x) + 10.0, f64::from(plus.y) + 10.0);
    // 在空白处按下，拖到按钮上松手。
    harness.send(tondo::InputEvent::PointerMoved { x: 380.0, y: 250.0 });
    harness.send(tondo::InputEvent::PointerPressed {
        x: 380.0,
        y: 250.0,
        button: tondo::PointerButton::Primary,
    });
    harness.send(tondo::InputEvent::PointerMoved { x, y });
    harness.send(tondo::InputEvent::PointerReleased {
        x,
        y,
        button: tondo::PointerButton::Primary,
    });
    harness.settle();
    assert_eq!(harness.runtime.app().count, 0);
}

struct Shadowed {
    count: u32,
}

impl App for Shadowed {
    fn view(&self, _window: WindowId) -> Element<Self> {
        // 卡片的影子画到它那一行下面；下面的字变了，重画那块时影子也得画上。
        column![
            row![container(text("卡片"))
                .padding(12)
                .background(Tone::Card)
                .corner(Corner::Popover)
                .shadow(14.0)]
            .padding(16),
            text(format!("第 {} 次", self.count)),
            button("加一").on_press(|app: &mut Shadowed| app.count += 1),
        ]
        .into()
    }
}

#[test]
fn shadows_outside_a_parent_are_repainted_with_whatever_changes_there() {
    let mut harness = Harness::new(Shadowed { count: 0 }, 300, 200);
    harness.settle();
    let plus = harness.bounds_at(20.0, 120.0);
    harness.click(f64::from(plus.x) + 10.0, f64::from(plus.y) + 10.0);
    harness.settle();
    assert_eq!(harness.runtime.app().count, 1);
}

/// 读底下像素的控件：条纹底，中间一块毛玻璃。
struct Frosted;

impl Frosted {
    fn glass(bounds: tondo::Rect) -> tondo::Rect {
        bounds.inset(20)
    }
}

impl crate::Widget<Glassy> for Frosted {
    fn merge(&mut self, _newer: Box<dyn crate::Widget<Glassy>>) -> crate::Change {
        crate::Change::NONE
    }

    fn frame(&self) -> crate::Frame {
        crate::Frame {
            width: fill(),
            height: fill(),
        }
    }

    fn layout(
        &mut self,
        _cx: &mut crate::LayoutCx<'_, Glassy>,
        constraints: crate::Constraints,
    ) -> crate::Extent {
        constraints.max
    }

    fn paint(&self, painter: &mut tondo::Painter, cx: &mut crate::PaintCx<'_>) {
        let bounds = cx.bounds;
        for stripe in 0..bounds.width / 12 {
            let color = if stripe % 2 == 0 {
                tondo::Color::hex(0xd04040)
            } else {
                tondo::Color::hex(0x4040d0)
            };
            painter.fill_rect(
                tondo::Rect::new(bounds.x + stripe * 12, bounds.y, 12, bounds.height),
                color,
            );
        }
        painter.blur_behind(Self::glass(bounds), 8.0, tondo::Frost::new(6.0));
    }

    fn backdrop(&self, bounds: tondo::Rect, _scale: f32) -> Option<(tondo::Rect, tondo::Rect)> {
        let glass = Self::glass(bounds);
        Some((
            glass,
            glass.inset(-tondo::blur_reach(6.0)).intersect(bounds),
        ))
    }
}

struct Glassy {
    presses: u32,
}

impl App for Glassy {
    fn view(&self, _window: WindowId) -> Element<Self> {
        // 按钮压在玻璃的一角上：按下时只重画按钮那块，玻璃读的那一圈得一起重画。
        crate::layers![
            Element::new(Frosted),
            button("按").on_press(|app: &mut Glassy| app.presses += 1),
        ]
        .padding(30)
        .into()
    }
}

#[test]
fn widgets_reading_the_backdrop_get_their_whole_reach_repainted() {
    let mut harness = Harness::new(Glassy { presses: 0 }, 300, 200);
    harness.settle();
    let pressed = harness.bounds_at(45.0, 45.0);
    assert!(pressed.width < 100, "点到的是按钮：{pressed:?}");
    harness.click(45.0, 45.0);
    harness.settle();
    assert_eq!(harness.runtime.app().presses, 1);
}

/// 两块叠着的色块，`swapped` 换谁在上面，谁都不挪。
struct Stacked {
    swapped: bool,
}

impl App for Stacked {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let block = |tone: Tone, x: f32| -> Element<Self> {
            Element::from(
                container(space(80, 40))
                    .background(tone)
                    .padding(crate::Edges {
                        left: x,
                        ..crate::Edges::ZERO
                    }),
            )
            .key(x as u32)
        };
        let (lower, upper) = (block(Tone::Accent, 0.0), block(Tone::Card, 40.0));
        let blocks = match self.swapped {
            false => vec![lower, upper],
            true => vec![upper, lower],
        };
        crate::layers(blocks).padding(20).into()
    }
}

#[test]
fn siblings_swapping_which_is_on_top_get_repainted_where_they_overlap() {
    // 排序时在路上的条目叠着、半路又换回来：谁也没挪，叠着的那块换了颜色，也得重画（harness 每帧核对）。
    let mut harness = Harness::new(Stacked { swapped: false }, 200, 100);
    harness.settle();
    harness.change(|app| app.swapped = true);
    harness.settle();
    harness.change(|app| app.swapped = false);
    harness.settle();
}

/// 状态栏显示画帧的统计；按任意键开、关一个转圈（一直在画的一阵）。
#[derive(Default)]
struct Meter {
    clicks: u32,
    spinning: bool,
    reports: Vec<crate::FrameStats>,
}

impl App for Meter {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let spinner: Element<Self> = match self.spinning {
            true => crate::progress_ring(None).into(),
            false => space(0, 0).into(),
        };
        let frames = self.reports.last().map_or(0, |stats| stats.frames);
        column![
            button("点我").on_press(|app: &mut Meter| app.clicks += 1),
            spinner,
            text(format!("上一阵 {frames} 帧")),
        ]
        .gap(8.0)
        .padding(16)
        .into()
    }

    fn shortcut(&mut self, _window: WindowId, _key: &tondo::KeyInput) -> bool {
        self.spinning = !self.spinning;
        true
    }

    fn frame_stats(&mut self, _window: WindowId, stats: crate::FrameStats) -> bool {
        assert!(stats.slowest > std::time::Duration::ZERO);
        self.reports.push(stats);
        true
    }
}

fn toggle_spinner(harness: &mut Harness<Meter>) {
    harness.send(tondo::InputEvent::Key(tondo::KeyInput {
        key: tondo::Key::Other,
        text: Some("s".into()),
        modifiers: tondo::Modifiers::default(),
    }));
}

#[test]
fn frame_stats_are_reported_once_per_burst_and_showing_them_does_not_echo() {
    let mut harness = Harness::new(Meter::default(), 300, 200);
    harness.settle();
    assert_eq!(
        harness.runtime.app().reports.len(),
        1,
        "头一阵画完报一次，显示它的那一帧不报"
    );
    assert!(!harness.wants_frame(), "报完闲下来");
    harness.click(60.0, 30.0);
    harness.settle();
    let app = harness.runtime.app();
    let finished: Vec<_> = app.reports.iter().filter(|stats| !stats.ongoing).collect();
    assert_eq!(
        (app.clicks, finished.len()),
        (1, 2),
        "点一下（按钮压下弹回那一阵）画完再报一次；画了半秒多的话中途还报过"
    );
    let stats = *finished[1];
    assert!(stats.frames > 1);
    let rate = stats.average.expect("好几帧就有帧率");
    assert!((rate - 60.0).abs() < 0.5, "测试里一帧隔 1/60 秒：{rate}");
}

#[test]
fn a_long_burst_reports_every_half_second_and_a_hitch_drags_the_one_percent_low() {
    let mut harness = Harness::new(Meter::default(), 300, 200);
    harness.settle();
    toggle_spinner(&mut harness);
    harness.frames(45);
    let live = *harness
        .runtime
        .app()
        .reports
        .last()
        .expect("转着的时候报过");
    assert!(live.ongoing, "还在画");
    let near_sixty = |rate: Option<f64>| (rate.expect("有帧率") - 60.0).abs() < 0.5;
    assert!(near_sixty(live.rate) && near_sixty(live.average) && near_sixty(live.low));
    // 卡一下：两帧之间隔了 1/60 秒再加 50 毫秒。
    harness.now += std::time::Duration::from_millis(50);
    harness.frames(40);
    let after = *harness.runtime.app().reports.last().expect("又报过");
    let low = after.low.expect("有 1% low");
    assert!((low - 15.0).abs() < 0.5, "最慢的那一下隔 1/15 秒：{low}");
    assert!(after.average.expect("有平均") < 59.0);
    toggle_spinner(&mut harness);
    harness.settle();
    assert!(
        !harness
            .runtime
            .app()
            .reports
            .last()
            .expect("停下报一次")
            .ongoing
    );
}

/// 上面一长串不动的行、中间一块会变高、下面几行；里面这一列按内容高，跟着变高。
struct Growing {
    tall: bool,
}

impl App for Growing {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let mut rows: Vec<Element<Self>> = (0..12)
            .map(|row| text(format!("上面 {row}")).into())
            .collect();
        rows.push(space(fill(), if self.tall { 60 } else { 10 }).into());
        rows.extend((0..3).map(|row| text(format!("下面 {row}")).into()));
        column![column(rows).gap(4.0)].padding(10).into()
    }
}

/// 只摆子控件的列变高了不整块重画：上面没动的行不重画，只重画挪了的下面几行（`Widget::paints`）。
#[test]
fn a_growing_column_repaints_what_moved_and_not_the_rows_above() {
    let mut harness = Harness::new(Growing { tall: false }, 300, 400);
    harness.settle();
    let above = harness.runtime.bounds_of::<crate::Text>(crate::MAIN_WINDOW)[11];
    harness.change(|app| app.tall = true);
    harness.frame();
    let repainted = harness.repainted().bounds();
    assert!(
        !repainted.is_empty() && repainted.y >= above.bottom(),
        "上面不动的行不重画：{repainted:?}"
    );
}

/// 顶上临时多一条提醒，中间那一格按 key 认，两边的没 key。
struct Notice {
    shown: bool,
}

impl App for Notice {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let mut parts: Vec<Element<Self>> = Vec::new();
        if self.shown {
            parts.push(text("提醒").into());
        }
        parts.push(Element::from(space(40, 10)).key("中间"));
        parts.push(container(space(30, 10)).background(Tone::Card).into());
        column(parts).into()
    }
}

#[test]
fn a_keyed_child_is_found_after_the_one_beside_it_changed_kind() {
    let mut harness = Harness::new(Notice { shown: false }, 200, 100);
    harness.settle();
    for shown in [true, false] {
        harness.change(move |app| app.shown = shown);
        harness.settle();
        let notice = i32::from(shown);
        assert_eq!(harness.runtime.bounds_of::<Space>(MAIN_WINDOW).len(), 2);
        assert_eq!(
            harness.runtime.bounds_of::<Text>(MAIN_WINDOW).len() as i32,
            notice
        );
    }
}
