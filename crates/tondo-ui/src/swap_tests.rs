//! 同一个地方换成另一样东西（[`crate::swap`]）：旧的淡掉期间不接输入、淡完拿掉；没换的不动。新的还没读好时旧的留着。
//! 每一帧照样核对两条不变量（见 [`super::harness`]）。

use std::time::Duration;

use tondo::{Application, InputEvent, Key, KeyInput, Modifiers, PointerButton};

use super::harness::Harness;
use crate::{
    awaiting, button, column, context_menu, fill, layers, menu_item, see_through, space, swap,
    text, text_input, unfold, App, Button, Element, Text, TextInput, WindowId, MAIN_WINDOW,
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

/// 看文件的地方：读着时是 `None`，读好了是它的名字。读着时上面滑出一条工具条。
struct Reader {
    ready: Option<&'static str>,
    /// 读好了的马上就在，不淡入。
    at_once: bool,
}

const TOOLS: i32 = 20;

impl App for Reader {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let (tools, shown) = match self.ready {
            Some(name) => {
                let shown = swap(Element::from(text(name)).key(name));
                (
                    None,
                    match self.at_once {
                        true => shown,
                        false => shown.fading_in(),
                    },
                )
            }
            None => (
                Some(space(fill(), TOOLS).into()),
                awaiting(text("Loading"), PATIENCE),
            ),
        };
        column![unfold(tools), shown].width(fill()).into()
    }
}

/// 画着的字各多浓。
fn shown(harness: &Harness<Reader>) -> Vec<f32> {
    harness.runtime.opacities_of::<Text>(MAIN_WINDOW)
}

fn reader() -> Harness<Reader> {
    let reading = Reader {
        ready: Some("甲"),
        at_once: false,
    };
    let mut harness = Harness::new(reading, 200, 60);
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

/// 等的时候旧的还盖着，新的马上在底下也看不出蹦；提示露面以后底下是空的，要淡入。
#[test]
fn what_comes_after_the_hint_fades_in_even_when_it_usually_is_there_at_once() {
    for hinted in [false, true] {
        let mut harness = reader();
        harness.change(|app| (app.ready, app.at_once) = (None, true));
        harness.settle();
        if hinted {
            harness.wait_for_wakeup();
            harness.settle();
        }
        harness.change(|app| app.ready = Some("乙"));
        harness.frame();
        let arrived = shown(&harness)[0];
        assert_eq!(arrived < 1.0, hinted, "{arrived}");
        harness.settle();
        assert_eq!(shown(&harness), vec![1.0]);
    }
}

/// 一张张看的图：读好了是它的名字，还没读好时是个图标。
struct Pictures {
    shown: &'static str,
    ready: bool,
}

const ICON: &str = "图标";

impl App for Pictures {
    fn view(&self, _window: WindowId) -> Element<Self> {
        match self.ready {
            true => swap(Element::from(text(self.shown)).key(self.shown)),
            false => swap(Element::from(text(ICON)).key(ICON)).holding(PATIENCE),
        }
        .into()
    }
}

/// 垫着的图标：前面什么都没有时马上就在；前面有图时先不露面，图好了从原来那张直接换过去，读得久了才换成它。
#[test]
fn a_stand_in_shows_only_when_nothing_better_is_there() {
    let looks = |harness: &Harness<Pictures>| harness.runtime.opacities_of::<Text>(MAIN_WINDOW);
    let first = Pictures {
        shown: "甲",
        ready: false,
    };
    let mut harness = Harness::new(first, 200, 60);
    harness.frame();
    assert_eq!(looks(&harness), vec![1.0]);
    harness.change(|app| app.ready = true);
    harness.settle();

    for quick in [true, false] {
        harness.change(|app| app.ready = false);
        harness.settle();
        assert_eq!(looks(&harness), vec![0.0, 1.0], "图标没露面，原来那张还在");
        match quick {
            true => harness.change(|app| (app.shown, app.ready) = ("乙", true)),
            false => harness.wait_for_wakeup(),
        }
        harness.frame();
        let [new, old] = looks(&harness)[..] else {
            panic!("原来那张还在淡掉")
        };
        assert!(
            new == 1.0 && old > 0.5,
            "新的马上在底下，不透出底色：{new} {old}"
        );
        harness.settle();
        assert_eq!(looks(&harness), vec![1.0]);
    }
}

/// 旧的可能自己铺着底色（列表）：停在原处就把滑出来的那一条盖住了。
#[test]
fn what_is_kept_while_waiting_makes_room_for_what_slides_in_above() {
    let mut harness = reader();
    let tops = |harness: &Harness<Reader>| -> Vec<i32> {
        let bounds = harness.runtime.bounds_of::<Text>(MAIN_WINDOW);
        bounds.iter().map(|text| text.y).collect()
    };
    assert_eq!(tops(&harness), vec![0]);
    harness.change(|app| app.ready = None);
    harness.settle();
    assert_eq!(tops(&harness), vec![TOOLS, TOOLS]);

    harness.change(|app| app.ready = Some("乙"));
    harness.frame();
    harness.frame();
    let [new, old] = tops(&harness)[..] else {
        panic!("旧的还没淡完");
    };
    assert!(new < TOOLS);
    assert_eq!(old, TOOLS, "淡掉时停住");
}

/// 三个标签，每个看着一个文件夹（一层层的路径）；读着的是 `tab` 那个。
struct Folders {
    tab: usize,
    path: Vec<&'static str>,
}

impl App for Folders {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let outer = (0..self.path.len()).map(|depth| self.path[..depth].to_vec());
        let shown = Element::from(text(self.path.concat())).key(&self.path);
        let folder = swap(shown).nested(outer);
        swap(Element::from(folder).key(self.tab))
            .in_row(self.tab)
            .into()
    }
}

