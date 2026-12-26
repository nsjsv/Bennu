//! 下拉菜单、悬停提示、通知：浮在上面、按时出现和收起、菜单外面按一下只收起菜单。每一帧照样
//! 核对两条不变量（见 [`super::harness`]）。

use std::time::Duration;

use tondo::{Application, InputEvent, Key, KeyInput, Modifiers};

use super::harness::Harness;
use crate::{
    button, column, icon_button, select, toast, tooltip, App, Element, Icon, Toast, WindowId,
    MAIN_WINDOW,
};

#[derive(Default)]
struct Toolbar {
    sort: usize,
    clicks: u32,
    notice: bool,
    undone: bool,
}

impl App for Toolbar {
    fn view(&self, _window: WindowId) -> Element<Self> {
        column![
            select(["名称", "大小", "修改时间", "类型"], self.sort)
                .on_select(|app: &mut Toolbar, index| app.sort = index),
            button("复制").on_press(|app: &mut Toolbar| {
                app.clicks += 1;
                app.notice = true;
            }),
            tooltip(
                icon_button(Icon::Plus).on_press(|_: &mut Toolbar| {}),
                "新建"
            ),
            tooltip(
                icon_button(Icon::Trash).on_press(|_: &mut Toolbar| {}),
                "删除"
            ),
            toast("已复制 3 个文件", self.notice)
                .action("撤销", |app: &mut Toolbar| app.undone = true)
                .on_timeout(|app: &mut Toolbar| app.notice = false),
        ]
        .gap(10.0)
        .padding(16)
        .into()
    }
}

const WIDTH: u32 = 400;
const HEIGHT: u32 = 360;

fn bounds_of(harness: &Harness<Toolbar>, index: usize) -> tondo::Rect {
    let tree = &harness.tree();
    let root = tree.hit(crate::tree::Surface::Window, 1.0, 1.0)[0];
    tree.bounds(tree.children(root)[index])
}

fn center(rect: tondo::Rect) -> (f64, f64) {
    (
        f64::from(rect.x) + f64::from(rect.width) / 2.0,
        f64::from(rect.y) + f64::from(rect.height) / 2.0,
    )
}

#[test]
fn picking_from_the_menu_selects_and_closes_it() {
    let mut harness = Harness::new(Toolbar::default(), WIDTH, HEIGHT);
    harness.settle();
    let field = bounds_of(&harness, 0);
    let (x, y) = center(field);
    harness.click(x, y);
    harness.settle();
    // 菜单是自己一块弹出的面：贴着框往下弹，至少和框一样宽。
    let popups = harness.runtime.popups(MAIN_WINDOW);
    let [menu] = popups.as_slice() else {
        panic!("开着一块菜单：{popups:?}");
    };
    assert_eq!(
        (menu.parent, menu.anchor, menu.side),
        (None, field, tondo::PopupSide::Below)
    );
    assert!(menu.body.width >= field.width);
    // 指针到菜单的面上点第三项。
    let third = f64::from(menu.body.y) + 6.0 + 34.0 * 2.5;
    let item_x = f64::from(menu.body.x) + 40.0;
    harness.point_at(Some(menu.id), item_x, third);
    harness.click(item_x, third);
    harness.settle();
    assert_eq!(harness.runtime.app().sort, 2);
    assert_eq!(harness.runtime.app().clicks, 0);
    assert!(harness.runtime.popups(MAIN_WINDOW).is_empty(), "选完收起");
    assert!(!harness.wants_frame());
}

#[test]
fn pressing_outside_or_escape_only_closes_the_menu() {
    let mut harness = Harness::new(Toolbar::default(), WIDTH, HEIGHT);
    harness.settle();
    let (x, y) = center(bounds_of(&harness, 0));
    harness.click(x, y);
    harness.settle();
    assert!(harness.tree().open_menu().is_some());
    // 在窗口上按一下（正好按在「复制」上）只是收起菜单，不点到按钮。
    let (copy_x, copy_y) = center(bounds_of(&harness, 1));
    harness.click(copy_x, copy_y);
    harness.settle();
    assert!(harness.tree().open_menu().is_none());
    assert_eq!(harness.runtime.app().clicks, 0);
    harness.click(x, y);
    harness.settle();
    harness.send(InputEvent::Key(KeyInput {
        key: Key::Escape,
        text: None,
        modifiers: Modifiers::default(),
    }));
    harness.settle();
    assert!(harness.tree().open_menu().is_none());
    assert_eq!(harness.runtime.app().clicks, 0);
}

