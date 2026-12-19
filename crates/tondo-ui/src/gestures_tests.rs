//! 手势（[`crate::gestures`]）：按下、拖、松开、双击、滚轮按相对这块的逻辑像素报，这块多大也报。

use tondo::{InputEvent, PointerButton};

use super::harness::Harness;
use crate::{column, gestures, space, App, Element, Wheel, WindowId};

#[derive(Default)]
struct Board {
    seen: Vec<String>,
}

impl App for Board {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let area = gestures(space(80.0, 60.0))
            .on_press(|app: &mut Board, x, y| app.seen.push(format!("press {x} {y}")))
            .on_drag(|app: &mut Board, x, y| app.seen.push(format!("drag {x} {y}")))
            .on_release(|app: &mut Board| app.seen.push("release".to_owned()))
            .on_double_click(|app: &mut Board, x, y| app.seen.push(format!("double {x} {y}")))
            .on_wheel(|app: &mut Board, wheel, x, y| {
                let Wheel::Steps(steps) = wheel else {
                    panic!("滚轮给的是格数");
                };
                app.seen.push(format!("wheel {steps} {x} {y}"));
            })
            .on_size(|app: &mut Board, width, height| {
                app.seen.push(format!("size {width} {height}"));
            });
        column![area].padding(10).into()
    }
}

#[test]
fn gestures_come_in_local_logical_pixels() {
    let mut harness = Harness::new(Board::default(), 120, 100);
    harness.settle();
    harness.wait_for_wakeup();
    harness.settle();
    assert_eq!(harness.runtime.app().seen, ["size 80 60"]);
    harness.send(InputEvent::PointerMoved { x: 30.0, y: 20.0 });
    harness.send(InputEvent::PointerPressed {
        x: 30.0,
        y: 20.0,
        button: PointerButton::Primary,
    });
    harness.send(InputEvent::PointerMoved { x: 45.0, y: 25.0 });
    harness.send(InputEvent::PointerReleased {
        x: 45.0,
        y: 25.0,
        button: PointerButton::Primary,
    });
    harness.click(45.0, 25.0);
    harness.click(45.0, 25.0);
    harness.wheel(50.0, 40.0, 1.0);
    assert_eq!(
        harness.runtime.app().seen[1..],
        [
            "press 20 10",
            "drag 35 15",
            "release",
            "press 35 15",
            "release",
            "press 35 15",
            "double 35 15",
            "release",
            "wheel -1 40 30",
        ]
    );
}

/// 只接点按的一块和能拖的一块并排。
struct Shapes;

impl App for Shapes {
    fn view(&self, _window: WindowId) -> Element<Self> {
        crate::row![
            gestures(space(40.0, 40.0)).on_press(|_: &mut Shapes, _, _| {}),
            gestures(space(40.0, 40.0)).on_drag(|_: &mut Shapes, _, _| {}),
        ]
        .into()
    }
}

#[test]
fn only_a_draggable_area_shows_the_grab_hand() {
    use tondo::{Application, PointerShape};
    let mut harness = Harness::new(Shapes, 100, 50);
    harness.settle();
    harness.send(InputEvent::PointerMoved { x: 20.0, y: 20.0 });
    assert_eq!(
        harness.runtime.pointer_shape(crate::MAIN_WINDOW),
        PointerShape::Default,
        "只能点的是箭头"
    );
    harness.send(InputEvent::PointerMoved { x: 60.0, y: 20.0 });
    assert_eq!(
        harness.runtime.pointer_shape(crate::MAIN_WINDOW),
        PointerShape::Grab
    );
}

/// 按窗口报位置的一块，离窗口左上角 10。
#[derive(Default)]
struct InWindow {
    seen: Vec<String>,
}

impl App for InWindow {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let area = gestures(space(40.0, 40.0))
            .in_window()
            .on_press(|app: &mut InWindow, x, y| app.seen.push(format!("press {x} {y}")))
            .on_drag(|app: &mut InWindow, x, y| app.seen.push(format!("drag {x} {y}")));
        column![area].padding(10).into()
    }
}

#[test]
fn gestures_in_window_come_in_window_logical_pixels() {
    let mut harness = Harness::new(InWindow::default(), 120, 100);
    harness.settle();
    harness.send(InputEvent::PointerMoved { x: 30.0, y: 20.0 });
    harness.send(InputEvent::PointerPressed {
        x: 30.0,
        y: 20.0,
        button: PointerButton::Primary,
    });
    // 拖出这一块，照样按窗口报。
    harness.send(InputEvent::PointerMoved { x: 90.0, y: 80.0 });
    assert_eq!(harness.runtime.app().seen, ["press 30 20", "drag 90 80"]);
}

/// 右键按下按相对这块的位置报，不当成按下主键（不抓指针、不开始拖）。
#[test]
fn a_secondary_press_is_reported_apart_from_the_primary_one() {
    struct Pressed(Vec<String>);
    impl App for Pressed {
        fn view(&self, _window: WindowId) -> Element<Self> {
            let area = gestures(space(80.0, 60.0))
                .on_press(|app: &mut Pressed, _, _| app.0.push("press".to_owned()))
                .on_secondary_press(|app: &mut Pressed, x, y| {
                    app.0.push(format!("secondary {x} {y}"));
                });
            column![area].padding(10).into()
        }
    }
    let mut harness = Harness::new(Pressed(Vec::new()), 120, 100);
    harness.settle();
    harness.send(InputEvent::PointerMoved { x: 30.0, y: 20.0 });
    harness.send(InputEvent::PointerPressed {
        x: 30.0,
        y: 20.0,
        button: PointerButton::Secondary,
    });
    assert_eq!(harness.runtime.app().0, ["secondary 20 10"]);
}
