//! 系统设置：字体缩放让字排大、整窗重排；双击间隔照系统的；少动画时动作一帧到位；应用拿到设置换配色。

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

#[test]
fn a_larger_text_scale_lays_text_out_larger_and_reaches_the_app() {
    let mut harness = harness();
    let before = harness.runtime.bounds_of::<Text>(MAIN_WINDOW)[0];
    let larger = SystemSettings {
        text_scale: 1.5,
        ..SystemSettings::default()
    };
    apply(&mut harness, larger);
    let after = harness.runtime.bounds_of::<Text>(MAIN_WINDOW)[0];
    let ratio = after.width as f32 / before.width as f32;
    assert!((1.35..1.65).contains(&ratio), "{before:?} → {after:?}");
    assert!(after.height > before.height);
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
