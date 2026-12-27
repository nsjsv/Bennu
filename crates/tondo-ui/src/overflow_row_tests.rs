//! 「更多」的菜单开着时，这一排变了、窗口变了：菜单里总是现在收进去的那几个。

use tondo::{Application, InputEvent, Key, KeyInput, Modifiers, Size};

use super::harness::Harness;
use crate::{menu_item, overflow_row, space, text, App, Element, WindowId, Yields, MAIN_WINDOW};

const HEIGHT: u32 = 400;
const TILE: f32 = 40.0;

struct Bar {
    names: Vec<&'static str>,
    /// 和菜单无关的状态：变了也要重新描述一遍。
    ticks: u32,
    picked: Vec<&'static str>,
}

impl App for Bar {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let tile = |name: &str| text(name.to_owned()).width(TILE).height(TILE).into();
        let items = self.names.iter().map(|name| (tile(name), Yields::Folds));
        let count = self.ticks.to_string();
        let items = items.chain([(tile(&count), Yields::Never)]).collect();
        let names = self.names.clone();
        crate::column![
            overflow_row(items, space(TILE, TILE), move |_: &Bar, folded| {
                let pick = |name: &'static str| {
                    menu_item(name).on_press(move |bar: &mut Bar| bar.picked.push(name))
                };
                folded.iter().map(|index| pick(names[*index])).collect()
            }),
            space(1.0, 1.0),
        ]
        .into()
    }
}

/// 宽 `width` 的窗口里点开「更多」。
fn opened(width: u32) -> Harness<Bar> {
    let bar = Bar {
        names: vec!["一", "二", "三", "四"],
        ticks: 0,
        picked: Vec::new(),
    };
    let mut harness = Harness::new(bar, width, HEIGHT);
    harness.settle();
    harness.click(f64::from(width) - 20.0, 20.0);
    harness.settle();
    harness
}

fn menu_height(harness: &Harness<Bar>) -> Option<i32> {
    let popups = harness.runtime.popups(MAIN_WINDOW);
    popups.first().map(|menu| menu.body.height)
}

fn pick_first(harness: &mut Harness<Bar>) -> Vec<&'static str> {
    for key in [Key::Home, Key::Enter] {
        harness.send(InputEvent::Key(KeyInput {
            key,
            text: None,
            modifiers: Modifiers::default(),
        }));
    }
    harness.settle();
    harness.runtime.app().picked.clone()
}

#[test]
fn an_open_overflow_menu_keeps_its_items_when_something_else_changes() {
    let mut harness = opened(160);
    let before = menu_height(&harness);
    assert!(before.is_some());
    harness.change(|bar| bar.ticks += 1);
    harness.settle();
    assert_eq!(menu_height(&harness), before);
    // 重新描述了、还没排版时来的按键也落在有东西的菜单上。
    harness.change(|bar| bar.ticks += 1);
    assert_eq!(pick_first(&mut harness), ["三"]);
}

#[test]
fn an_open_overflow_menu_follows_what_is_folded_now() {
    let mut harness = opened(160);
    let two = menu_height(&harness).unwrap();
    let narrower = Size {
        width: 120,
        height: HEIGHT,
    };
    harness.runtime.configure(MAIN_WINDOW, narrower, 1.0);
    harness.resize(narrower.width, narrower.height);
    harness.settle();
    assert!(menu_height(&harness).unwrap() > two);
    assert_eq!(pick_first(&mut harness), ["二"]);

    // 少了一项，收进去的序号还是旧的那一份也不会越界。
    let mut harness = opened(120);
    harness.change(|bar| bar.names.truncate(2));
    harness.settle();
    assert_eq!(
        pick_first(&mut harness),
        Vec::<&str>::new(),
        "都放得下，菜单收起了"
    );
    assert_eq!(menu_height(&harness), None);
}
