//! 排版、点击、自动算重画区域（每一帧的核对在 [`super::harness`] 里）。

use tondo::Application;

use super::harness::Harness;
use crate::{button, column, container, fill, row, share, space, text, App, Element, Tone};

struct Counter {
    count: u32,
}

impl App for Counter {
    fn view(&self) -> Element<Self> {
        column![
            text(format!("点了 {} 次", self.count)).size(20.0),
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
                .radius(16.0)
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
    assert!(!harness.runtime.wants_frame());
}

#[test]
fn a_state_change_that_keeps_the_view_repaints_nothing() {
    let mut harness = Harness::new(Counter { count: 5 }, 400, 260);
    harness.settle();
    harness.runtime.view_stale = true;
    let damage = harness.frame();
    assert!(
        damage.is_empty(),
        "描述没变就不该重画：{:?}",
        damage.rects()
    );
}

struct Weights;

impl App for Weights {
    fn view(&self) -> Element<Self> {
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
    fn view(&self) -> Element<Self> {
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
    fn view(&self) -> Element<Self> {
        // 卡片的影子画到它那一行下面；下面的字变了，重画那块时影子也得画上。
        column![
            row![container(text("卡片"))
                .padding(12)
                .background(Tone::Card)
                .radius(12.0)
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
        painter.blur_behind(Self::glass(bounds), 8.0, 6.0);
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
    fn view(&self) -> Element<Self> {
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
