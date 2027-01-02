//! 「更多」的菜单开着时，这一排变了、窗口变了：菜单里总是现在收进去的那几个。几个里选一个的，底下那块滑过去。

use tondo::{Application, InputEvent, Key, KeyInput, Modifiers, Size};

use super::harness::Harness;
use crate::{
    choice_row, menu_item, overflow_row, reveal, space, text, App, Element, Text, WindowId, Yields,
    MAIN_WINDOW,
};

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
            overflow_row(
                items,
                space(TILE, TILE),
                "更多",
                move |_: &Bar, folded| {
                    let pick = |name: &'static str| {
                        menu_item(name).on_press(move |bar: &mut Bar| bar.picked.push(name))
                    };
                    folded.iter().map(|index| pick(names[*index])).collect()
                }
            ),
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

struct Choices(Option<usize>);

impl App for Choices {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let tiles = (0..3).map(|_| space(TILE, TILE).into()).collect();
        crate::column![choice_row(tiles, self.0), space(1.0, 1.0)].into()
    }
}

/// 三格各自正中的颜色。
fn grounds(harness: &Harness<Choices>) -> [[u8; 4]; 3] {
    [0, 1, 2].map(|tile| harness.pixel(20 + 40 * tile, 20))
}

/// 换了选着的，底下那块从原来那个滑到新的那个，经过中间。
#[test]
fn the_ground_slides_from_one_choice_to_the_next() {
    let mut harness = Harness::new(Choices(Some(0)), 200, 60);
    harness.settle();
    let [ground, bare, _] = grounds(&harness);
    assert_ne!(ground, bare);
    harness.change(|choices| choices.0 = Some(2));
    let mut crossed = false;
    while harness.wants_frame() {
        harness.frame();
        crossed |= grounds(&harness)[1] == ground;
    }
    assert!(crossed, "从中间那个底下经过");
    assert_eq!(grounds(&harness), [bare, bare, ground]);
}

/// 一个都没选着了，那块在原处淡掉；再选上别的时在那里淡出来，不从老地方滑过去。
#[test]
fn the_ground_fades_where_it_was_when_nothing_is_chosen() {
    let mut harness = Harness::new(Choices(Some(0)), 200, 60);
    harness.settle();
    let [ground, bare, _] = grounds(&harness);
    harness.change(|choices| choices.0 = None);
    harness.frame();
    harness.frame();
    assert_ne!(grounds(&harness)[0], bare, "不是一下没了");
    harness.settle();
    assert_eq!(grounds(&harness), [bare; 3]);

    harness.change(|choices| choices.0 = Some(2));
    while harness.wants_frame() {
        harness.frame();
        assert_eq!(grounds(&harness)[..2], [bare; 2]);
    }
    assert_eq!(grounds(&harness)[2], ground);
}

struct Status {
    says: bool,
}

impl App for Status {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let size = self.says.then(|| text("30.6 MiB").into());
        let items = vec![(reveal(size).into(), Yields::Narrows)];
        overflow_row(items, space(TILE, TILE), "更多", |_: &Status, _| {
            Vec::new()
        })
        .into()
    }
}

/// 一段字从旁边撑出来时一直是整句，只是还有一截没露出来：不先省略、再补全。
#[test]
fn words_sliding_in_are_whole_all_the_way() {
    let mut harness = Harness::new(Status { says: false }, 300, HEIGHT);
    harness.settle();
    harness.change(|status| status.says = true);
    let mut widths = Vec::new();
    while harness.wants_frame() {
        harness.frame();
        let words = harness.runtime.bounds_of::<Text>(MAIN_WINDOW);
        widths.extend(words.first().map(|words| words.width));
    }
    widths.dedup();
    assert_eq!(widths.len(), 1, "{widths:?}");
}
