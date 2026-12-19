//! 一块里的快捷键（[`crate::shortcuts`]）：焦点在里面的输入框上时，输入框不用的键（F3）交到这里，打的字照常进框。

use tondo::{InputEvent, Key, KeyInput, Modifiers};

use super::harness::Harness;
use crate::{shortcuts, text_input, App, Element, WindowId};

#[derive(Default)]
struct Bar {
    query: String,
    steps: usize,
}

impl App for Bar {
    fn view(&self, _window: WindowId) -> Element<Self> {
        shortcuts(
            text_input(self.query.clone())
                .focused(true)
                .on_change(|app: &mut Bar, query| app.query = query),
            |input| {
                (input.key == Key::Function(3))
                    .then(|| Box::new(|app: &mut Bar| app.steps += 1) as crate::KeyAction<Bar>)
            },
        )
        .into()
    }
}

fn key(key: Key, text: Option<&str>) -> InputEvent {
    InputEvent::Key(KeyInput {
        key,
        text: text.map(str::to_owned),
        modifiers: Modifiers::default(),
    })
}

#[test]
fn keys_the_input_does_not_use_reach_the_shortcuts() {
    let mut harness = Harness::new(Bar::default(), 300, 60);
    harness.settle();
    harness.send(key(Key::Other, Some("a")));
    harness.send(key(Key::Function(3), None));
    harness.settle();
    assert_eq!(harness.runtime.app().query, "a", "打的字进了框");
    assert_eq!(harness.runtime.app().steps, 1, "F3 交到了快捷键");
}
