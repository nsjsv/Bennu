//! 同一个地方换成另一样东西（[`crate::swap`]、[`crate::fade_in`]）：旧的淡掉期间不接输入、淡完拿掉；没换的不动。
//! 每一帧照样核对两条不变量（见 [`super::harness`]）。

use tondo::{InputEvent, Key, KeyInput, Modifiers};

use super::harness::Harness;
use crate::{
    button, fade_in, swap, text, text_input, App, Button, Element, TextInput, WindowId, MAIN_WINDOW,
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

/// 换了一种看法的文件区。
struct Folder {
    columns: bool,
    name: &'static str,
}

impl App for Folder {
    fn view(&self, _window: WindowId) -> Element<Self> {
        fade_in(Element::from(text(self.name)).key(self.columns)).into()
    }
}

#[test]
fn only_a_different_kind_of_content_fades_in() {
    let folder = Folder {
        columns: false,
        name: "甲",
    };
    let mut harness = Harness::new(folder, 200, 60);
    harness.frame();
    assert_eq!(
        harness.runtime.opacities_of::<crate::Text>(MAIN_WINDOW),
        [1.0]
    );
    harness.settle();
    harness.change(|app| app.name = "乙");
    harness.frame();
    assert_eq!(
        harness.runtime.opacities_of::<crate::Text>(MAIN_WINDOW),
        [1.0]
    );
    harness.settle();
    harness.change(|app| app.columns = true);
    harness.frame();
    let fading = harness.runtime.opacities_of::<crate::Text>(MAIN_WINDOW)[0];
    assert!(fading < 1.0, "{fading}");
    harness.settle();
    assert_eq!(
        harness.runtime.opacities_of::<crate::Text>(MAIN_WINDOW),
        [1.0]
    );
}
