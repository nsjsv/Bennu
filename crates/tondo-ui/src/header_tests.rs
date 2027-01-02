//! 带顶栏的滚动区：内容一开始排在顶栏下面，滚上去从顶栏的毛玻璃底下过；滚动条、翻页、把控件滚出来只算顶栏下面
//! 那段；悬停底不画到玻璃上（顶栏里的按钮除外）；滚的时候只从滚动区画起。每一帧照样核对按区域画的和整窗重画的
//! 一样（见 [`super::harness`]）。

use std::cell::Cell;
use std::rc::Rc;

use tondo::{InputEvent, Key, KeyInput, Modifiers, Painter, Rect};

use super::harness::Harness;
use crate::widgets::scroll_rail::Thumb;
use crate::{
    button, column, container, fill, row, scroll, text, Align, App, Button, Change, Constraints,
    Element, Extent, Frame, LayoutCx, PaintCx, Tone, Widget, WindowId, MAIN_WINDOW,
};

const WIDTH: u32 = 360;
const HEIGHT: u32 = 300;
/// 顶栏多高（缩放 1，逻辑像素就是物理像素）。
const HEADER: i32 = 48;

#[derive(Default)]
struct Notes {
    backs: u32,
    pressed: Vec<usize>,
    /// 包着滚动区的那一层按区域重画了几次（不算整窗画的）：滚的时候应该一次也不画。
    outer_paints: Rc<Cell<u32>>,
}

impl App for Notes {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let posts = (0..30).map(|index| {
            button(format!("第 {index} 条"))
                .width(fill())
                .on_press(move |app: &mut Notes| app.pressed.push(index))
                .into()
        });
        let header = row![
            button("返回")
                .plain()
                .on_press(|app: &mut Notes| app.backs += 1),
            text("标题"),
        ]
        .gap(8.0)
        .align(Align::Center)
        .width(fill())
        .height(HEADER as f32);
        let page = container(scroll(column(posts.collect()).gap(6.0).padding(10)).header(header))
            .background(Tone::Card);
        Element::with_children(
            Counted {
                paints: Rc::clone(&self.outer_paints),
            },
            vec![page.into()],
        )
    }
}

/// 包在滚动区外面、数自己按区域重画了几次的一层（harness 每帧拿整窗重画核对，那几次不算）。
struct Counted {
    paints: Rc<Cell<u32>>,
}

impl Widget<Notes> for Counted {
    fn merge(&mut self, newer: Box<dyn Widget<Notes>>) -> Change {
        self.paints = crate::newer::<Counted, Notes>(newer).paints;
        Change::NONE
    }

