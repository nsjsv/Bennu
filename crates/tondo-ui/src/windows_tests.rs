//! 几个窗口共用一份状态：各窗口一棵树，悬停、焦点、菜单各归各的，只重画自己变了的；开、关窗口
//! 就是改状态，关一个不影响别的；应用不报了、平台还没收的窗口不交输入。每一帧每个窗口照样核对两条
//! 不变量（见 [`super::harness`]）。

use tondo::{Application, InputEvent, PointerButton, Window, WindowRequests};

use super::harness::Harness;
use crate::{
    button, column, context_menu, menu_item, text, text_input, App, Button, Element, WindowId,
    MAIN_WINDOW,
};

const WIDTH: u32 = 360;
const HEIGHT: u32 = 240;

struct Desk {
    /// 开着的窗口，按开的先后。
    open: Vec<WindowId>,
    next: WindowId,
    /// 共用的：哪个窗口里点「加一」都加这一个。
    count: u32,
    /// 各窗口自己点了几次「加一」：回调里捕获窗口编号。
    presses: Vec<(WindowId, u32)>,
    note: String,
    /// 一阵画完报了画帧统计的窗口，按报的先后。
    reports: Vec<WindowId>,
}

impl Default for Desk {
    fn default() -> Self {
        Self {
            open: vec![MAIN_WINDOW, 1],
            next: 2,
            count: 0,
            presses: Vec::new(),
            note: String::new(),
            reports: Vec::new(),
        }
    }
}

impl Desk {
    fn pressed(&mut self, window: WindowId) {
        match self.presses.iter_mut().find(|(id, _)| *id == window) {
            Some((_, presses)) => *presses += 1,
            None => self.presses.push((window, 1)),
        }
    }

    fn presses(&self, window: WindowId) -> u32 {
        self.presses
            .iter()
            .find(|(id, _)| *id == window)
            .map_or(0, |(_, presses)| *presses)
    }
}

impl App for Desk {
    fn windows(&self) -> Vec<Window> {
        self.open
            .iter()
            .map(|id| Window::new(*id, format!("窗口 {id}")).size(WIDTH, HEIGHT))
            .collect()
    }

    fn view(&self, window: WindowId) -> Element<Self> {
        let menu = |_: &Desk| vec![menu_item("打开").on_press(|_: &mut Desk| {})];
        column![
            text(format!("一共 {} 次", self.count)),
            button("加一").on_press(move |app: &mut Desk| {
                app.count += 1;
                app.pressed(window);
            }),
            button("新窗口").on_press(|app: &mut Desk| {
                app.open.push(app.next);
                app.next += 1;
            }),
            button("关掉").on_press(move |app: &mut Desk| app.open.retain(|id| *id != window)),
            text_input(self.note.as_str()).on_change(|app: &mut Desk, note| app.note = note),
            context_menu(text("右键这里"), menu),
        ]
        .gap(4.0)
        .into()
    }

    fn close(&mut self, window: WindowId) -> bool {
        self.open.retain(|id| *id != window);
        true
    }

    fn frame_stats(&mut self, window: WindowId, stats: crate::FrameStats) -> bool {
        if !stats.ongoing {
            self.reports.push(window);
        }
        false
    }
}

/// 窗口 `window` 里第 `index` 个按钮（加一、新窗口、关掉）的中间。
fn button_center(harness: &Harness<Desk>, window: WindowId, index: usize) -> (f64, f64) {
    let bounds = harness.runtime.bounds_of::<Button<Desk>>(window)[index];
    (
        f64::from(bounds.x) + f64::from(bounds.width) / 2.0,
        f64::from(bounds.y) + f64::from(bounds.height) / 2.0,
    )
}

/// 点窗口 `window` 里第 `index` 个按钮。
fn press(harness: &mut Harness<Desk>, window: WindowId, index: usize) {
    let center = button_center(harness, window, index);
    click_in(harness, window, center);
}

fn click_in(harness: &mut Harness<Desk>, window: WindowId, (x, y): (f64, f64)) {
    harness.target = window;
    harness.click(x, y);
    harness.settle();
}

