//! 键盘操作：Tab 在能操作的控件之间走（侧栏只停选中的那一项），空格、回车按显着焦点的那个，方向键调分段、
//! 滑块、在侧栏里换项；焦点显出来时窗口那一块悬停底挪过去，挪到滚出去的控件上时滚过去；指针一按、一挪到别的
//! 控件上就藏起来。每一帧照样核对按区域画的和整窗重画的一样（见 [`super::harness`]）。

use tondo::{InputEvent, Key, KeyInput, Modifiers, Rect};

use super::harness::Harness;
use crate::{
    button, column, container, dialog, fill, item, nav, row, scroll, segmented, slider, switch,
    text, App, Button, Choice, Element, Icon, Item, Segmented, WindowId, MAIN_WINDOW,
};

const WIDTH: u32 = 640;
const HEIGHT: u32 = 420;

/// 左边四项的侧栏，右边一页：按钮、开关、分段、滑块，下面一长串能点的行（最后一行滚在外面）。
#[derive(Default)]
struct Panel {
    place: usize,
    pressed: u32,
    on: bool,
    mode: usize,
    level: f64,
    rows: Vec<usize>,
    asking: bool,
    confirmed: u32,
    canceled: u32,
}

impl App for Panel {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let mut rows: Vec<Element<Self>> = vec![
            button("确定")
                .on_press(|app: &mut Panel| app.pressed += 1)
                .into(),
            switch("开关", self.on)
                .on_toggle(|app: &mut Panel, on| app.on = on)
                .width(200.0)
                .into(),
            segmented(["甲", "乙", "丙"], self.mode)
                .on_select(|app: &mut Panel, mode| app.mode = mode)
                .width(240.0)
                .into(),
            slider(0.0..=1.0, self.level)
                .on_change(|app: &mut Panel, level| app.level = level)
                .into(),
        ];
        rows.extend((0..20).map(|index| {
            item(
                container(text(format!("行 {index}")))
                    .width(fill())
                    .height(40.0),
            )
            .on_press(move |app: &mut Panel| app.rows.push(index))
            .into()
        }));
        let confirm = column![
            text("确定吗？"),
            row![
                button("取消").on_press(|app: &mut Panel| {
                    app.canceled += 1;
                    app.asking = false;
                }),
                button("好").on_press(|app: &mut Panel| {
                    app.confirmed += 1;
                    app.asking = false;
                }),
            ]
            .gap(8.0),
        ];
        let entries = (0..4).map(|index| (format!("第 {index} 项"), Icon::Home, index));
        let side = nav(self.place)
            .section("", entries)
            .on_select(|app: &mut Panel, place| app.place = place)
            .width(200.0);
        column![
            row![side, scroll(column(rows).gap(4.0).padding(8))],
            dialog(self.asking.then(|| confirm.into()))
                .on_dismiss(|app: &mut Panel| app.asking = false)
                .on_confirm(|app: &mut Panel| {
                    app.confirmed += 1;
                    app.asking = false;
                }),
        ]
        .into()
    }
}

fn panel() -> Harness<Panel> {
    let mut harness = Harness::new(Panel::default(), WIDTH, HEIGHT);
    harness.settle();
    harness
}

fn press(harness: &mut Harness<Panel>, key: Key, text: Option<&str>, shift: bool) {
    harness.send(InputEvent::Key(KeyInput {
        key,
        text: text.map(str::to_owned),
        modifiers: Modifiers {
            shift,
            ..Modifiers::default()
        },
    }));
    harness.settle();
}

fn tab(harness: &mut Harness<Panel>) {
    press(harness, Key::Tab, None, false);
}

fn key(harness: &mut Harness<Panel>, key: Key) {
    press(harness, key, None, false);
}

fn space(harness: &mut Harness<Panel>) {
    press(harness, Key::Other, Some(" "), false);
}

/// 跑出去的那一块悬停底、侧栏那一块现在画在哪。
fn roam(harness: &Harness<Panel>) -> Option<Rect> {
    harness.runtime.glow_rects(MAIN_WINDOW)[1]
}

fn park(harness: &Harness<Panel>) -> Option<Rect> {
    harness.runtime.glow_rects(MAIN_WINDOW)[0]
}

fn bounds<W: 'static>(harness: &Harness<Panel>) -> Vec<Rect> {
    harness.runtime.bounds_of::<W>(MAIN_WINDOW)
}

fn contains(outer: Rect, inner: Rect) -> bool {
    outer.x <= inner.x
        && outer.y <= inner.y
        && outer.right() >= inner.right()
        && outer.bottom() >= inner.bottom()
}

