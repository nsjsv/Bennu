//! 系统设置：字体缩放让整个界面跟着放大；双击间隔照系统的；少动画时动作一帧到位；应用拿到设置换配色。

use std::time::Duration;

use tondo::{Application, InputEvent, PointerButton, SystemSettings, WindowAction};

use super::harness::Harness;
use crate::{
    button, column, drag_window, fill, space, text, App, Button, Element, Text, WindowId,
    MAIN_WINDOW,
};

#[derive(Default)]
struct Settled {
    seen: Vec<SystemSettings>,
}

impl App for Settled {
    fn view(&self, _window: WindowId) -> Element<Self> {
        column![
            drag_window(space(fill(), 40)),
            text("字体缩放"),
            button("按钮").on_press(|_: &mut Settled| {}),
        ]
        .into()
    }

    fn system_settings(&mut self, settings: SystemSettings) {
        self.seen.push(settings);
    }
}

fn harness() -> Harness<Settled> {
    let mut harness = Harness::new(Settled::default(), 400, 240);
    harness.settle();
    harness
}

fn apply(harness: &mut Harness<Settled>, settings: SystemSettings) {
    harness.runtime.system_settings(settings);
    harness.settle();
}

/// 高度写死的控件也跟着字一起变大，不然字在里面放不下。
#[test]
fn a_larger_text_scale_enlarges_controls_with_their_text_and_reaches_the_app() {
    let mut harness = harness();
    let before = harness.runtime.bounds_of::<Text>(MAIN_WINDOW)[0];
    let button = harness.runtime.bounds_of::<Button<Settled>>(MAIN_WINDOW)[0];
    let larger = SystemSettings {
        text_scale: 1.5,
        ..SystemSettings::default()
    };
    apply(&mut harness, larger);
    let after = harness.runtime.bounds_of::<Text>(MAIN_WINDOW)[0];
    let ratio = after.width as f32 / before.width as f32;
    assert!((1.35..1.65).contains(&ratio), "{before:?} → {after:?}");
    assert!(after.height > before.height);
    let grown = harness.runtime.bounds_of::<Button<Settled>>(MAIN_WINDOW)[0];
    assert_eq!(grown.height, (button.height as f32 * 1.5).round() as i32);
    assert_eq!(harness.runtime.app().seen, [larger]);
}

#[test]
fn clicks_chain_within_the_system_double_click_time() {
    let mut harness = harness();
    let double_click = |harness: &mut Harness<Settled>, frames_between: usize| {
        let press = |harness: &mut Harness<Settled>| {
            harness.request(InputEvent::PointerPressed {
                x: 100.0,
                y: 20.0,
                button: PointerButton::Primary,
            })
        };
        harness.send(InputEvent::PointerMoved { x: 100.0, y: 20.0 });
        press(harness);
        harness.send(InputEvent::PointerReleased {
            x: 100.0,
            y: 20.0,
            button: PointerButton::Primary,
        });
        harness.frames(frames_between);
        let second = press(harness).window;
        harness.send(InputEvent::PointerReleased {
            x: 100.0,
            y: 20.0,
            button: PointerButton::Primary,
        });
        harness.frames(60);
        second
    };
    // 隔 0.3 秒：默认的 0.4 秒里算双击，系统设成 0.2 秒就不算。
    assert_eq!(double_click(&mut harness, 18), Some(WindowAction::Maximize));
    let quick = SystemSettings {
        double_click: Duration::from_millis(200),
        ..SystemSettings::default()
    };
    apply(&mut harness, quick);
    assert_eq!(double_click(&mut harness, 18), None);
}

#[test]
fn with_reduced_motion_a_press_settles_at_once() {
    let mut harness = harness();
    let frames_to_settle = |harness: &mut Harness<Settled>| {
        let bounds = harness.runtime.bounds_of::<Button<Settled>>(MAIN_WINDOW)[0];
        let (x, y) = (
            f64::from(bounds.x + bounds.width / 2),
            f64::from(bounds.y + bounds.height / 2),
        );
        harness.click(x, y);
        let mut frames = 0;
        while harness.wants_frame() {
            harness.frames(1);
            frames += 1;
            assert!(frames < 200, "停得下来");
        }
        frames
    };
    let animated = frames_to_settle(&mut harness);
    assert!(animated > 3, "平时按下、弹回要好几帧：{animated}");
    let reduced = SystemSettings {
        reduced_motion: true,
        ..SystemSettings::default()
    };
    apply(&mut harness, reduced);
    let at_once = frames_to_settle(&mut harness);
    tondo::set_reduced_motion(false);
    assert!(
        at_once <= 2,
        "少动画时一两帧就停：{at_once}，平时 {animated}"
    );
}

