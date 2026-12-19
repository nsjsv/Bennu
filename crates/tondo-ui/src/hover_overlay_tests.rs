//! 指针一动就浮出来的底部条（[`crate::hover_overlay`]）：没动时看不见、点不到；画面上哪里动一下都淡入，停够了淡掉；
//! 指针停在条上、应用要留着时不收。

use std::time::Duration;

use tondo::InputEvent;

use super::harness::Harness;
use crate::widgets::hover_overlay::OverlayHost;
use crate::{fill, hover_overlay, space, text, App, Element, WindowId, MAIN_WINDOW};

struct Player {
    keep: bool,
    fullscreen: bool,
}

impl App for Player {
    fn view(&self, _window: WindowId) -> Element<Self> {
        hover_overlay(
            space(fill(), fill()),
            crate::container(text("Play")).height(40.0),
        )
        .keep(self.keep)
        .hide_pointer(self.fullscreen)
        .into()
    }
}

fn bar(harness: &Harness<Player>) -> f32 {
    harness
        .runtime
        .opacities_of::<OverlayHost<Player>>(MAIN_WINDOW)[0]
}

/// 像平台那样把时间推过 `duration`（中间按要的帧画）。
fn idle(harness: &mut Harness<Player>, duration: Duration) {
    use tondo::Application;
    let until = harness.now + duration;
    while harness.now < until {
        if harness.wants_frame() {
            harness.frame();
            continue;
        }
        match harness.runtime.next_wakeup(MAIN_WINDOW) {
            Some(at) if at <= until => harness.wait_for_wakeup(),
            _ => harness.now = until,
        }
    }
    harness.settle();
}

#[test]
fn the_bar_appears_on_a_move_anywhere_and_fades_after_the_pointer_rests() {
    let mut harness = Harness::new(
        Player {
            keep: false,
            fullscreen: false,
        },
        300,
        200,
    );
    harness.settle();
    assert_eq!(bar(&harness), 0.0, "没动时看不见");
    harness.send(InputEvent::PointerMoved { x: 150.0, y: 40.0 });
    harness.settle();
    assert_eq!(bar(&harness), 1.0, "画面上方动一下也出来");
    idle(&mut harness, Duration::from_secs(4));
    assert_eq!(bar(&harness), 0.0, "停够了收起");
}

#[test]
fn the_bar_stays_while_the_pointer_rests_on_it_or_the_app_keeps_it() {
    let mut harness = Harness::new(
        Player {
            keep: false,
            fullscreen: false,
        },
        300,
        200,
    );
    harness.settle();
    harness.send(InputEvent::PointerMoved { x: 150.0, y: 190.0 });
    harness.settle();
    idle(&mut harness, Duration::from_secs(6));
    assert_eq!(bar(&harness), 1.0, "停在条上不收");

    harness.send(InputEvent::PointerLeft);
    harness.settle();
    assert_eq!(bar(&harness), 0.0, "指针出去就收");

    harness.change(|player| player.keep = true);
    harness.settle();
    assert_eq!(bar(&harness), 1.0, "应用要留着");
    idle(&mut harness, Duration::from_secs(6));
    assert_eq!(bar(&harness), 1.0);
}

#[test]
fn in_fullscreen_the_pointer_hides_with_the_bar_and_comes_back_on_a_move() {
    use tondo::{Application, PointerShape};
    let mut harness = Harness::new(
        Player {
            keep: false,
            fullscreen: true,
        },
        300,
        200,
    );
    harness.settle();
    harness.send(InputEvent::PointerMoved { x: 150.0, y: 40.0 });
    harness.settle();
    assert_eq!(
        harness.runtime.pointer_shape(MAIN_WINDOW),
        PointerShape::Default,
        "动着看得见"
    );
    idle(&mut harness, Duration::from_secs(4));
    assert_eq!(
        harness.runtime.pointer_shape(MAIN_WINDOW),
        PointerShape::Hidden,
        "条收起来光标也藏"
    );
    harness.send(InputEvent::PointerMoved { x: 151.0, y: 40.0 });
    harness.settle();
    assert_eq!(
        harness.runtime.pointer_shape(MAIN_WINDOW),
        PointerShape::Default,
        "一动又出来"
    );
}