/// 走进去、换到右边的标签从右边来，出来、换到左边的从左边来，不分先后的原地换；挪的时候一直往自己的地方走，不来回。
#[test]
fn what_lies_ahead_comes_from_the_right_and_what_lies_behind_from_the_left() {
    let start = Folders {
        tab: 1,
        path: vec!["a", "b"],
    };
    let mut harness = Harness::new(start, 300, 60);
    harness.settle();
    let mut turns = |change: fn(&mut Folders)| {
        harness.change(change);
        harness.frame();
        let at = |harness: &Harness<Folders>| harness.runtime.bounds_of::<Text>(MAIN_WINDOW)[0].x;
        let mut steps = vec![at(&harness)];
        while harness.wants_frame() {
            harness.frame();
            steps.push(at(&harness));
        }
        assert!(
            steps.windows(2).all(|pair| pair[1].abs() <= pair[0].abs()),
            "{steps:?}"
        );
        assert_eq!(*steps.last().expect("画了几帧"), 0);
        assert_eq!(harness.runtime.bounds_of::<Text>(MAIN_WINDOW).len(), 1);
        steps[0].signum()
    };
    assert_eq!(
        turns(|app| app.path = vec!["a", "b", "c", "d"]),
        1,
        "走进去"
    );
    assert_eq!(turns(|app| app.path = vec!["a", "b"]), -1, "走出来");
    assert_eq!(turns(|app| app.path = vec!["a", "z"]), 0, "旁边的");
    assert_eq!(turns(|app| app.tab = 2), 1, "右边的标签");
    assert_eq!(turns(|app| app.tab = 0), -1, "左边的标签");
}

/// 少动画时换上的头一帧就是最后的样子，旧的不在旁边露一下：换标签、进出文件夹都是（原来头一帧画的是起点，新旧错开
/// 叠着闪一下）。
#[test]
fn with_reduced_motion_the_first_frame_already_shows_only_the_new_content() {
    let start = Folders {
        tab: 1,
        path: vec!["a", "b"],
    };
    let mut harness = Harness::new(start, 300, 60);
    harness.runtime.system_settings(tondo::SystemSettings {
        reduced_motion: true,
        ..tondo::SystemSettings::default()
    });
    harness.settle();
    let changes: [fn(&mut Folders); 4] = [
        |app| app.path = vec!["a", "b", "c"],
        |app| app.path = vec!["a"],
        |app| app.tab = 2,
        |app| app.tab = 0,
    ];
    for change in changes {
        harness.change(change);
        harness.frame();
        let shown = harness.runtime.bounds_of::<Text>(MAIN_WINDOW);
        assert!(matches!(shown[..], [only] if only.x == 0), "{shown:?}");
    }
    tondo::set_reduced_motion(false);
}

/// 几栏一样的列表里现在看的是哪一栏，每一栏有几项；选中时照着这一栏的项数查。
struct Columns {
    shown: usize,
    rows: [usize; 2],
    chosen: Option<(usize, usize)>,
}

impl App for Columns {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let shown = self.shown;
        let rows = crate::list(self.rows[shown], 20.0, |_: &Columns, index| {
            text(format!("{index}")).into()
        });
        let rows = rows.focused(true);
        let rows = rows.on_select(move |app: &mut Columns, selection| {
            let row = selection.cursor().expect("方向键选中的有一个");
            assert!(row < app.rows[shown], "第 {shown} 栏已经没有第 {row} 项");
            app.chosen = Some((shown, row));
        });
        swap(Element::from(rows).key(shown)).into()
    }
}

