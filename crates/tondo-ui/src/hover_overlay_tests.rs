//! 指针一动就浮出来的底部条（[`crate::hover_overlay`]）：刚出来时露一会儿，没动静就淡掉、点不到；画面上哪里动一下都
//! 淡入，停够了淡掉；指针停在条上、条上的菜单开着、应用要留着时不收。

use std::time::Duration;

use tondo::{InputEvent, Key, KeyInput, Modifiers};

use super::harness::Harness;
use crate::widgets::hover_overlay::OverlayHost;
use crate::widgets::slider::Progress;
use crate::{
    fill, hover_overlay, menu_button, menu_item, progress, space, text, App, Element, WindowId,
    MAIN_WINDOW,
};

struct Player {
    keep: bool,
    fullscreen: bool,
}

impl App for Player {
    fn view(&self, _window: WindowId) -> Element<Self> {
        hover_overlay(
            space(fill(), fill()),
            crate::container(menu_button(text("Speed"), |_: &Self| {
                vec![menu_item("1×").on_press(|_: &mut Self| {})]
            }))
            .height(40.0),
        )
        .keep(self.keep)
        .resting(progress(0.5))
        .hide_pointer(self.fullscreen)
        .into()
    }
}

fn bar(harness: &Harness<Player>) -> f32 {
    harness
        .runtime
        .opacities_of::<OverlayHost<Player>>(MAIN_WINDOW)[0]
}

/// 条收起时底边的那条细线。
fn resting_line(harness: &Harness<Player>) -> f32 {
    harness.runtime.opacities_of::<Progress>(MAIN_WINDOW)[0]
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
    assert_eq!(bar(&harness), 1.0, "刚出来时露着，让人知道有它");
    idle(&mut harness, Duration::from_secs(4));
    assert_eq!(bar(&harness), 0.0, "没动静就收起");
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
    harness.send(InputEvent::PointerMoved { x: 150.0, y: 170.0 });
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

/// 菜单是单独一块面：指针进了菜单就出了窗口，条不能跟着收，不然菜单没着落。
#[test]
fn the_bar_stays_while_a_menu_opened_from_it_is_open() {
    let mut harness = Harness::new(
        Player {
            keep: false,
            fullscreen: false,
        },
        300,
        200,
    );
    harness.settle();
    let button = harness
        .runtime
        .bounds_of::<crate::MenuButton<Player>>(MAIN_WINDOW)[0];
    harness.click(f64::from(button.x + 4), f64::from(button.y + 4));
    harness.settle();
    assert!(harness.tree().open_menu().is_some());
    harness.send(InputEvent::PointerLeft);
    idle(&mut harness, Duration::from_secs(6));
    assert_eq!(bar(&harness), 1.0);

    harness.send(InputEvent::Key(KeyInput {
        key: Key::Escape,
        text: None,
        modifiers: Modifiers::default(),
    }));
    harness.settle();
    assert!(harness.tree().open_menu().is_none());
    assert_eq!(bar(&harness), 1.0, "菜单刚收不马上收条");
    idle(&mut harness, Duration::from_secs(4));
    assert_eq!(bar(&harness), 0.0);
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

#[test]
fn the_resting_line_shows_only_while_the_bar_is_away() {
    let mut harness = Harness::new(
        Player {
            keep: false,
            fullscreen: false,
        },
        300,
        200,
    );
    harness.settle();
    assert_eq!(resting_line(&harness), 0.0, "条在，细线不在");
    idle(&mut harness, Duration::from_secs(4));
    assert_eq!(resting_line(&harness), 1.0, "条收起，细线出来");
    harness.send(InputEvent::PointerMoved { x: 150.0, y: 40.0 });
    harness.settle();
    assert_eq!(resting_line(&harness), 0.0, "条出来，细线又收");
}
