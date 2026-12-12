//! 下拉菜单、悬停提示、通知：浮在上面、按时出现和收起、菜单外面按一下只收起菜单。每一帧照样
//! 核对两条不变量（见 [`super::harness`]）。

use std::time::Duration;

use tondo::{Application, InputEvent, Key, KeyInput, Modifiers};

use super::harness::Harness;
use crate::{button, column, icon_button, select, toast, tooltip, App, Element, Icon};

#[derive(Default)]
struct Toolbar {
    sort: usize,
    clicks: u32,
    notice: bool,
    undone: bool,
}

impl App for Toolbar {
    fn view(&self) -> Element<Self> {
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
    let tree = &harness.runtime.tree;
    let root = tree.hit(1.0, 1.0)[0];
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
    let menu = harness.runtime.tree.open_menu().expect("点了以后菜单开着");
    let menu_bounds = harness.runtime.tree.bounds(menu);
    assert!(
        menu_bounds.y >= field.bottom(),
        "菜单在框下面：{menu_bounds:?}"
    );
    assert!(menu_bounds.width >= field.width, "菜单至少和框一样宽");
    // 菜单盖着下面的按钮：点第三项不该点到按钮。
    let third = f64::from(menu_bounds.y) + (6.0 + 36.0 * 2.5);
    harness.click(x, third);
    harness.settle();
    assert_eq!(harness.runtime.app().sort, 2);
    assert_eq!(harness.runtime.app().clicks, 0);
    assert!(
        harness.runtime.tree.open_menu().is_none(),
        "选完收起，收完拿掉"
    );
    assert!(!harness.runtime.wants_frame());
}

#[test]
fn pressing_outside_or_escape_only_closes_the_menu() {
    let mut harness = Harness::new(Toolbar::default(), WIDTH, HEIGHT);
    harness.settle();
    let (x, y) = center(bounds_of(&harness, 0));
    harness.click(x, y);
    harness.settle();
    let menu = harness
        .runtime
        .tree
        .bounds(harness.runtime.tree.open_menu().expect("开着"));
    let outside = (f64::from(menu.right()) + 20.0, f64::from(HEIGHT) - 10.0);
    harness.click(outside.0, outside.1);
    harness.settle();
    assert!(harness.runtime.tree.open_menu().is_none());
    harness.click(x, y);
    harness.settle();
    harness.send(InputEvent::Key(KeyInput {
        key: Key::Escape,
        text: None,
        modifiers: Modifiers::default(),
    }));
    harness.settle();
    assert!(harness.runtime.tree.open_menu().is_none());
    assert_eq!(harness.runtime.app().clicks, 0);
}

#[test]
fn a_tooltip_waits_half_a_second_and_leaves_with_the_pointer() {
    let mut harness = Harness::new(Toolbar::default(), WIDTH, HEIGHT);
    harness.settle();
    let (x, y) = center(bounds_of(&harness, 2));
    harness.send(InputEvent::PointerMoved { x, y });
    let wake = harness.runtime.next_wakeup().expect("等着出提示");
    assert!(
        wake >= harness.now + Duration::from_millis(500),
        "不是马上出"
    );
    // 按钮的悬停淡入那几帧里，到点之前不出。
    while harness.runtime.wants_frame() && harness.now < wake {
        harness.frame();
        assert_eq!(bubbles(&harness), 0);
    }
    if harness.runtime.next_wakeup().is_some() {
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
    assert!(harness.runtime.next_wakeup().is_none());
}

/// 提示控件下面挂着几个浮层。
fn bubbles(harness: &Harness<Toolbar>) -> usize {
    let tree = &harness.runtime.tree;
    let root = tree.hit(1.0, 1.0)[0];
    let wrapper = tree.children(root)[2];
    tree.children(wrapper).len() - 1
}

#[test]
fn a_notice_rises_lingers_and_offers_its_action() {
    let mut harness = Harness::new(Toolbar::default(), WIDTH, HEIGHT);
    harness.settle();
    let toast_id = harness
        .runtime
        .tree
        .children(harness.runtime.tree.hit(1.0, 1.0)[0])[3];
    assert!(
        harness.runtime.tree.bounds(toast_id).is_empty(),
        "藏着时不占地方、点不到"
    );
    let (x, y) = center(bounds_of(&harness, 1));
    harness.click(x, y);
    harness.settle();
    let notice = harness.runtime.tree.bounds(toast_id);
    assert!(
        notice.bottom() < HEIGHT as i32 && notice.bottom() > HEIGHT as i32 - 40,
        "贴着窗口底：{notice:?}"
    );
    // 点右边的「撤销」。
    harness.click(f64::from(notice.right()) - 20.0, f64::from(notice.y) + 20.0);
    harness.settle();
    assert!(harness.runtime.app().undone);
    // 停 3 秒自己收起。
    let wake = harness.runtime.next_wakeup().expect("定了收起的时间");
    assert!(wake > harness.now && wake <= harness.now + Duration::from_secs(3));
    harness.wait_for_wakeup();
    harness.settle();
    assert!(!harness.runtime.app().notice);
    assert!(harness.runtime.tree.bounds(toast_id).is_empty());
    assert!(!harness.runtime.wants_frame() && harness.runtime.next_wakeup().is_none());
}
