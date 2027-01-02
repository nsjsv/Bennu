//! 照片底边上的说明（[`crate::hover_caption`]）：停一会儿才出，划过去的不出，留着的一直在；没露着时不排、点不到。

use std::time::Duration;

use tondo::{Application, InputEvent};

use super::harness::Harness;
use crate::{column, fill, hover_caption, space, App, Element, Text, WindowId, MAIN_WINDOW};

struct Photos {
    chosen: Option<usize>,
}

impl App for Photos {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let photo = |index: usize| {
            crate::container(
                hover_caption(space(fill(), fill()), crate::text("名字"))
                    .kept(self.chosen == Some(index)),
            )
            .height(100.0)
            .into()
        };
        column((0..3).map(photo).collect()).into()
    }
}

/// 哪几张露着名字，连淡着的。
fn named(harness: &Harness<Photos>) -> Vec<bool> {
    let captions = harness.tree().collect(|widget| {
        let widget = widget.as_any();
        widget.is::<crate::HoverCaption<Photos>>()
    });
    let caption = |photo| harness.tree().children(photo)[1];
    (captions.into_iter())
        .map(|photo| harness.tree().opacity(caption(photo)) > 0.0)
        .collect()
}

fn point(harness: &mut Harness<Photos>, y: f64) {
    harness.send(InputEvent::PointerMoved { x: 50.0, y });
    harness.settle();
}

fn rest(harness: &mut Harness<Photos>) {
    while harness.runtime.next_wakeup(MAIN_WINDOW).is_some() {
        harness.wait_for_wakeup();
        harness.settle();
    }
}

#[test]
fn a_name_shows_where_the_pointer_rests_and_not_where_it_passes() {
    let mut harness = Harness::new(Photos { chosen: None }, 200, 300);
    harness.settle();
    assert_eq!(named(&harness), [false; 3]);
    assert!(
        harness
            .runtime
            .bounds_of::<Text>(MAIN_WINDOW)
            .iter()
            .all(|name| name.width == 0),
        "没露着的不排"
    );
    point(&mut harness, 50.0);
    harness.now += Duration::from_millis(40);
    point(&mut harness, 150.0);
    assert_eq!(named(&harness), [false; 3], "划过去的不出");
    rest(&mut harness);
    assert_eq!(named(&harness), [false, true, false]);
    harness.send(InputEvent::PointerLeft);
    harness.settle();
    rest(&mut harness);
    assert_eq!(named(&harness), [false; 3]);
}

#[test]
fn the_name_of_what_is_chosen_stays() {
    let mut harness = Harness::new(Photos { chosen: Some(0) }, 200, 300);
    harness.frame();
    assert_eq!(
        named(&harness),
        [true, false, false],
        "一开始就选着的不淡入"
    );
    harness.change(|photos| photos.chosen = Some(2));
    harness.settle();
    assert_eq!(named(&harness), [false, false, true]);
}
