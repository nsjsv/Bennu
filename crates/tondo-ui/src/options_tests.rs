//! 下拉框的选项多时：菜单不铺满窗口，在菜单里滚，打开时选着的那项在中间、高亮，键盘选到看不见的滚过去；
//! 滚轮只滚菜单，后面的页面不动。每一帧照样核对窗口和弹出面（见 [`super::harness`]）。

use tondo::{Application, InputEvent, Key, KeyInput, Modifiers, Popup};

use super::harness::Harness;
use crate::{column, scroll, select, space, App, Element, Select, WindowId, MAIN_WINDOW};

const WIDTH: u32 = 400;
const HEIGHT: u32 = 600;
const ROW: f64 = 34.0;
const PADDING: f64 = 6.0;

/// 能滚的一页：上面一个 60 项的下拉框，下面一个 3 项的，再下面撑长。
struct Form {
    long: usize,
    short: usize,
}

impl App for Form {
    fn view(&self, _window: WindowId) -> Element<Self> {
        scroll(column![
            select((0..60).map(|index| format!("选项 {index}")), self.long)
                .on_select(|app: &mut Form, index| app.long = index)
                .width(200.0),
            select(["甲", "乙", "丙"], self.short)
                .on_select(|app: &mut Form, index| app.short = index)
                .width(200.0),
            space(0, 1000),
        ])
        .into()
    }
}

fn form() -> Harness<Form> {
    let mut harness = Harness::new(Form { long: 45, short: 0 }, WIDTH, HEIGHT);
    harness.settle();
    harness
}

/// 点开第 `index` 个下拉框，拿回它的菜单。
fn open(harness: &mut Harness<Form>, index: usize) -> Popup {
    let field = harness.runtime.bounds_of::<Select<Form>>(MAIN_WINDOW)[index];
    let (x, y) = (
        f64::from(field.x + field.width / 2),
        f64::from(field.y + field.height / 2),
    );
    harness.point_at(None, x, y);
    harness.click(x, y);
    harness.settle();
    let popups = harness.runtime.popups(MAIN_WINDOW);
    let [menu] = popups.as_slice() else {
        panic!("开着一块菜单：{popups:?}");
    };
    menu.clone()
}

/// 页面滚到哪了：第一个下拉框的顶。
fn page_top(harness: &Harness<Form>) -> i32 {
    harness.runtime.bounds_of::<Select<Form>>(MAIN_WINDOW)[0].y
}

/// 在菜单上 `y`（相对菜单本身的顶）那里点一下，菜单收起，返回长下拉框选着第几项。
fn pick(harness: &mut Harness<Form>, menu: &Popup, y: f64) -> usize {
    let (x, y) = (f64::from(menu.body.x) + 40.0, f64::from(menu.body.y) + y);
    harness.point_at(Some(menu.id), x, y);
    harness.click(x, y);
    harness.settle();
    assert!(harness.runtime.popups(MAIN_WINDOW).is_empty());
    harness.runtime.app().long
}

#[test]
fn a_long_list_opens_short_with_the_chosen_option_in_the_middle() {
    let mut harness = form();
    let menu = open(&mut harness, 0);
    let height = f64::from(menu.body.height);
    // 窗口放得下 600 也只开 400 高。
    assert_eq!(height, 400.0, "{menu:?}");
    assert_eq!(pick(&mut harness, &menu, height / 2.0), 45);
}

#[test]
fn the_wheel_scrolls_the_menu_and_never_the_page_behind() {
    let mut harness = form();
    let menu = open(&mut harness, 0);
    let middle = f64::from(menu.body.height) / 2.0;
    let before = page_top(&harness);
    // 指针停在菜单正中往下滚：中间那行换成后面的，高亮跟着换，后面的页面不动。
    let (x, y) = (
        f64::from(menu.body.x) + 40.0,
        f64::from(menu.body.y) + middle,
    );
    harness.point_at(Some(menu.id), x, y);
    harness.wheel(x, y, 1.0);
    harness.settle();
    assert_eq!(page_top(&harness), before);
    // 菜单开着时在窗口上滚也不动页面。
    harness.point_at(None, 300.0, 200.0);
    harness.wheel(300.0, 200.0, 3.0);
    harness.settle();
    assert_eq!(page_top(&harness), before);
    assert_eq!(harness.runtime.popups(MAIN_WINDOW).len(), 1);
    assert_eq!(pick(&mut harness, &menu, middle), 48);
    // 放得下的短菜单上滚也不往后交。
    let menu = open(&mut harness, 1);
    let (x, y) = (f64::from(menu.body.x) + 40.0, f64::from(menu.body.y) + 20.0);
    harness.point_at(Some(menu.id), x, y);
    harness.wheel(x, y, 3.0);
    harness.settle();
    assert_eq!(page_top(&harness), before);
}