/// 换走了的那一份是照换之前的状态生成的：换完还没画下一帧就来了按键，要交给新的，不能让旧的拿着旧回调去问新状态。
#[test]
fn a_key_before_the_next_frame_goes_to_what_was_swapped_in() {
    let columns = Columns {
        shown: 0,
        rows: [3, 2],
        chosen: None,
    };
    let mut harness = Harness::new(columns, 200, 100);
    harness.settle();
    harness.change(|app| {
        app.shown = 1;
        app.rows[0] = 0;
    });

    harness.send(InputEvent::Key(KeyInput {
        key: Key::Down,
        text: None,
        modifiers: Modifiers::default(),
    }));

    assert_eq!(harness.runtime.app().chosen, Some((1, 0)));
}

/// 同一样东西的两种画法：头一个直接在，换的时候一起看得见，一个淡掉一个淡入。
struct Face {
    drawn: &'static str,
}

impl App for Face {
    fn view(&self, _window: WindowId) -> Element<Self> {
        swap(Element::from(text(self.drawn)).key(self.drawn))
            .crossfading()
            .into()
    }
}

#[test]
fn two_drawings_of_one_thing_crossfade_and_the_first_is_there_at_once() {
    let mut harness = Harness::new(Face { drawn: "图标" }, 200, 60);
    let shown = |harness: &Harness<Face>| harness.runtime.opacities_of::<Text>(MAIN_WINDOW);
    harness.frame();
    assert_eq!(shown(&harness), [1.0]);
    harness.settle();

    harness.change(|app| app.drawn = "缩略图");
    harness.frame();
    harness.frame();
    let both = shown(&harness);
    assert!(
        matches!(both[..], [new, old] if new > 0.0 && new < 1.0 && old > 0.0 && old < 1.0),
        "{both:?}"
    );
    harness.settle();
    assert_eq!(shown(&harness), [1.0]);
}

/// 一个能换走的文件夹，上面能点右键。
struct Folder {
    name: &'static str,
    /// 换的时候旧的留下来淡掉，还是一下拿掉。
    fades: bool,
    menu_open: bool,
}

impl App for Folder {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let content = context_menu(
            text(self.name).width(fill()).height(fill()),
            |_: &Folder| vec![menu_item("打开").on_press(|_: &mut Folder| {})],
        )
        .on_open(|folder: &mut Folder| folder.menu_open = true)
        .on_close(|folder: &mut Folder| folder.menu_open = false);
        let content = Element::from(content).key(self.name);
        match self.fades {
            true => swap(content).into(),
            false => column![content].height(fill()).into(),
        }
    }
}

/// 右键和换走落在同一帧里：菜单还没排过，交出去就是一块没有大小的面，合成器当成出错断开整个程序。
#[test]
fn a_menu_goes_with_the_content_it_belongs_to() {
    for (shown_first, fades) in [(true, true), (false, true), (true, false), (false, false)] {
        let folder = Folder {
            name: "甲",
            fades,
            menu_open: false,
        };
        let mut harness = Harness::new(folder, 300, 200);
        harness.settle();
        harness.point_at(None, 60.0, 60.0);
        harness.send(InputEvent::PointerPressed {
            x: 60.0,
            y: 60.0,
            button: PointerButton::Secondary,
        });
        if shown_first {
            harness.settle();
            assert_eq!(harness.runtime.popups(MAIN_WINDOW).len(), 1);
        }

        assert!(harness.runtime.app().menu_open);

        harness.change(|folder| folder.name = "乙");
        harness.frame();

        let popups = harness.runtime.popups(MAIN_WINDOW);
        assert!(
            popups.iter().all(|popup| popup.closing),
            "收起中的才留着：{popups:?}"
        );
        assert_eq!(popups.len(), usize::from(shown_first));
        assert!(!harness.runtime.app().menu_open, "菜单没了，应用得知道");
        harness.settle();
        assert!(harness.runtime.popups(MAIN_WINDOW).is_empty());
    }
}

/// 压在按钮上面的一句话，看得穿；换成另一个按钮就接得住。
struct Noted {
    offering: bool,
    pressed: Vec<&'static str>,
}

impl App for Noted {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let under = button("底下")
            .on_press(|app: &mut Noted| app.pressed.push("底下"))
            .width(fill());
        let over: Element<Self> = match self.offering {
            true => button("上面")
                .on_press(|app: &mut Noted| app.pressed.push("上面"))
                .width(fill())
                .into(),
            false => see_through(text("一句话").width(fill())),
        };
        layers(vec![
            under.into(),
            swap(over.key(self.offering)).fading_in().into(),
        ])
        .into()
    }
}

/// 换进来的看得穿，它外面这一层也看得穿：点到的是底下的。
#[test]
fn what_lies_under_see_through_content_is_still_within_reach() {
    let app = Noted {
        offering: false,
        pressed: Vec::new(),
    };
    let mut harness = Harness::new(app, 300, 60);
    harness.settle();
    harness.click(20.0, 10.0);
    harness.change(|app| app.offering = true);
    harness.settle();
    harness.click(20.0, 10.0);
    assert_eq!(harness.runtime.app().pressed, ["底下", "上面"]);
}