#[test]
fn a_tooltip_waits_half_a_second_and_leaves_with_the_pointer() {
    let mut harness = Harness::new(Toolbar::default(), WIDTH, HEIGHT);
    harness.settle();
    let (x, y) = center(bounds_of(&harness, 2));
    harness.send(InputEvent::PointerMoved { x, y });
    let wake = harness
        .runtime
        .next_wakeup(MAIN_WINDOW)
        .expect("等着出提示");
    assert!(
        wake >= harness.now + Duration::from_millis(500),
        "不是马上出"
    );
    // 按钮的悬停淡入那几帧里，到点之前不出。
    while harness.wants_frame() && harness.now < wake {
        harness.frame();
        assert_eq!(bubbles(&harness), 0);
    }
    if harness.runtime.next_wakeup(MAIN_WINDOW).is_some() {
        harness.wait_for_wakeup();
    }
    harness.settle();
    assert_eq!(bubbles(&harness), 1);
    harness.send(InputEvent::PointerMoved {
        x: 5.0,
        y: f64::from(HEIGHT) - 5.0,
    });
    harness.settle();
    assert_eq!(bubbles(&harness), 0, "淡出完拿掉");
    assert!(harness.runtime.next_wakeup(MAIN_WINDOW).is_none());
}

/// 指针停着没动，人改用键盘了、按下了：停着引出来的提示收起来，不一直盖着下面的东西；指针出去再进来才又出。
#[test]
fn a_tooltip_leaves_once_a_key_or_the_pointer_is_pressed() {
    let letter = InputEvent::Key(KeyInput {
        key: Key::Other,
        text: Some("a".into()),
        modifiers: Modifiers::default(),
    });
    let mut harness = Harness::new(Toolbar::default(), WIDTH, HEIGHT);
    harness.settle();
    let (x, y) = center(bounds_of(&harness, 2));
    let press = InputEvent::PointerPressed {
        x,
        y,
        button: tondo::PointerButton::Primary,
    };
    for spent in [letter, press] {
        harness.send(InputEvent::PointerMoved { x, y });
        harness.settle();
        harness.wait_for_wakeup();
        harness.settle();
        assert_eq!(bubbles(&harness), 1);
        harness.send(spent);
        harness.settle();
        assert_eq!(bubbles(&harness), 0);
        harness.send(InputEvent::PointerMoved { x: x + 1.0, y });
        harness.settle();
        assert!(harness.runtime.next_wakeup(MAIN_WINDOW).is_none());
        harness.send(InputEvent::PointerMoved { x: 1.0, y: 1.0 });
        harness.settle();
    }
}

/// 提示控件下面挂着几个浮层。
fn bubbles(harness: &Harness<Toolbar>) -> usize {
    bubbles_of(harness, 2)
}

/// 第 `index` 个子控件（一个提示）下面挂着几个浮层。
fn bubbles_of(harness: &Harness<Toolbar>, index: usize) -> usize {
    let tree = &harness.tree();
    let root = tree.hit(crate::tree::Surface::Window, 1.0, 1.0)[0];
    let wrapper = tree.children(root)[index];
    tree.children(wrapper).len() - 1
}

