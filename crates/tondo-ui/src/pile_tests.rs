//! 书架用的几样：叠成一摞的（[`crate::pile`]）、宽跟着内容走的（[`crate::fluid`]）、拖着东西进了窗口就先亮起来的
//! （[`crate::DropArea::awaiting`]）。来去、变宽都不跳。

use tondo::{DragOrigin, InputEvent, TransferKinds};

use super::harness::Harness;
use crate::{
    drop_area, fluid, pile, space, App, Corner, DropArea, Element, Fluid, Space, WindowId,
    MAIN_WINDOW,
};

const CARD: f32 = 20.0;
const STEP: i32 = 4;

struct Tray {
    cards: Vec<u32>,
    /// 应用听到的：拖着的东西进来、走了。
    heard: Vec<Option<(TransferKinds, DragOrigin)>>,
}

impl App for Tray {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let cards = self.cards.iter();
        let cards = cards.map(|card| Element::from(space(CARD, CARD)).key(card));
        drop_area(
            fluid(pile(cards.collect())),
            |_: &Tray, _| TransferKinds::FILES,
            |_, _, _| {},
        )
        .lit(Corner::Control)
        .awaiting(self.heard.last().is_some_and(Option::is_some))
        .into()
    }

    fn dragged_in(&mut self, _window: WindowId, dragged: Option<(TransferKinds, DragOrigin)>) {
        self.heard.push(dragged);
    }
}

fn tray(cards: &[u32]) -> Harness<Tray> {
    let app = Tray {
        cards: cards.to_vec(),
        heard: Vec::new(),
    };
    let mut harness = Harness::new(app, 300, 100);
    harness.settle();
    harness
}

fn cards(harness: &Harness<Tray>) -> Vec<i32> {
    let cards = harness.runtime.bounds_of::<Space>(MAIN_WINDOW);
    cards.iter().map(|card| card.x).collect()
}

fn width(harness: &Harness<Tray>) -> i32 {
    harness.runtime.bounds_of::<Fluid<Tray>>(MAIN_WINDOW)[0].width
}

#[test]
fn cards_slide_over_as_the_pile_grows_and_its_width_follows_without_a_jump() {
    let mut harness = tray(&[1]);
    assert_eq!((cards(&harness), width(&harness)), (vec![0], CARD as i32));
    for (shown, resting) in [
        (vec![1, 2, 3], vec![0, STEP, 2 * STEP]),
        (vec![2, 3, 4], vec![0, STEP, 2 * STEP]),
        (vec![4], vec![0]),
    ] {
        let mut before = width(&harness);
        harness.change(|app| app.cards = shown);
        while harness.wants_frame() {
            harness.frame();
            let now = width(&harness);
            assert!((now - before).abs() <= STEP, "从 {before} 跳到 {now}");
            before = now;
        }
        let whole = CARD as i32 + resting.last().expect("总有一张");
        assert_eq!((cards(&harness), before), (resting, whole));
    }
}

#[test]
fn a_drop_area_lights_up_halfway_while_something_is_dragged_over_the_window() {
    let mut harness = tray(&[1]);
    let lit = |harness: &Harness<Tray>| {
        let area = harness.runtime.bounds_of::<DropArea<Tray>>(MAIN_WINDOW)[0];
        harness.pixel(area.x + area.width / 2, area.y + area.height / 2)
    };
    let dark = lit(&harness);
    let files = (TransferKinds::FILES, DragOrigin::OtherApp);
    harness.send(InputEvent::DragEntered {
        x: 200.0,
        y: 80.0,
        offered: files.0,
        origin: files.1,
    });
    harness.settle();
    let waiting = lit(&harness);
    assert_ne!(waiting, dark, "还没到上面就亮起来");
    harness.send(InputEvent::DragMoved { x: 10.0, y: 10.0 });
    harness.settle();
    let over = lit(&harness);
    assert!(over != waiting && over != dark, "停在上面更亮");
    harness.send(InputEvent::DragLeft);
    harness.settle();
    assert_eq!(lit(&harness), dark);
    assert_eq!(
        harness.runtime.app().heard,
        [Some(files), None],
        "挪的时候不说"
    );
}