/// 应用自己的「界面字号」：整体放大几倍。
struct Zoomed {
    zoom: f32,
}

impl App for Zoomed {
    fn view(&self, _window: WindowId) -> Element<Self> {
        column![button("按钮").on_press(|_: &mut Zoomed| {})].into()
    }

    fn windows(&self) -> Vec<tondo::Window> {
        let mut window = tondo::Window::new(MAIN_WINDOW, "放大");
        window.size = (400, 300);
        window.min_size = (200, 100);
        vec![window]
    }

    fn zoom(&self) -> f32 {
        self.zoom
    }
}

#[test]
fn the_app_zoom_enlarges_controls_and_the_window_it_asks_for() {
    let mut harness = Harness::new(Zoomed { zoom: 1.0 }, 800, 600);
    harness.settle();
    let before = harness.runtime.bounds_of::<Button<Zoomed>>(MAIN_WINDOW)[0];
    harness.change(|app| app.zoom = 1.5);
    harness.settle();
    let after = harness.runtime.bounds_of::<Button<Zoomed>>(MAIN_WINDOW)[0];
    assert_eq!(after.height, (before.height as f32 * 1.5).round() as i32);
    let window = &harness.runtime.windows()[0];
    // 窗口按放大后的逻辑像素向平台要；屏幕的缩放还是平台自己的。
    assert_eq!((window.size, window.min_size), ((600, 450), (300, 150)));
}

/// 记着窗口管理器给的大小、所在的屏幕。
#[derive(Default)]
struct Sized {
    sizes: Vec<(u32, u32)>,
    screen: Option<tondo::Screen>,
    zoom: f32,
}

impl App for Sized {
    fn view(&self, _window: WindowId) -> Element<Self> {
        space(0, 0).into()
    }

    fn zoom(&self) -> f32 {
        self.zoom
    }

    fn resized(&mut self, _window: WindowId, size: (u32, u32)) {
        self.sizes.push(size);
    }

    fn screen(&mut self, _window: WindowId, screen: tondo::Screen) {
        self.screen = Some(screen);
    }
}

/// 按屏幕定窗口多大的，拿到的屏幕和窗口要是同一种单位：界面放大了，屏幕就装得下更少。
#[test]
fn the_screen_is_reported_in_the_units_of_the_enlarged_interface() {
    let zoomed = Sized {
        zoom: 1.2,
        ..Sized::default()
    };
    let mut harness = Harness::new(zoomed, 800, 600);
    let screen = tondo::Screen {
        pixels: (2400, 1200),
        scale: 1.0,
    };
    harness.runtime.screen(MAIN_WINDOW, screen);
    let height = |harness: &Harness<Sized>| {
        let screen = harness.runtime.app().screen.expect("报过");
        (f64::from(screen.pixels.1) / screen.scale).round()
    };
    assert_eq!(height(&harness), 1000.0);
    // 系统的字号后来又放大了一倍。
    let larger = SystemSettings {
        text_scale: 2.0,
        ..SystemSettings::default()
    };
    harness.runtime.system_settings(larger);
    assert_eq!(height(&harness), 500.0);
}

#[test]
fn a_new_window_size_reaches_the_app_in_the_units_it_asked_in() {
    let zoomed = Sized {
        zoom: 2.0,
        ..Sized::default()
    };
    let mut harness = Harness::new(zoomed, 800, 600);
    harness.settle();
    let runtime = &mut harness.runtime;
    let size = tondo::Size {
        width: 2500,
        height: 1500,
    };
    // 屏幕缩放 1.25、应用放大 2：物理 2500×1500 是放大前的 1000×600。
    runtime.configure(MAIN_WINDOW, size, 1.25);
    assert_eq!(runtime.app().sizes.last(), Some(&(1000, 600)));
    let reports = runtime.app().sizes.len();
    runtime.configure(MAIN_WINDOW, size, 1.25);
    assert_eq!(runtime.app().sizes.len(), reports, "没变不报");
}

#[test]
fn zooming_reports_the_window_size_in_the_new_units() {
    let mut harness = Harness::new(Sized::default(), 800, 600);
    harness.settle();
    let size = tondo::Size {
        width: 2000,
        height: 1000,
    };
    // 屏幕缩放 1、应用放大 1：就是 2000×1000。
    harness.change(|app| app.zoom = 1.0);
    harness.runtime.configure(MAIN_WINDOW, size, 1.0);
    harness.settle();
    harness.change(|app| app.zoom = 2.0);
    harness.settle();
    assert_eq!(harness.runtime.app().sizes.last(), Some(&(1000, 500)));
}
