//! 侧栏一组里除了项的几样：小标题右边的控件能按、按了不换选中的项；项下面的灰字占一行、选不了，后面的组跟着往下让；
//! 应用自己画的行也占一行，点它是它自己的事，不换选中的项。
//! 每一帧照样核对两条不变量（见 [`super::harness`]）。

use tondo::{InputEvent, PointerButton};

use super::harness::Harness;
use crate::{icon_button, item, nav, text, App, Element, Icon, WindowId};

const WIDTH: u32 = 240;
/// 和导航里的尺寸一样（逻辑像素，测试窗口缩放是 1）：顶上留的、小标题、一行、行间、组间。
const TOP: f64 = 4.0;
const CAPTION: f64 = 30.0;
const ROW: f64 = 40.0;
const ROW_GAP: f64 = 2.0;
const GROUP_GAP: f64 = 10.0;

#[derive(Default)]
struct Side {
    place: u32,
    added: u32,
    noted: bool,
    /// 第一组项下面有一行应用自己画的；点了几下。
    drawn: bool,
    pressed: u32,
    /// 第一组点小标题收起；收着时一项都不列。
    folded: bool,
    /// 各组拖成了什么先后。
    arranged: Vec<usize>,
}

impl App for Side {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let listed = [("局域网", Icon::Home, 0)];
        let listed = listed.into_iter().filter(|_| !self.folded);
        let mut side = nav(self.place)
            .section("网络", listed)
            .section_folds(!self.folded, |app: &mut Side| app.folded = !app.folded)
            .section_action(icon_button(Icon::Plus).on_press(|app: &mut Side| app.added += 1));
        if self.noted {
            side = side.section_note("还没有保存的连接");
        }
        if self.drawn {
            side = side.section_row(item(text("工作")).on_press(|app: &mut Side| app.pressed += 1));
        }
        side.section("设备", [("U 盘", Icon::Usb, 1)])
            .on_select(|app: &mut Side, place| app.place = place)
            .on_arrange_sections(|app: &mut Side, order| app.arranged = order)
            .width(WIDTH as f32)
            .into()
    }
}

fn side(noted: bool) -> Harness<Side> {
    let mut harness = Harness::new(
        Side {
            noted,
            ..Side::default()
        },
        WIDTH,
        300,
    );
    harness.settle();
    harness
}

/// 第二组那一项的中间（第一组一项，下面有没有一行灰字）。
fn second_item(noted: bool) -> f64 {
    let notes = if noted { ROW + ROW_GAP } else { 0.0 };
    TOP + CAPTION + ROW + ROW_GAP + notes + GROUP_GAP + CAPTION + ROW / 2.0
}

#[test]
fn the_button_beside_a_caption_presses_without_choosing_an_item() {
    let mut harness = side(false);
    // 按钮贴着小标题那一条的右边。
    harness.click(f64::from(WIDTH) - 20.0, TOP + CAPTION / 2.0);
    harness.settle();
    assert_eq!(harness.runtime.app().added, 1, "按到了小标题旁的按钮");
    assert_eq!(harness.runtime.app().place, 0, "选中的项没换");
}

#[test]
fn a_note_takes_a_row_that_cannot_be_chosen_and_pushes_the_next_group_down() {
    let mut harness = side(true);
    // 灰字那一行：在第一组的项下面。
    harness.click(40.0, TOP + CAPTION + ROW + ROW_GAP + ROW / 2.0);
    harness.settle();
    assert_eq!(harness.runtime.app().place, 0, "灰字选不了");
    harness.click(40.0, second_item(true));
    harness.settle();
    assert_eq!(harness.runtime.app().place, 1, "第二组的项让到灰字下面");

    // 没有灰字时第二组的项就在灰字那一行原来的地方往上。
    let mut harness = side(false);
    harness.click(40.0, second_item(false));
    harness.settle();
    assert_eq!(harness.runtime.app().place, 1);
}

#[test]
fn a_drawn_row_takes_a_row_presses_by_itself_and_pushes_the_next_group_down() {
    let mut harness = Harness::new(
        Side {
            drawn: true,
            ..Side::default()
        },
        WIDTH,
        300,
    );
    harness.settle();
    harness.click(40.0, TOP + CAPTION + ROW + ROW_GAP + ROW / 2.0);
    harness.settle();
    assert_eq!(harness.runtime.app().pressed, 1, "点到了自己画的那一行");
    assert_eq!(harness.runtime.app().place, 0, "选中的项没换");
    // 和一行灰字一样让出一行。
    harness.click(40.0, second_item(true));
    harness.settle();
    assert_eq!(harness.runtime.app().place, 1, "第二组的项让到那一行下面");
}

/// 点小标题哪里都行（字上、后面的空白）；按着拖还是换组的先后，不收起；旁边的按钮还是它自己的。
#[test]
fn pressing_a_caption_folds_its_group_and_dragging_it_still_moves_the_group() {
    let mut harness = side(false);
    let caption = TOP + CAPTION / 2.0;
    for (x, folded) in [(24.0, true), (120.0, false), (120.0, true)] {
        harness.click(x, caption);
        harness.settle();
        assert_eq!(harness.runtime.app().folded, folded);
    }
    // 收着时第二组跟着上来：小标题紧接在第一组的小标题下面。
    harness.click(40.0, TOP + CAPTION + GROUP_GAP + CAPTION + ROW / 2.0);
    harness.settle();
    assert_eq!(harness.runtime.app().place, 1);

    let (x, button) = (24.0, PointerButton::Primary);
    harness.send(InputEvent::PointerMoved { x, y: caption });
    harness.send(InputEvent::PointerPressed {
        x,
        y: caption,
        button,
    });
    for y in [caption + 45.0, caption + 90.0] {
        harness.send(InputEvent::PointerMoved { x, y });
        harness.frame();
    }
    harness.send(InputEvent::PointerReleased {
        x,
        y: caption + 90.0,
        button,
    });
    harness.settle();
    assert_eq!(harness.runtime.app().arranged, [1, 0]);
    assert!(harness.runtime.app().folded, "拖了不算点");
}