#[test]
fn tab_walks_the_controls_and_space_or_enter_presses_the_one_shown() {
    let mut harness = panel();
    // 头一下停在侧栏选中的那一项上（一组只占一个位置），再往后是页里的按钮。
    tab(&mut harness);
    let side = harness
        .runtime
        .shown_focus_bounds(MAIN_WINDOW)
        .expect("焦点显着");
    assert!(side.right() <= 200, "在侧栏里：{side:?}");
    tab(&mut harness);
    let button = bounds::<Button<Panel>>(&harness)[0];
    assert_eq!(
        harness.runtime.shown_focus_bounds(MAIN_WINDOW),
        Some(button)
    );
    space(&mut harness);
    key(&mut harness, Key::Enter);
    assert_eq!(harness.runtime.app().pressed, 2, "空格、回车各按一下");
    tab(&mut harness);
    space(&mut harness);
    assert!(harness.runtime.app().on, "空格拨开关");
    tab(&mut harness);
    key(&mut harness, Key::Right);
    key(&mut harness, Key::Right);
    key(&mut harness, Key::Right);
    assert_eq!(harness.runtime.app().mode, 2, "右键一段段换，到头不动");
    key(&mut harness, Key::Home);
    assert_eq!(harness.runtime.app().mode, 0);
    tab(&mut harness);
    key(&mut harness, Key::Right);
    let level = harness.runtime.app().level;
    assert!(level > 0.0 && level < 0.2, "右键走一小步：{level}");
    key(&mut harness, Key::End);
    assert_eq!(harness.runtime.app().level, 1.0);
    // Shift+Tab 往回。
    press(&mut harness, Key::Tab, None, true);
    let segments = bounds::<Segmented<Panel>>(&harness)[0];
    assert_eq!(
        harness.runtime.shown_focus_bounds(MAIN_WINDOW),
        Some(segments)
    );
}

#[test]
fn the_glow_moves_to_the_focus_and_the_pointer_takes_it_back() {
    let mut harness = panel();
    tab(&mut harness);
    tab(&mut harness);
    let button = bounds::<Button<Panel>>(&harness)[0];
    let ring = roam(&harness).expect("悬停底挪到了按钮上");
    assert!(
        contains(ring, button),
        "包着按钮的那一圈：{ring:?} 对 {button:?}"
    );
    // 指针挪到一行上：悬停底跟回指针，焦点的样子藏起来，空格不再按按钮。
    let row = bounds::<Item<Panel>>(&harness)[0];
    harness.point_at(
        None,
        f64::from(row.x + 20),
        f64::from(row.y + row.height / 2),
    );
    harness.settle();
    assert_eq!(harness.runtime.shown_focus_bounds(MAIN_WINDOW), None);
    let lit = roam(&harness).expect("垫在行上");
    assert!(lit.intersects(row) && !lit.intersects(button));
    space(&mut harness);
    assert_eq!(harness.runtime.app().pressed, 0);
    // 再按 Tab 又显出来，挪到下一个。
    tab(&mut harness);
    let switch = bounds::<Choice<Panel>>(&harness)[0];
    assert_eq!(
        harness.runtime.shown_focus_bounds(MAIN_WINDOW),
        Some(switch)
    );
}

#[test]
fn arrows_in_the_sidebar_choose_the_next_item_and_take_the_focus_along() {
    let mut harness = panel();
    tab(&mut harness);
    let first = park(&harness).expect("侧栏那一块");
    key(&mut harness, Key::Down);
    key(&mut harness, Key::Down);
    assert_eq!(harness.runtime.app().place, 2);
    let moved = park(&harness).expect("侧栏那一块");
    assert!(moved.y > first.y, "侧栏那一块跟着选中的项往下走");
    key(&mut harness, Key::End);
    assert_eq!(harness.runtime.app().place, 3);
    key(&mut harness, Key::Down);
    assert_eq!(harness.runtime.app().place, 3, "到头不动");
    key(&mut harness, Key::Up);
    assert_eq!(harness.runtime.app().place, 2);
    // Tab 离开侧栏到页里的按钮；Shift+Tab 回到侧栏选中的那一项（不是第一项）。
    tab(&mut harness);
    press(&mut harness, Key::Tab, None, true);
    key(&mut harness, Key::Up);
    assert_eq!(harness.runtime.app().place, 1);
}

#[test]
fn tabbing_onto_a_control_scrolled_away_brings_it_into_view() {
    let mut harness = panel();
    let page = bounds::<crate::Scroll<Panel>>(&harness)[0];
    // 侧栏、按钮、开关、分段、滑块，然后一行行往下。
    for _ in 0..(5 + 15) {
        tab(&mut harness);
    }
    let focused = harness
        .runtime
        .shown_focus_bounds(MAIN_WINDOW)
        .expect("焦点显着");
    assert!(
        contains(page, focused),
        "滚到看得见：{focused:?} 在 {page:?} 里"
    );
    space(&mut harness);
    assert_eq!(harness.runtime.app().rows, vec![14]);
    // 翻页键在页里没人用：页往上翻回去。
    key(&mut harness, Key::Home);
    let first = bounds::<Button<Panel>>(&harness)[0];
    assert!(contains(page, first), "Home 回到顶上");
}

#[test]
fn enter_confirms_the_dialog_until_a_button_in_it_is_shown_focused() {
    let mut harness = panel();
    harness.change(|app| app.asking = true);
    harness.settle();
    key(&mut harness, Key::Enter);
    assert_eq!(
        harness.runtime.app().confirmed,
        1,
        "没用键盘挪过焦点：回车是确定"
    );
    harness.change(|app| app.asking = true);
    harness.settle();
    // 开的时候焦点悄悄落在框里头一个「取消」上；用 Tab 转一圈回到它上面，显出来以后回车按它。
    tab(&mut harness);
    tab(&mut harness);
    key(&mut harness, Key::Enter);
    let app = harness.runtime.app();
    assert_eq!((app.confirmed, app.canceled), (1, 1));
}