#[test]
fn choosing_with_keys_past_the_last_shown_option_scrolls_it_into_view() {
    let mut harness = form();
    let menu = open(&mut harness, 0);
    let height = f64::from(menu.body.height);
    // 打开时高亮在选着的第 45 项上：往下按 14 下到最后一项，滚到它贴着菜单底露出来。
    for _ in 0..14 {
        harness.send(InputEvent::Key(KeyInput {
            key: Key::Down,
            text: None,
            modifiers: Modifiers::default(),
        }));
    }
    harness.settle();
    assert_eq!(pick(&mut harness, &menu, height - PADDING - ROW / 2.0), 59);
}

/// 菜单里的高光从开它的下拉框那里分出来：下拉框开着菜单时一直被窗口的悬停底包着；打开时高光从它那里进到
/// 菜单、落在选着的那一项上；指到别的选项滑过去；离开选项回到下拉框那里。
#[test]
fn the_menu_highlight_splits_off_the_ringed_dropdown() {
    let mut harness = form();
    let field = harness.runtime.bounds_of::<Select<Form>>(MAIN_WINDOW)[0];
    let ring = field.inset(-7);
    let (x, y) = (
        f64::from(field.x + field.width / 2),
        f64::from(field.y + field.height / 2),
    );
    harness.point_at(None, x, y);
    harness.settle();
    assert_eq!(harness.runtime.glow_rects(MAIN_WINDOW)[1], Some(ring));
    harness.click(x, y);
    // 菜单摆好以后高光才从下拉框那里出来，一路往下落到选着的那一项：中间那几行（这一列的中间）被它扫过。
    let mut entered = false;
    for _ in 0..60 {
        harness.frame();
        let popups = harness.runtime.popups(MAIN_WINDOW);
        let Some(menu) = popups.first() else {
            continue;
        };
        let middle = menu.body.x + menu.body.width / 2;
        let side = menu.body.right() - 30;
        let center = f64::from(menu.body.y) + f64::from(menu.body.height) / 2.0;
        entered |= (2..=4).any(|above| {
            let y = (center - f64::from(above) * ROW) as i32;
            harness.popup_pixel(menu.id, middle, y) != harness.popup_pixel(menu.id, side, y)
        });
    }
    assert!(entered, "从上面下拉框那里进来");
    harness.settle();
    let menu = harness.runtime.popups(MAIN_WINDOW)[0].clone();
    let middle = menu.body.x + menu.body.width / 2;
    let row = |offset: f64| {
        (f64::from(menu.body.y) + f64::from(menu.body.height) / 2.0 + offset * ROW) as i32
    };
    let plain = harness.popup_pixel(menu.id, middle, row(-3.0));
    let lit = |harness: &Harness<Form>, offset: f64| {
        harness.popup_pixel(menu.id, middle, row(offset)) != plain
    };
    assert!(lit(&harness, 0.0), "落在选着的那一项上");
    // 指进菜单：下拉框还包着，高光滑到指着的那一项，选着的那一项不再亮。
    harness.point_at(Some(menu.id), f64::from(middle), f64::from(row(3.0)));
    let mut swept = false;
    for _ in 0..30 {
        harness.frame();
        swept |= lit(&harness, 1.0) || lit(&harness, 2.0);
    }
    harness.settle();
    assert!(swept, "滑过中间那两行");
    assert!(lit(&harness, 3.0) && !lit(&harness, 0.0));
    assert_eq!(harness.runtime.glow_rects(MAIN_WINDOW)[1], Some(ring));
    // 指针移出选项：高光回到下拉框那里，菜单里不亮了，下拉框还包着。
    harness.point_at(None, 390.0, 590.0);
    harness.settle();
    assert!(!lit(&harness, 3.0) && !lit(&harness, 0.0));
    assert_eq!(harness.runtime.glow_rects(MAIN_WINDOW)[1], Some(ring));
}