#[test]
fn hovering_one_window_repaints_only_it_and_shared_state_repaints_both() {
    let mut harness = Harness::new(Desk::default(), WIDTH, HEIGHT);
    harness.settle();
    assert_eq!(harness.windows(), [MAIN_WINDOW, 1]);
    // 悬停是窗口自己的：只有它重画，另一个一帧都不画。
    let plus = button_center(&harness, MAIN_WINDOW, 0);
    harness.target = MAIN_WINDOW;
    harness.send(InputEvent::PointerMoved {
        x: plus.0,
        y: plus.1,
    });
    assert!(!harness.runtime.wants_frame(1), "另一个窗口不用画");
    harness.settle();
    // 共用的状态变了：两个窗口的「一共几次」都换了；回调捕获的窗口编号分得清是谁点的。
    press(&mut harness, 1, 0);
    press(&mut harness, 1, 0);
    click_in(&mut harness, MAIN_WINDOW, plus);
    let app = harness.runtime.app();
    assert_eq!(app.count, 3);
    assert_eq!((app.presses(MAIN_WINDOW), app.presses(1)), (1, 2));
}

#[test]
fn focus_and_menus_belong_to_the_window_they_are_in() {
    let mut harness = Harness::new(Desk::default(), WIDTH, HEIGHT);
    harness.settle();
    let field = harness.runtime.bounds_of::<crate::TextInput<Desk>>(1)[0];
    click_in(
        &mut harness,
        1,
        (f64::from(field.x) + 10.0, f64::from(field.y) + 10.0),
    );
    assert!(
        harness.runtime.text_cursor(1).is_some(),
        "点了的窗口里有光标"
    );
    assert!(harness.runtime.text_cursor(MAIN_WINDOW).is_none());
    // 右键另一个窗口：菜单开在那个窗口上，先前那个窗口的焦点不动。
    let label = harness
        .runtime
        .bounds_of::<crate::ContextMenu<Desk>>(MAIN_WINDOW)[0];
    let (x, y) = (f64::from(label.x) + 10.0, f64::from(label.y) + 5.0);
    harness.target = MAIN_WINDOW;
    harness.send(InputEvent::PointerMoved { x, y });
    harness.send(InputEvent::PointerPressed {
        x,
        y,
        button: PointerButton::Secondary,
    });
    harness.send(InputEvent::PointerReleased {
        x,
        y,
        button: PointerButton::Secondary,
    });
    harness.settle();
    assert_eq!(harness.runtime.popups(MAIN_WINDOW).len(), 1);
    assert!(harness.runtime.popups(1).is_empty());
    assert!(harness.runtime.text_cursor(1).is_some());
}

#[test]
fn windows_open_and_close_with_the_state_and_closing_one_leaves_the_rest() {
    let mut harness = Harness::new(Desk::default(), WIDTH, HEIGHT);
    harness.settle();
    press(&mut harness, 1, 1);
    assert_eq!(harness.windows(), [MAIN_WINDOW, 1, 2], "开了一个新窗口");
    // 窗口管理器要关第一个：应用把它去掉，别的照常。
    harness.target = MAIN_WINDOW;
    let requests = harness.request(InputEvent::CloseRequested);
    assert!(!requests.quit);
    assert_eq!(harness.windows(), [1, 2]);
    press(&mut harness, 2, 0);
    assert_eq!(harness.runtime.app().count, 1);
    // 自己画的关闭按钮也是一样。
    press(&mut harness, 2, 2);
    assert_eq!(harness.windows(), [1]);
}

