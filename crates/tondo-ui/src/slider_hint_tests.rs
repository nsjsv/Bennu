//! 滑块上指针那里浮出来的一块（[`crate::Slider::hint`]）：指针在上面、拖着时在指针正上方，按那里的值画；出去就没了；
//! 不出窗口、不挡指针。

use tondo::{InputEvent, PointerButton, Rect};

use super::harness::Harness;
use crate::widgets::slider_hint::SliderHint;
use crate::{column, slider, space, App, Element, Slider, WindowId, MAIN_WINDOW};

#[derive(Default)]
struct Film {
    seconds: f64,
    entered: usize,
}

const HINT: (f32, f32) = (80.0, 45.0);

impl App for Film {
    fn view(&self, _window: WindowId) -> Element<Self> {
        column![
            space(0.0, 100.0),
            slider(0.0..=100.0, self.seconds)
                .on_change(|film: &mut Film, value| film.seconds = value)
                .on_enter(|film: &mut Film| film.entered += 1)
                .hint(|_: &Film, value| {
                    // 高记着那里的值，测试从外面看得到。
                    space(HINT.0, HINT.1 + value.round() as f32 / 10.0).into()
                }),
        ]
        .into()
    }
}

fn hint(harness: &Harness<Film>) -> Option<Rect> {
    harness
        .runtime
        .bounds_of::<SliderHint<Film>>(MAIN_WINDOW)
        .first()
        .copied()
}

fn film() -> (Harness<Film>, Rect) {
    let mut harness = Harness::new(Film::default(), 400, 200);
    harness.settle();
    let track = harness.runtime.bounds_of::<Slider<Film>>(MAIN_WINDOW)[0];
    (harness, track)
}

fn move_to(harness: &mut Harness<Film>, x: i32, y: i32) {
    harness.send(InputEvent::PointerMoved {
        x: f64::from(x),
        y: f64::from(y),
    });
    harness.settle();
}

#[test]
fn the_hint_follows_the_pointer_above_the_slider_and_leaves_with_it() {
    let (mut harness, track) = film();
    assert_eq!(hint(&harness), None);
    let middle = track.y + track.height / 2;
    move_to(&mut harness, 200, middle);
    let shown = hint(&harness).expect("指针在上面就浮出来");
    assert_eq!(shown.x + shown.width / 2, 200, "正中对着指针");
    assert_eq!(shown.bottom(), track.y - 8);
    assert_eq!(shown.height, 50, "画的是正中那里的值");
    assert_eq!(harness.runtime.app().entered, 1);

    move_to(&mut harness, 240, middle);
    assert_eq!(harness.runtime.app().entered, 1, "在上面挪不重报");
    // 指针挪到浮出来的那块上：它不接指针，等于离开了滑块。
    move_to(&mut harness, 240, shown.y + 5);
    assert_eq!(hint(&harness), None);
}

#[test]
fn the_hint_stays_inside_the_window_and_with_a_drag_that_wanders_off() {
    let (mut harness, track) = film();
    let middle = track.y + track.height / 2;
    move_to(&mut harness, track.x + 2, middle);
    assert_eq!(hint(&harness).expect("浮着").x, 0, "不出左边");

    harness.send(InputEvent::PointerPressed {
        x: 100.0,
        y: f64::from(middle),
        button: PointerButton::Primary,
    });
    move_to(&mut harness, 399, 20);
    let dragged = hint(&harness).expect("拖着就一直在");
    assert_eq!(dragged.right(), 400, "不出右边");
    assert_eq!(harness.runtime.app().seconds, 100.0);
    harness.send(InputEvent::PointerReleased {
        x: 399.0,
        y: 20.0,
        button: PointerButton::Primary,
    });
    harness.settle();
    assert_eq!(hint(&harness), None, "在外面松手就收");
}
