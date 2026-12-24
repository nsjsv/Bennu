//! 指针一动就浮出来的底部条（[`crate::hover_overlay`]）：刚出来时露一会儿，没动静就淡掉、点不到；画面上哪里动一下都
//! 淡入，停够了淡掉；指针停在条上、条上的菜单开着、应用要留着时不收。底是毛玻璃，一路糊开、一路变清楚。

use std::time::Duration;

use tondo::{InputEvent, Key, KeyInput, Modifiers};

use super::harness::Harness;
use crate::widgets::hover_overlay::OverlayHost;
use crate::widgets::slider::Progress;
use crate::{
    container, fill, hover_overlay, menu_button, menu_item, progress, row, space, text, App,
    Element, Tone, WindowId, MAIN_WINDOW,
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

/// 条浮出来几成。
fn bar(harness: &Harness<Player>) -> f32 {
    harness
        .tree()
        .collect(|widget| widget.as_any().is::<OverlayHost<Player>>())
        .into_iter()
        .map(|host| harness.tree().opacity(harness.tree().children(host)[0]))
        .next()
        .expect("有条")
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

/// 左半边一片黑、右半边一片白的画面，上面浮着一条空的。
struct Screen;

impl App for Screen {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let half = |tone| {
            container(space(fill(), fill()))
                .background(tone)
                .width(fill())
                .height(fill())
        };
        hover_overlay(
            row![half(Tone::Backstage), half(Tone::Inverse)],
            space(200.0, 40.0),
        )
        .into()
    }
}

/// 条里左边、右边各一点，离黑白交界远远的。
const OVER_BLACK: (i32, i32) = (70, 164);
const OVER_WHITE: (i32, i32) = (230, 164);

/// 底下是黑是白，条上看得出来；条的底色还是盖得比底下的多。
#[test]
fn the_bar_lets_what_is_under_it_through() {
    let mut harness = Harness::new(Screen, 300, 200);
    harness.settle();
    let at = |(x, y): (i32, i32)| i32::from(harness.pixel(x, y)[1]);
    let apart = at(OVER_WHITE) - at(OVER_BLACK);
    assert!((40..128).contains(&apart), "黑白两边差 {apart}");
}

/// 收起时一路变清楚：每一帧只变一点，收完就是原来的画面。整块淡着画的话读不到底下的内容，淡入的最后一帧会突然糊开。
#[test]
fn the_glass_clears_a_little_every_frame_until_nothing_is_left() {
    let mut harness = Harness::new(Screen, 300, 200);
    harness.settle();
    // 紧挨着黑白交界：糊开时是灰的，清楚时是黑的。
    let seam = (145, 164);
    let shown = harness.pixel(seam.0, seam.1);
    harness.wait_for_wakeup();
    let mut greys = vec![i32::from(shown[1])];
    while harness.wants_frame() {
        harness.frame();
        greys.push(i32::from(harness.pixel(seam.0, seam.1)[1]));
    }
    let whole = greys[0] - greys[greys.len() - 1];
    let jump = greys.windows(2).map(|two| two[0] - two[1]).max();
    assert_eq!(
        harness.pixel(seam.0, seam.1),
        [0, 0, 0, 255],
        "收完露着原来的"
    );
    assert!(
        whole > 40 && jump.is_some_and(|jump| jump * 2 < whole),
        "{greys:?}"
    );
}
