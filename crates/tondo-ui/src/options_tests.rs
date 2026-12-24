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

/// 指针停在菜单里不动、滚轮滚过好几行：每一帧高光都在指针下面那一行上，不追着滑（2026-12-14 用户：「滚动画面
/// 高亮会错位」）。
#[test]
fn the_menu_highlight_stays_under_a_still_pointer_while_it_scrolls() {
    let mut harness = form();
    let menu = open(&mut harness, 0);
    let middle = f64::from(menu.body.height) / 2.0;
    let (x, y) = (
        f64::from(menu.body.x) + 40.0,
        f64::from(menu.body.y) + middle,
    );
    harness.point_at(Some(menu.id), x, y);
    harness.settle();
    let still = harness
        .runtime
        .menu_glow_rect(MAIN_WINDOW)
        .expect("指着一行");
    assert!(still.contains(40.0, middle), "{still:?}");
    harness.wheel(x, y, 2.0);
    let mut frames = 0;
    while harness.wants_frame() && frames < 240 {
        harness.frame();
        frames += 1;
        let lit = harness
            .runtime
            .menu_glow_rect(MAIN_WINDOW)
            .expect("指着一行");
        assert!(
            lit.contains(40.0, middle) && lit.height == still.height,
            "第 {frames} 帧：{lit:?}"
        );
    }
    assert!(frames > 5, "滚了好几帧");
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

/// 选项多时直接打字跳到以它开头的那一项，回车选它；跳到看不见的地方滚过去。
#[test]
fn typing_jumps_to_the_option_that_starts_with_it() {
    let mut harness = form();
    open(&mut harness, 0);
    let typed = |harness: &mut Harness<Form>, text: &str| {
        harness.send(InputEvent::Key(KeyInput {
            key: Key::Other,
            text: Some(text.into()),
            modifiers: Modifiers::default(),
        }));
        harness.settle();
    };
    // 「选项 1」开头的从高亮的「选项 45」往后找，下一个是「选项 1」（转回头）；接着打「2」是「选项 12」。
    for text in ["选", "项", " ", "1", "2"] {
        typed(&mut harness, text);
    }
    harness.send(InputEvent::Key(KeyInput {
        key: Key::Enter,
        text: None,
        modifiers: Modifiers::default(),
    }));
    harness.settle();
    assert_eq!(harness.runtime.app().long, 12);
}

/// 点在下拉框右边开菜单：高光从按下的地方（右边）出来往下飞，不是从整个框那里一起下来（2026-12-14 用户：「我希望
/// 可以从鼠标点击的位置飞出，我看目前是固定位置飞出」）。
#[test]
fn the_menu_highlight_comes_out_where_the_dropdown_was_clicked() {
    let mut harness = form();
    let field = harness.runtime.bounds_of::<Select<Form>>(MAIN_WINDOW)[0];
    let (x, y) = (
        f64::from(field.right() - 16),
        f64::from(field.y + field.height / 2),
    );
    harness.point_at(None, x, y);
    harness.settle();
    harness.click(x, y);
    // 菜单摆好以后高光头一回出现的那一帧：在按下的那一边（菜单的右边），不在整个框的正中。
    let mut first = None;
    for _ in 0..60 {
        harness.frame();
        let popups = harness.runtime.popups(MAIN_WINDOW);
        let (Some(menu), Some(glow)) =
            (popups.first(), harness.runtime.menu_glow_rect(MAIN_WINDOW))
        else {
            continue;
        };
        first = Some((menu.anchor, glow));
        break;
    }
    // 高光按菜单本身的左上角算，菜单的左边贴着框的左边。
    let (anchor, glow) = first.expect("菜单里有高光");
    let clicked = x as i32 - anchor.x;
    let middle = field.x + field.width / 2 - anchor.x;
    let center = glow.x + glow.width / 2;
    assert!(
        (center - clicked).abs() < (center - middle).abs(),
        "从按下的地方 {clicked} 出来，不是框的正中 {middle}：{glow:?}"
    );
    assert!(
        glow.y < 0,
        "从上面的框那里出来，不是凭空出现在菜单里：{glow:?}"
    );
}

/// 菜单里也一样：指针在不能点的地方（左边的空白）上挪着时高亮停在原来那一项上等，停下才回到下拉框那里。
#[test]
fn the_menu_highlight_waits_while_the_pointer_crosses_blank_space() {
    let mut harness = form();
    let menu = open(&mut harness, 0);
    let y = f64::from(menu.body.y) + f64::from(menu.body.height) / 2.0;
    harness.point_at(Some(menu.id), f64::from(menu.body.x) + 40.0, y);
    harness.settle();
    let lit = harness.runtime.menu_glow_rect(MAIN_WINDOW);
    assert!(lit.is_some(), "高亮在指着的那一项上");
    for step in 0..12 {
        let x = f64::from(menu.body.x) + 2.0;
        harness.point_at(Some(menu.id), x, y + f64::from(step % 6) * 10.0);
        harness.frames(3);
        assert_eq!(
            harness.runtime.menu_glow_rect(MAIN_WINDOW),
            lit,
            "挪着的时候停在那一项上等"
        );
    }
    harness.settle();
    assert_ne!(
        harness.runtime.menu_glow_rect(MAIN_WINDOW),
        lit,
        "停下以后回去"
    );
}
