//! 同一个地方换成另一样东西（[`crate::swap`]）：旧的淡掉期间不接输入、淡完拿掉；没换的不动。新的还没读好时旧的留着。
//! 每一帧照样核对两条不变量（见 [`super::harness`]）。

use std::time::Duration;

use tondo::{InputEvent, Key, KeyInput, Modifiers};

use super::harness::Harness;
use crate::{
    awaiting, button, swap, text, text_input, App, Button, Element, Text, TextInput, WindowId,
    MAIN_WINDOW,
};

/// 一条地址栏：平时是一个按钮，点了改成输入框。
#[derive(Default)]
struct Address {
    editing: bool,
    draft: String,
}

impl App for Address {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let content: Element<Self> = match self.editing {
            true => text_input(self.draft.as_str())
                .focused(true)
                .on_change(|app: &mut Address, draft| app.draft = draft)
                .into(),
            false => button("主目录")
                .on_press(|app: &mut Address| app.editing = true)
                .into(),
        };
        swap(content.key(self.editing)).into()
    }
}

fn typed(harness: &mut Harness<Address>, letter: &str) {
    harness.send(InputEvent::Key(KeyInput {
        key: Key::Other,
        text: Some(letter.to_owned()),
        modifiers: Modifiers::default(),
    }));
}

#[test]
fn the_old_content_fades_away_without_taking_input() {
    let mut harness = Harness::new(Address::default(), 300, 60);
    harness.settle();
    let fields = |harness: &Harness<Address>| {
        let runtime = &harness.runtime;
        (
            runtime.bounds_of::<Button<Address>>(MAIN_WINDOW).len(),
            runtime.bounds_of::<TextInput<Address>>(MAIN_WINDOW).len(),
        )
    };
    harness.click(20.0, 20.0);
    harness.settle();
    assert_eq!(fields(&harness), (0, 1));
    typed(&mut harness, "a");
    assert_eq!(harness.runtime.app().draft, "a");

    harness.change(|app| app.editing = false);
    harness.frame();
    assert_eq!(fields(&harness), (1, 1), "输入框还在淡掉");
    typed(&mut harness, "b");
    assert_eq!(harness.runtime.app().draft, "a");
    harness.settle();
    assert_eq!(fields(&harness), (1, 0));
}

const PATIENCE: Duration = Duration::from_millis(500);

/// 看文件的地方：读着时是 `None`，读好了是它的名字。
struct Reader {
    ready: Option<&'static str>,
}

impl App for Reader {
    fn view(&self, _window: WindowId) -> Element<Self> {
        match self.ready {
            Some(name) => swap(Element::from(text(name)).key(name)).fading_in().into(),
            None => awaiting(text("Loading"), PATIENCE).into(),
        }
    }
}

/// 画着的字各多浓。
fn shown(harness: &Harness<Reader>) -> Vec<f32> {
    harness.runtime.opacities_of::<Text>(MAIN_WINDOW)
}

fn reader() -> Harness<Reader> {
    let mut harness = Harness::new(Reader { ready: Some("甲") }, 200, 60);
    harness.settle();
    assert_eq!(shown(&harness), vec![1.0]);
    harness
}

#[test]
fn a_quick_wait_keeps_the_old_content_until_the_new_fades_in() {
    let mut harness = reader();
    harness.change(|app| app.ready = None);
    harness.settle();
    assert_eq!(shown(&harness), vec![0.0, 1.0], "提示没露面，旧的还在");

    harness.change(|app| app.ready = Some("乙"));
    let mut frames = Vec::new();
    while harness.wants_frame() {
        harness.frame();
        frames.push(shown(&harness));
    }
    let crossing = frames
        .iter()
        .filter(|frame| matches!(frame[..], [new, old] if new > 0.0 && old > 0.0 && old < 1.0))
        .count();
    assert!(crossing > 0, "有几帧两样都看得见：{frames:?}");
    assert_eq!(shown(&harness), vec![1.0]);
}

#[test]
fn a_long_wait_lets_the_old_content_go_and_shows_the_hint() {
    let mut harness = reader();
    harness.change(|app| app.ready = None);
    harness.settle();
    // 又换了一个还在读的：接着等，不从头计时。
    harness.change(|app| app.ready = None);
    harness.settle();
    harness.wait_for_wakeup();
    harness.settle();
    assert_eq!(shown(&harness), vec![1.0], "只剩提示");
}