#[test]
fn a_window_the_app_stopped_listing_gets_no_input_until_the_platform_closes_it() {
    let mut harness = Harness::new(Desk::default(), WIDTH, HEIGHT);
    harness.settle();
    let plus = button_center(&harness, 1, 0);
    // 应用在别处把窗口 1 去掉了，平台还没来得及同步，又来了给它的点击。
    harness.change(|app| app.open.retain(|id| *id != 1));
    for event in [
        InputEvent::PointerMoved {
            x: plus.0,
            y: plus.1,
        },
        InputEvent::PointerPressed {
            x: plus.0,
            y: plus.1,
            button: PointerButton::Primary,
        },
        InputEvent::PointerReleased {
            x: plus.0,
            y: plus.1,
            button: PointerButton::Primary,
        },
    ] {
        harness
            .runtime
            .input(1, event, &mut WindowRequests::default());
    }
    assert_eq!(harness.runtime.app().count, 0, "不交给已经不报的窗口");
    assert_eq!(harness.runtime.windows().len(), 1, "平台同步时收掉");
}

#[test]
fn a_frame_another_window_paints_with_nothing_changed_is_not_a_burst() {
    let mut harness = Harness::new(Desk::default(), WIDTH, HEIGHT);
    harness.settle();
    harness.runtime.common.app.reports.clear();
    // 只有窗口 1 的悬停变了：只有它报；状态没变，主窗口不画。
    let plus = button_center(&harness, 1, 0);
    harness.target = 1;
    harness.send(InputEvent::PointerMoved {
        x: plus.0,
        y: plus.1,
    });
    harness.settle();
    assert_eq!(harness.runtime.app().reports, [1]);
    // 状态改了、哪个窗口看着都没变：两个窗口重新描述完什么都没变，画的那一帧不算，谁都不报。
    harness.runtime.common.app.reports.clear();
    harness.change(|_| {});
    harness.settle();
    assert!(harness.runtime.app().reports.is_empty());
    // 两个窗口都显示的输入框里的字变了：两个都报。
    harness.change(|app| app.note = "字".into());
    harness.settle();
    assert_eq!(harness.runtime.app().reports, [MAIN_WINDOW, 1]);
}

/// 平台导出了窗口：应用拿到句柄（给另一个界面线程当父窗口），接着按它重新描述。
#[test]
fn an_exported_window_hands_its_parent_handle_to_the_app() {
    struct Exporting(Option<tondo::Parent>);
    impl App for Exporting {
        fn view(&self, _window: WindowId) -> Element<Self> {
            let shown = match &self.0 {
                Some(tondo::Parent::Wayland(handle)) => handle.clone(),
                _ => "没导出".to_owned(),
            };
            text(shown).into()
        }

        fn exported(&mut self, window: WindowId, parent: tondo::Parent) {
            assert_eq!(window, MAIN_WINDOW);
            self.0 = Some(parent);
        }
    }
    let mut harness = Harness::new(Exporting(None), WIDTH, HEIGHT);
    harness.settle();
    let handle = tondo::Parent::Wayland("句柄".to_owned());
    drop(harness.request(InputEvent::Exported(handle.clone())));
    harness.settle();
    assert_eq!(harness.runtime.app().0, Some(handle));
}

#[test]
fn closing_the_only_window_of_a_single_window_app_quits() {
    struct Single;
    impl App for Single {
        fn view(&self, _window: WindowId) -> Element<Self> {
            text("一个窗口").into()
        }
    }
    let mut harness = Harness::new(Single, WIDTH, HEIGHT);
    harness.settle();
    assert!(harness.request(InputEvent::CloseRequested).quit);
}

struct Glass;

impl App for Glass {
    fn windows(&self) -> Vec<Window> {
        vec![Window::new(MAIN_WINDOW, "").backdrop(tondo::Backdrop::Blurred)]
    }

    fn view(&self, _window: WindowId) -> Element<Self> {
        column![text("透明")].into()
    }
}

/// 透明的窗口底在画布上是半透明的（CPU 画的那一路）。
#[test]
fn a_translucent_window_leaves_its_background_see_through() {
    let mut harness = Harness::new(Glass, WIDTH, HEIGHT);
    harness.settle();
    let [.., alpha] = harness.pixel(WIDTH as i32 - 5, HEIGHT as i32 - 5);
    assert!(alpha < 255, "窗口底不透明：{alpha}");
}
