//! 等一会儿才淡入的「加载中」（[`crate::delayed`]）：很快就换掉的不露面，等久了才淡入。每一帧照样核对两条不变量
//! （见 [`super::harness`]）。

use std::time::Duration;

use super::harness::Harness;
use crate::{column, delayed, text, App, Element, Text, WindowId, MAIN_WINDOW};

const WAIT: Duration = Duration::from_millis(500);

struct Loading {
    loaded: bool,
}

impl App for Loading {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let body: Element<Self> = match self.loaded {
            true => column![].into(),
            false => delayed(text("Loading"), WAIT).into(),
        };
        column![body].padding(12).into()
    }
}

fn shown(harness: &Harness<Loading>) -> Vec<f32> {
    harness.runtime.opacities_of::<Text>(MAIN_WINDOW)
}

#[test]
fn a_wait_that_ends_quickly_never_shows() {
    let mut harness = Harness::new(Loading { loaded: false }, 200, 80);
    harness.settle();
    assert_eq!(shown(&harness), vec![0.0], "先占着地方、看不见");
    harness.change(|app| app.loaded = true);
    harness.settle();
    assert!(shown(&harness).is_empty());
}

#[test]
fn a_long_wait_fades_in_after_the_delay() {
    let mut harness = Harness::new(Loading { loaded: false }, 200, 80);
    harness.settle();
    assert_eq!(shown(&harness), vec![0.0]);
    harness.wait_for_wakeup();
    let mut frames = Vec::new();
    while harness.wants_frame() {
        harness.frame();
        frames.extend(shown(&harness));
    }
    assert!(
        frames
            .first()
            .is_some_and(|first| *first > 0.0 && *first < 1.0),
        "慢慢浮出来：{frames:?}"
    );
    assert_eq!(shown(&harness), vec![1.0]);
}

#[test]
fn a_new_description_keeps_the_clock_running() {
    let mut harness = Harness::new(Loading { loaded: false }, 200, 80);
    harness.settle();
    // 等着的时候应用换了描述（别处变了）：还是同一处在等，不从头计时。
    harness.change(|app| app.loaded = false);
    harness.settle();
    harness.wait_for_wakeup();
    harness.settle();
    assert_eq!(shown(&harness), vec![1.0]);
}
