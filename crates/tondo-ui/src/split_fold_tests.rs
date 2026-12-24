//! 分成两块的收起一块、又要回来：一路滑出去、滑进来，留下的那块跟着占满、还是原来那一块。每一帧照样核对两条不变量
//! （见 [`super::harness`]）。

use tondo::{Axis, Backdrop, Rect};

use super::harness::Harness;
use crate::{
    button, column, container, fill, row, scroll, space, split, text, App, Button, Corner, Element,
    Scroll, Tone, Window, WindowId, MAIN_WINDOW,
};

const WIDTH: u32 = 500;
const HEIGHT: u32 = 300;

/// 窗格：名字，下面一长串上下滚。
fn pane(name: &'static str) -> Element<Panes> {
    let lines = (0..40).map(|line| text(format!("{name} {line}")).into());
    let content = column![
        button(name).on_press(move |app: &mut Panes| app.pressed.push(name)),
        column(lines.collect()),
    ];
    let pane = container(scroll(content))
        .background(Tone::Sheet)
        .width(fill())
        .height(fill());
    Element::from(pane).key(name)
}

/// 开着的窗格，从前往后，最多两个；只有一个时总是给在前面。
struct Panes {
    axis: Axis,
    open: Vec<&'static str>,
    pressed: Vec<&'static str>,
}

impl App for Panes {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let mut panes = self.open.iter().copied().map(pane);
        let (first, second) = (panes.next(), panes.next());
        split(self.axis, first, second)
            .share(0.5)
            .lined()
            .min(100.0, 100.0)
            .on_resize(|_: &mut Panes, _| {})
            .into()
    }
}

fn panes(axis: Axis) -> Harness<Panes> {
    let app = Panes {
        axis,
        open: vec!["左", "右"],
        pressed: Vec::new(),
    };
    let mut harness = Harness::new(app, WIDTH, HEIGHT);
    harness.settle();
    harness
}

fn buttons<S: App>(harness: &Harness<S>) -> Vec<Rect> {
    harness.runtime.bounds_of::<Button<S>>(MAIN_WINDOW)
}

/// 画一帧帧直到停，记下每一帧 `look` 看到的。
fn watch<S: App, T>(harness: &mut Harness<S>, look: impl Fn(&Harness<S>) -> T) -> Vec<T> {
    let mut seen = vec![look(harness)];
    while harness.wants_frame() {
        harness.frame();
        seen.push(look(harness));
    }
    seen
}

/// 后一块关掉：它往边外滑、不挤扁，滑完就没了，前一块占满。
#[test]
fn a_side_no_longer_wanted_slides_out_while_the_other_takes_its_room() {
    for axis in [Axis::Horizontal, Axis::Vertical] {
        let mut harness = panes(axis);
        harness.change(|app| {
            app.open.pop();
        });
        let along = |rect: Rect| match axis {
            Axis::Horizontal => rect.x,
            Axis::Vertical => rect.y,
        };
        let seen = watch(&mut harness, |harness| {
            let leaving = buttons(harness).get(1).copied();
            leaving.map(|button| (along(button), button.width))
        });
        let slid: Vec<(i32, i32)> = seen.iter().copied().map_while(|each| each).collect();
        assert!(slid.len() > 5, "{seen:?}");
        assert!(
            slid.windows(2).all(|pair| pair[0].0 <= pair[1].0),
            "{slid:?}"
        );
        assert!(slid.iter().all(|(_, width)| *width == slid[0].1), "不挤扁");
        assert_eq!(seen.last(), Some(&None), "滑完拿掉");
        let (right, bottom) = (WIDTH as i32, HEIGHT as i32);
        let panes = harness.runtime.bounds_of::<Scroll<Panes>>(MAIN_WINDOW);
        assert_eq!(panes, [Rect::new(0, 0, right, bottom)]);
    }
}

/// 滑出去的那块点不到。
#[test]
fn a_side_on_its_way_out_takes_no_clicks() {
    let mut harness = panes(Axis::Horizontal);
    harness.change(|app| {
        app.open.pop();
    });
    harness.frame();
    harness.frame();
    let leaving = buttons(&harness)[1];
    harness.click(f64::from(leaving.x + 5), f64::from(leaving.y + 5));
    harness.settle();
    assert!(harness.runtime.app().pressed.is_empty());
}