    fn frame(&self) -> Frame {
        Frame {
            width: fill(),
            height: fill(),
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, Notes>, constraints: Constraints) -> Extent {
        let child = cx.children()[0];
        let size = cx.measure(child, constraints);
        cx.place(child, 0.0, 0.0);
        size
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        if painter.clip() != Rect::new(0, 0, WIDTH as i32, HEIGHT as i32) {
            self.paints.set(self.paints.get() + 1);
        }
        painter.clear(cx.bounds, cx.theme.palette.window);
    }
}

fn notes() -> Harness<Notes> {
    let mut harness = Harness::new(Notes::default(), WIDTH, HEIGHT);
    harness.settle();
    harness
}

/// 顶栏的「返回」和各条，按树里的顺序（顶栏在最前）。
fn buttons(harness: &Harness<Notes>) -> Vec<Rect> {
    harness.runtime.bounds_of::<Button<Notes>>(MAIN_WINDOW)
}

fn press(harness: &mut Harness<Notes>, key: Key) {
    harness.send(InputEvent::Key(KeyInput {
        key,
        text: None,
        modifiers: Modifiers::default(),
    }));
    harness.settle();
}

fn center(rect: Rect) -> (f64, f64) {
    (
        f64::from(rect.x + rect.width / 2),
        f64::from(rect.y + rect.height / 2),
    )
}

#[test]
fn content_starts_below_the_header_and_scrolls_under_it() {
    let mut harness = notes();
    let first = buttons(&harness)[1];
    assert_eq!(first.y, HEADER + 10, "第一条排在顶栏下面（加上内容的留白）");
    let mut blitted = 0;
    for _ in 0..3 {
        harness.wheel(100.0, 150.0, 1.0);
        while harness.wants_frame() {
            harness.frame();
            // 挪像素的帧只重画顶栏、它要读的一圈和露出来的那条，不是整页。
            let area: i64 = harness.repainted().rects().iter().map(|r| r.area()).sum();
            if area < i64::from(WIDTH * HEIGHT) / 2 {
                blitted += 1;
            }
        }
    }
    assert!(
        blitted > 10,
        "滚动时应该挪像素、只重画一小块，只有 {blitted} 帧是这样"
    );
    let under = buttons(&harness)
        .into_iter()
        .skip(1)
        .filter(|post| post.y < HEADER && post.bottom() > 0)
        .count();
    assert!(under > 0, "有几条滚到了顶栏底下");
    // 顶栏盖在内容上面：点「返回」点到的是它，不是底下那条。
    let (x, y) = center(buttons(&harness)[0]);
    harness.click(x, y);
    harness.settle();
    assert_eq!(harness.runtime.app().backs, 1);
    assert!(harness.runtime.app().pressed.is_empty());
}

#[test]
fn scrolling_under_the_header_paints_from_the_scroll_area_only() {
    let mut harness = notes();
    harness.runtime.app().outer_paints.set(0);
    harness.wheel(100.0, 150.0, 2.0);
    harness.settle();
    harness.wheel(100.0, 150.0, -1.0);
    harness.settle();
    // 玻璃要读的一圈整个在滚动区里：重画从滚动区画起，外面那层不用画。
    assert_eq!(harness.runtime.app().outer_paints.get(), 0);
}

#[test]
fn the_scrollbar_and_paging_count_only_what_is_below_the_header() {
    let mut harness = notes();
    let thumb = harness.runtime.bounds_of::<Thumb>(MAIN_WINDOW)[0];
    assert!(thumb.y > HEADER, "滑块从顶栏下面开始：{thumb:?}");
    // 「返回」、第一条：焦点在第一条上，翻一页翻的是顶栏下面那段的九成。
    press(&mut harness, Key::Tab);
    press(&mut harness, Key::Tab);
    let before = buttons(&harness)[1].y;
    press(&mut harness, Key::PageDown);
    let page = (f64::from(HEIGHT as i32 - HEADER) * 0.9).round() as i32;
    assert_eq!(before - buttons(&harness)[1].y, page);
}

#[test]
fn a_focused_post_under_the_header_comes_out_below_it_and_the_back_button_does_not_scroll() {
    let mut harness = notes();
    harness.wheel(100.0, 150.0, 1.0);
    harness.settle();
    let scrolled = buttons(&harness)[1];
    assert!(scrolled.y < HEADER, "第一条滚到了顶栏底下：{scrolled:?}");
    // 「返回」在顶栏里一直看得见：拿到焦点时页面不动。
    press(&mut harness, Key::Tab);
    assert_eq!(buttons(&harness)[1], scrolled);
    // 第一条被顶栏压着：滚到顶栏下面露出来。
    press(&mut harness, Key::Tab);
    assert!(
        buttons(&harness)[1].y >= HEADER,
        "{:?}",
        buttons(&harness)[1]
    );
}

#[test]
fn the_hover_of_a_post_under_the_header_stays_out_of_it_and_the_back_button_is_lit_on_the_glass() {
    let mut harness = notes();
    harness.wheel(100.0, 150.0, 1.0);
    harness.settle();
    let half_under = buttons(&harness)
        .into_iter()
        .skip(1)
        .find(|post| post.y < HEADER && post.bottom() > HEADER + 4)
        .expect("有一条一半在顶栏底下");
    harness.send(InputEvent::PointerMoved {
        x: 100.0,
        y: f64::from(HEADER + 2),
    });
    harness.settle();
    let clip = harness
        .runtime
        .glow_clip(MAIN_WINDOW)
        .expect("悬停底在那一条上");
    assert!(
        clip.y >= HEADER,
        "悬停底不画到顶栏里：{clip:?}，那一条 {half_under:?}"
    );
    // 「返回」的悬停底画在玻璃上面，看得出来。
    let back = buttons(&harness)[0];
    let spot = (back.x + 3, back.y + 3);
    let unlit = harness.pixel(spot.0, spot.1);
    let (x, y) = center(back);
    harness.send(InputEvent::PointerMoved { x, y });
    harness.settle();
    assert_ne!(harness.pixel(spot.0, spot.1), unlit, "「返回」被悬停底垫着");
}