#[test]
fn a_notice_rises_lingers_and_offers_its_action() {
    let mut harness = Harness::new(Toolbar::default(), WIDTH, HEIGHT);
    harness.settle();
    let toast_id = harness
        .tree()
        .children(harness.tree().hit(crate::tree::Surface::Window, 1.0, 1.0)[0])[4];
    assert!(
        harness.tree().bounds(toast_id).is_empty(),
        "藏着时不占地方、点不到"
    );
    let (x, y) = center(bounds_of(&harness, 1));
    harness.click(x, y);
    harness.settle();
    let notice = harness.tree().bounds(toast_id);
    assert!(
        notice.bottom() < HEIGHT as i32 && notice.bottom() > HEIGHT as i32 - 40,
        "贴着窗口底：{notice:?}"
    );
    // 点右边的「撤销」。
    harness.click(f64::from(notice.right()) - 20.0, f64::from(notice.y) + 20.0);
    harness.settle();
    assert!(harness.runtime.app().undone);
    // 指针停在上面时不收。
    harness.now += Duration::from_secs(10);
    harness.settle();
    assert!(harness.runtime.app().notice);
    // 移开了从头停 3 秒，自己收起。
    harness.send(InputEvent::PointerMoved { x: 1.0, y: 1.0 });
    let wake = harness
        .runtime
        .next_wakeup(MAIN_WINDOW)
        .expect("定了收起的时间");
    assert!(wake > harness.now && wake <= harness.now + Duration::from_secs(3));
    harness.wait_for_wakeup();
    harness.settle();
    assert!(!harness.runtime.app().notice);
    assert!(harness.tree().bounds(toast_id).is_empty());
    assert!(!harness.wants_frame() && harness.runtime.next_wakeup(MAIN_WINDOW).is_none());
}

struct Problem {
    message: String,
}

impl App for Problem {
    fn view(&self, _window: WindowId) -> Element<Self> {
        column![toast(self.message.clone(), true).action("关闭", |_: &mut Problem| {})].into()
    }
}

/// 一行放不下就折行：窗口多窄都不伸出去，也不长过一眼扫得过来的宽。
#[test]
fn a_long_notice_wraps_inside_the_window() {
    let shown = |message: String, width: u32| {
        let mut harness = Harness::new(Problem { message }, width, HEIGHT);
        harness.settle();
        harness.runtime.bounds_of::<Toast<Problem>>(MAIN_WINDOW)[0]
    };
    let short = shown("没有权限".to_owned(), 1600);
    for width in [1600, 300] {
        let long = shown("没有权限写进这个文件夹 ".repeat(8), width);
        assert!(long.height > short.height, "{long:?}");
        assert!(long.width <= 640, "{long:?}");
        assert!(
            long.x >= 24 && long.right() <= width as i32 - 24,
            "{long:?}"
        );
    }
}

/// 用 Tab 挪到图标按钮上，焦点显出来：提示照样过半秒出来（图标没有字，用键盘的人也要看得到说明）；挪走收起。
#[test]
fn a_tooltip_also_shows_for_the_keyboard_focus() {
    let mut harness = Harness::new(Toolbar::default(), WIDTH, HEIGHT);
    harness.settle();
    let tab = InputEvent::Key(tondo::KeyInput {
        key: tondo::Key::Tab,
        text: None,
        modifiers: tondo::Modifiers::default(),
    });
    // 下拉框、按钮，第三下到「新建」。
    for _ in 0..3 {
        harness.send(tab.clone());
        harness.settle();
    }
    if harness.runtime.next_wakeup(MAIN_WINDOW).is_some() {
        harness.wait_for_wakeup();
    }
    harness.settle();
    assert_eq!(bubbles(&harness), 1);
    harness.send(tab);
    let wake = harness
        .runtime
        .next_wakeup(MAIN_WINDOW)
        .expect("等着出提示");
    assert!(
        wake >= harness.now + Duration::from_millis(500),
        "「删除」的也要等够"
    );
    harness.settle();
    assert_eq!(bubbles(&harness), 0, "焦点挪到「删除」上，「新建」的收起");
}

#[test]
fn a_tooltip_waits_just_as_long_right_after_another_one() {
    let mut harness = Harness::new(Toolbar::default(), WIDTH, HEIGHT);
    harness.settle();
    let (x, y) = center(bounds_of(&harness, 2));
    harness.send(InputEvent::PointerMoved { x, y });
    harness.settle();
    harness.wait_for_wakeup();
    harness.settle();
    assert_eq!(bubbles(&harness), 1);
    let (x, y) = center(bounds_of(&harness, 3));
    harness.send(InputEvent::PointerMoved { x, y });
    let wake = harness
        .runtime
        .next_wakeup(MAIN_WINDOW)
        .expect("等着出提示");
    assert!(wake >= harness.now + Duration::from_millis(500));
}
