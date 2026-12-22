//! 输入框的边上：空着时按退格交给 `on_backspace_when_empty`；光标已经在最后时按 → 或 End：交给 `on_past_end`（收下接在后面的建议），不挪光标；光标不在最后、选着字
//! 时照常挪。每一帧照样核对两条不变量（见 [`super::harness`]）。

use tondo::{InputEvent, Key, KeyInput, Modifiers};

use super::harness::Harness;
use crate::{text_input, App, Element, WindowId};

#[derive(Default)]
struct Field {
    value: String,
    accepted: u32,
    tag_removed: u32,
}

impl App for Field {
    fn view(&self, _window: WindowId) -> Element<Self> {
        text_input(self.value.as_str())
            .focused(true)
            .on_change(|app: &mut Field, value| app.value = value)
            .on_backspace_when_empty(|app: &mut Field| app.tag_removed += 1)
            .on_past_end(|app: &mut Field| {
                app.accepted += 1;
                app.value.push_str("uments");
            })
            .into()
    }
}

fn key(harness: &mut Harness<Field>, key: Key) {
    harness.send(InputEvent::Key(KeyInput {
        key,
        text: None,
        modifiers: Modifiers::default(),
    }));
    harness.settle();
}

fn typed(harness: &mut Harness<Field>, text: &str) {
    harness.send(InputEvent::Key(KeyInput {
        key: Key::Other,
        text: Some(text.into()),
        modifiers: Modifiers::default(),
    }));
    harness.settle();
}

#[test]
fn right_at_the_end_takes_the_suggestion_and_elsewhere_moves_the_cursor() {
    let mut harness = Harness::new(Field::default(), 300, 60);
    harness.settle();
    typed(&mut harness, "Doc");
    // 光标不在最后：→ 只挪光标。
    key(&mut harness, Key::Left);
    key(&mut harness, Key::Right);
    assert_eq!(harness.runtime.app().accepted, 0);
    // 在最后了：→ 收下。
    key(&mut harness, Key::Right);
    assert_eq!(harness.runtime.app().accepted, 1);
    assert_eq!(harness.runtime.app().value, "Documents");
    // End 也一样；收下以后光标还在最后，打的字接在后面。
    key(&mut harness, Key::End);
    assert_eq!(harness.runtime.app().accepted, 2);
    typed(&mut harness, "/");
    assert_eq!(harness.runtime.app().value, "Documentsuments/");
}

#[test]
fn backspace_reaches_the_app_only_once_the_field_is_already_empty() {
    let mut harness = Harness::new(Field::default(), 300, 60);
    harness.settle();
    typed(&mut harness, "D");
    key(&mut harness, Key::Backspace);
    assert_eq!(harness.runtime.app().value, "");
    assert_eq!(harness.runtime.app().tag_removed, 0, "删的是最后一个字");
    key(&mut harness, Key::Backspace);
    assert_eq!(harness.runtime.app().tag_removed, 1);
}
