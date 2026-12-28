//! 侧栏一组里除了项的几样：小标题右边的控件能按、按了不换选中的项；项下面的灰字占一行、选不了，后面的组跟着往下让；
//! 应用自己画的行也占一行，点它是它自己的事，不换选中的项。
//! 每一帧照样核对两条不变量（见 [`super::harness`]）。

use super::harness::Harness;
use crate::widgets::icon::IconView;
use crate::{
    icon, icon_button, item, nav, nav_entry, text, App, Element, Icon, Presence, WindowId,
    MAIN_WINDOW, NAV_ICON,
};

const WIDTH: u32 = 240;
/// 和导航里的尺寸一样（逻辑像素，测试窗口缩放是 1）：顶上留的、小标题、一行、行间、组间、图标离左边。
const TOP: f64 = 4.0;
const CAPTION: f64 = 30.0;
const ROW: f64 = 40.0;
const ROW_GAP: f64 = 2.0;
const GROUP_GAP: f64 = 10.0;
const INSET: f64 = 16.0;

#[derive(Default)]
struct Side {
    place: u32,
    added: u32,
    noted: bool,
    /// 第一组项下面有一行应用自己画的；点了几下。
    drawn: bool,
    pressed: u32,
}

impl App for Side {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let mut side = nav(self.place)
            .section("网络", [("局域网", Icon::Home, 0)])
            .section_action(icon_button(Icon::Plus).on_press(|app: &mut Side| app.added += 1));
        if self.noted {
            side = side.section_note("还没有保存的连接");
        }
        if self.drawn {
            side = side.section_row(item(text("工作")).on_press(|app: &mut Side| app.pressed += 1));
        }
        side.section("设备", [("U 盘", Icon::Usb, 1)])
            .on_select(|app: &mut Side, place| app.place = place)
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

struct Folders {
    place: u32,
    presence: Presence,
}

impl App for Folders {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let games = nav_entry("游戏", Icon::Home, 1)
            .picture(icon(Icon::Usb).size(NAV_ICON))
            .presence(self.presence);
        nav(self.place)
            .section("收藏", [games])
            .on_select(|app: &mut Folders, place| app.place = place)
            .width(WIDTH as f32)
            .into()
    }
}

/// 应用自己画的正好占图标那一格，按在它上面也是选这一项；忙着时换成转圈，忙完还是它。
#[test]
fn a_picture_takes_the_place_of_the_icon() {
    let app = Folders {
        place: 0,
        presence: Presence::Here,
    };
    let mut harness = Harness::new(app, WIDTH, 300);
    harness.settle();
    let pictures = |harness: &Harness<Folders>| harness.runtime.bounds_of::<IconView>(MAIN_WINDOW);
    let row = TOP + CAPTION + ROW / 2.0;
    let side = NAV_ICON as i32;
    let slot = tondo::Rect::new(INSET as i32, row as i32 - side / 2, side, side);
    assert_eq!(pictures(&harness), [slot]);

    harness.click(INSET + f64::from(NAV_ICON) / 2.0, row);
    harness.settle();
    assert_eq!(harness.runtime.app().place, 1);

    for (presence, shown) in [(Presence::Busy, 0), (Presence::Here, 1)] {
        harness.change(|app| app.presence = presence);
        // 转圈一直在动，不等它停。
        harness.frame();
        assert_eq!(pictures(&harness).len(), shown, "{presence:?}");
    }
}