/// 关掉前一个窗格，留下的后一个还是原来那一块：滚到的位置还在。之后它成了前一块、旁边又开一个，也还在。
#[test]
fn the_side_that_stays_keeps_where_it_was_scrolled_to() {
    let mut harness = panes(Axis::Horizontal);
    harness.wheel(400.0, 150.0, 3.0);
    harness.settle();
    let scrolled = buttons(&harness)[1].y;
    assert!(scrolled < 0);
    harness.change(|app| {
        app.open.remove(0);
    });
    let seen = watch(&mut harness, |harness| {
        buttons(harness).last().map(|button| button.x)
    });
    assert!(seen.windows(2).all(|pair| pair[0] >= pair[1]), "{seen:?}");
    let alone = buttons(&harness);
    assert_eq!(alone.len(), 1);
    assert_eq!((alone[0].x, alone[0].y), (0, scrolled));
    harness.change(|app| app.open.push("新"));
    harness.settle();
    let both = buttons(&harness);
    assert_eq!((both[0].x, both[0].y), (0, scrolled));
    assert_eq!((both[1].x, both[1].y), (WIDTH as i32 / 2 + 1, 0));
}

/// 收到一半又要它：从半路往回走，不跳到头再来。
#[test]
fn a_side_wanted_back_halfway_turns_around_where_it_is() {
    let mut harness = panes(Axis::Horizontal);
    let edge = |harness: &Harness<Panes>| buttons(harness)[1].x;
    let home = edge(&harness);
    harness.change(|app| {
        app.open.pop();
    });
    for _ in 0..4 {
        harness.frame();
    }
    let halfway = edge(&harness);
    assert!(halfway > home + 20, "{home} → {halfway}");
    harness.change(|app| app.open.push("右"));
    // 掉头的这一帧先照原来的方向走完。
    harness.frame();
    let turned = edge(&harness);
    assert!((halfway..WIDTH as i32 - 80).contains(&turned), "{turned}");
    let seen = watch(&mut harness, edge);
    assert!(seen.windows(2).all(|pair| pair[0] >= pair[1]), "{seen:?}");
    assert_eq!(seen.last(), Some(&home));
}

/// 收得起来的侧栏，顶上那一条里一头一尾两个按钮。
struct Rail {
    shown: bool,
    margin: f32,
}

const LEAST: f32 = 170.0;
const RAIL: f32 = 240.0;

impl App for Rail {
    fn windows(&self) -> Vec<Window> {
        vec![Window::new(MAIN_WINDOW, "").backdrop(Backdrop::Blurred)]
    }

    fn view(&self, _window: WindowId) -> Element<Self> {
        let press = |label| button(label).on_press(|_: &mut Rail| ());
        let header = row![press("关"), space(fill(), 0), press("设置")].width(fill());
        let places = column![space(0, 60), text("主目录"), text("下载")];
        let rail = Element::from(container(places).width(fill()).height(fill()));
        let sheet = container(space(0, 0))
            .background(Tone::Sheet)
            .width(fill())
            .height(fill());
        let rail = self.shown.then_some(rail);
        split(Axis::Horizontal, rail, Element::from(sheet))
            .at(RAIL - 2.0 * self.margin)
            .floating(self.margin, Corner::Popover)
            .header(header, LEAST)
            .into()
    }
}

/// 侧栏滑走时顶上那一条留在窗口左上角：头上的按钮贴着边，尾上的跟着侧栏的边走，到最窄为止。再滑出来和原来一模一样。
#[test]
fn the_header_stays_in_the_corner_when_the_rail_slides_away() {
    for margin in [0.0, 8.0] {
        let app = Rail {
            shown: true,
            margin,
        };
        let mut harness = Harness::new(app, WIDTH, HEIGHT);
        harness.settle();
        let picture = |harness: &Harness<Rail>| -> Vec<[u8; 4]> {
            let row = |y| (0..WIDTH as i32).map(move |x| (x, y));
            let pixels = (0..HEIGHT as i32).flat_map(row);
            pixels.map(|(x, y)| harness.pixel(x, y)).collect()
        };
        let before = picture(&harness);
        let edges = |harness: &Harness<Rail>| {
            let buttons = buttons(harness);
            (buttons[0].x, buttons[1].right())
        };
        let inset = margin as i32;
        assert_eq!(edges(&harness), (inset, RAIL as i32 - inset));
        harness.change(|app| app.shown = false);
        let seen = watch(&mut harness, edges);
        let back = |pair: &[(i32, i32)]| pair[1].0 <= pair[0].0 && pair[1].1 <= pair[0].1;
        assert!(seen.windows(2).all(back), "{seen:?}");
        assert_eq!(seen.last(), Some(&(0, LEAST as i32)));
        harness.change(|app| app.shown = true);
        harness.settle();
        assert!(picture(&harness) == before, "滑回来和原来一样");
    }
}
