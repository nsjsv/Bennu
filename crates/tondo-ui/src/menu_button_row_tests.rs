//! 菜单最上面那排横按钮：点哪格做哪格的事，键盘走得上去。

use tondo::{Application, InputEvent, Key, KeyInput, Modifiers, PointerButton, PopupSide};

use super::harness::Harness;
use crate::{
    context_menu, menu_buttons, menu_item, row_button, separator, text, App, Element, Icon,
    WindowId, MAIN_WINDOW,
};

const WIDTH: u32 = 400;
const HEIGHT: u32 = 300;

/// 最上面一排横按钮的菜单：两个按钮、下面一项。
#[derive(Default)]
struct Buttoned {
    named: bool,
    pressed: Vec<&'static str>,
}

impl App for Buttoned {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let items = |app: &Buttoned| {
            let press = |name| move |app: &mut Buttoned| app.pressed.push(name);
            vec![
                menu_buttons(
                    "按钮",
                    vec![
                        row_button(Icon::Check, "剪切", press("剪切")),
                        row_button(Icon::Check, "复制", press("复制")),
                    ],
                )
                .named(app.named),
                separator(),
                menu_item("打开").on_press(press("打开")),
            ]
        };
        context_menu(
            text("右键这里").width(crate::fill()).height(crate::fill()),
            items,
        )
        .into()
    }
}

fn open_menu(harness: &mut Harness<Buttoned>) {
    let (x, y, button) = (40.0, 40.0, PointerButton::Secondary);
    harness.point_at(None, x, y);
    harness.send(InputEvent::PointerPressed { x, y, button });
    harness.send(InputEvent::PointerReleased { x, y, button });
    harness.settle();
}

/// 开着菜单，点最上面那一排横着的一处，`at` 从那一排多宽算出离它左边多远。
fn clicked(named: bool, at: impl Fn(f64) -> f64) -> Harness<Buttoned> {
    let desk = Buttoned {
        named,
        pressed: Vec::new(),
    };
    let mut harness = Harness::new(desk, WIDTH, HEIGHT);
    harness.settle();
    open_menu(&mut harness);
    let menu = harness.runtime.popups(MAIN_WINDOW)[0].clone();
    let row = f64::from(menu.body.width) - 12.0;
    let (x, y) = (
        f64::from(menu.body.x) + 6.0 + at(row),
        f64::from(menu.body.y) + 20.0,
    );
    harness.point_at(Some(menu.id), x, y);
    harness.click(x, y);
    harness.settle();
    harness
}

/// 点哪一格做哪一格的事，做完菜单收起；写着名字的两格平分一整行，中间没有点不到的缝。
#[test]
fn a_pressed_button_does_its_thing_and_closes_the_menu() {
    for (along, name) in [
        (0.02, "剪切"),
        (0.49, "剪切"),
        (0.51, "复制"),
        (0.98, "复制"),
    ] {
        let harness = clicked(true, |row| row * along);
        assert_eq!(harness.runtime.app().pressed, [name], "{along}");
        assert!(harness.runtime.popups(MAIN_WINDOW).is_empty());
    }
}

/// 不写名字的只有图标，一格一个方块挨着排在左边，不散开；右边空着的地方点了没反应，菜单也不收。
#[test]
fn buttons_without_names_sit_together_on_the_left() {
    for (x, name) in [
        (5.0, "剪切"),
        (37.0, "剪切"),
        (39.0, "复制"),
        (71.0, "复制"),
    ] {
        let harness = clicked(false, |_| x);
        assert_eq!(harness.runtime.app().pressed, [name], "{x}");
        assert!(harness.runtime.popups(MAIN_WINDOW).is_empty());
    }
    let harness = clicked(false, |row| row - 5.0);
    assert!(harness.runtime.app().pressed.is_empty());
    assert_eq!(harness.runtime.popups(MAIN_WINDOW).len(), 1);
}

/// 键盘从下面的行走上去，左右选按钮。
#[test]
fn the_keyboard_reaches_the_buttons_above_the_rows() {
    let mut harness = Harness::new(Buttoned::default(), WIDTH, HEIGHT);
    harness.settle();
    open_menu(&mut harness);
    for key in [Key::End, Key::Up, Key::Right, Key::Enter] {
        harness.send(InputEvent::Key(KeyInput {
            key,
            text: None,
            modifiers: Modifiers::default(),
        }));
        harness.settle();
    }
    assert_eq!(harness.runtime.app().pressed, ["复制"]);
}

/// 放得多的折到下一行，菜单跟着高；键盘上下在几行中间走，走出去才换到下面的行。
#[test]
fn more_buttons_than_fit_go_on_the_next_line() {
    struct Many(Vec<usize>);
    impl App for Many {
        fn view(&self, _window: WindowId) -> Element<Self> {
            let items = |_: &Many| {
                let button = |index: usize| {
                    let press = move |app: &mut Many| app.0.push(index);
                    row_button(Icon::Check, index.to_string(), press)
                };
                let buttons = menu_buttons("按钮", (0..11).map(button).collect()).named(false);
                vec![buttons, separator(), menu_item("打开").on_press(|_| {})]
            };
            let desk = text("右键这里").width(crate::fill()).height(crate::fill());
            context_menu(desk, items).into()
        }
    }
    let mut harness = Harness::new(Many(Vec::new()), WIDTH, HEIGHT);
    harness.settle();
    let open = |harness: &mut Harness<Many>| {
        let (x, y, button) = (10.0, 10.0, PointerButton::Secondary);
        harness.point_at(None, x, y);
        harness.send(InputEvent::PointerPressed { x, y, button });
        harness.send(InputEvent::PointerReleased { x, y, button });
        harness.settle();
        harness.runtime.popups(MAIN_WINDOW)[0].clone()
    };
    // 一行八格，34 一格：第二行的头一个是第九个。
    let menu = open(&mut harness);
    assert_eq!(menu.body.height, 12 + 2 * 34 + 9 + 34);
    let (x, y) = (
        f64::from(menu.body.x) + 6.0 + 20.0,
        f64::from(menu.body.y) + 6.0 + 34.0 + 17.0,
    );
    harness.point_at(Some(menu.id), x, y);
    harness.click(x, y);
    harness.settle();

    open(&mut harness);
    let mut keys = vec![Key::End, Key::Up];
    keys.extend([Key::Right; 5]);
    // 第六个下面没有第十四个，停在最后一个。
    keys.extend([Key::Down, Key::Enter]);
    for key in keys {
        harness.send(InputEvent::Key(KeyInput {
            key,
            text: None,
            modifiers: Modifiers::default(),
        }));
        harness.settle();
    }
    assert_eq!(harness.runtime.app().0, [8, 10]);
}

/// 一格带子菜单（「复制」→「副本」）、一格不带的菜单，名字都没写出来。
#[derive(Default)]
struct Unfolding(Vec<&'static str>);

impl App for Unfolding {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let items = |_: &Unfolding| {
            let press = |name| move |app: &mut Unfolding| app.0.push(name);
            let more = vec![
                menu_item("副本").on_press(press("副本")),
                menu_item("路径").on_press(press("路径")),
            ];
            let buttons = vec![
                row_button(Icon::Check, "剪切", press("剪切")),
                row_button(Icon::Check, "复制", press("复制")).submenu(more),
            ];
            vec![
                menu_buttons("按钮", buttons).named(false),
                separator(),
                menu_item("打开").on_press(press("打开")),
                menu_item("属性").on_press(press("属性")),
            ]
        };
        let desk = text("右键这里").width(crate::fill()).height(crate::fill());
        context_menu(desk, items).into()
    }
}

/// 开着的菜单和里面第 `cell` 格的正中。
fn unfolding(cell: usize) -> (Harness<Unfolding>, tondo::Popup, (f64, f64)) {
    let mut harness = Harness::new(Unfolding::default(), WIDTH, HEIGHT);
    harness.settle();
    let (x, y, button) = (40.0, 40.0, PointerButton::Secondary);
    harness.point_at(None, x, y);
    harness.send(InputEvent::PointerPressed { x, y, button });
    harness.send(InputEvent::PointerReleased { x, y, button });
    harness.settle();
    let menu = harness.runtime.popups(MAIN_WINDOW)[0].clone();
    let x = f64::from(menu.body.x) + 6.0 + 4.0 + 34.0 * (cell as f64 + 0.5);
    let y = f64::from(menu.body.y) + 6.0 + 17.0;
    harness.point_at(Some(menu.id), x, y);
    harness.settle();
    (harness, menu, (x, y))
}

fn right_press(harness: &mut Harness<Unfolding>, (x, y): (f64, f64)) {
    let button = PointerButton::Secondary;
    harness.send(InputEvent::PointerPressed { x, y, button });
    harness.send(InputEvent::PointerReleased { x, y, button });
    harness.settle();
}

/// 左键直接做它的事，停在上面不展开；右键在它下面展开，点里面的做里面的事，全收起来。
#[test]
fn a_button_acts_on_the_left_button_and_unfolds_on_the_right() {
    let (mut harness, _, spot) = unfolding(1);
    assert_eq!(harness.runtime.popups(MAIN_WINDOW).len(), 1, "停着不展开");
    harness.click(spot.0, spot.1);
    harness.settle();
    assert_eq!(harness.runtime.app().0, ["复制"]);

    let (mut harness, menu, spot) = unfolding(1);
    right_press(&mut harness, spot);
    let popups = harness.runtime.popups(MAIN_WINDOW);
    let [_, submenu] = popups.as_slice() else {
        panic!("展开了一块：{popups:?}");
    };
    assert_eq!(
        (submenu.parent, submenu.side),
        (Some(menu.id), PopupSide::Below)
    );
    assert_eq!((submenu.anchor.width, submenu.anchor.height), (34, 34));
    // 在这一格上晃晃不收；点里面第一项。
    harness.point_at(Some(menu.id), spot.0 + 4.0, spot.1);
    harness.settle();
    assert_eq!(harness.runtime.popups(MAIN_WINDOW).len(), 2);
    let inside = (
        f64::from(submenu.body.x) + 40.0,
        f64::from(submenu.body.y) + 6.0 + 17.0,
    );
    harness.point_at(Some(submenu.id), inside.0, inside.1);
    harness.click(inside.0, inside.1);
    harness.settle();
    assert_eq!(harness.runtime.app().0, ["副本"]);
    assert!(harness.runtime.popups(MAIN_WINDOW).is_empty());
}

/// 没有子菜单的按右键什么也不做；开着的指到别的格上就收起。
#[test]
fn a_right_press_opens_nothing_on_a_button_without_a_submenu() {
    let (mut harness, menu, spot) = unfolding(0);
    right_press(&mut harness, spot);
    assert_eq!(harness.runtime.popups(MAIN_WINDOW).len(), 1);
    assert!(harness.runtime.app().0.is_empty());

    harness.point_at(Some(menu.id), spot.0 + 34.0, spot.1);
    right_press(&mut harness, (spot.0 + 34.0, spot.1));
    assert_eq!(harness.runtime.popups(MAIN_WINDOW).len(), 2);
    harness.point_at(Some(menu.id), spot.0, spot.1);
    harness.settle();
    assert_eq!(harness.runtime.popups(MAIN_WINDOW).len(), 1);
}

/// 键盘上菜单键、Shift+F10 是右键：展开、高亮第一项；左箭头收起来，回到那一格。
#[test]
fn the_menu_key_unfolds_the_button_the_keyboard_is_on() {
    for key in [(Key::Menu, false), (Key::Function(10), true)] {
        let (mut harness, _, _) = unfolding(1);
        let mut press = |key: Key, shift: bool| {
            let modifiers = Modifiers {
                shift,
                ..Modifiers::default()
            };
            let text = None;
            harness.send(InputEvent::Key(KeyInput {
                key,
                text,
                modifiers,
            }));
            harness.settle();
            harness.runtime.popups(MAIN_WINDOW).len()
        };
        assert_eq!(press(key.0, key.1), 2);
        assert_eq!(press(Key::Left, false), 1);
        assert_eq!(press(key.0, key.1), 2);
        press(Key::Down, false);
        press(Key::Enter, false);
        assert_eq!(harness.runtime.app().0, ["路径"]);
    }
}

/// 没写名字的停半秒，名字浮在那一格下面，移开就收；写着名字的不出。
#[test]
fn the_name_of_an_icon_only_button_floats_up_after_a_while() {
    let (mut harness, menu, spot) = unfolding(1);
    let below = (menu.body.x + 6 + 4 + 34 + 17, menu.body.y + 6 + 34 + 4 + 3);
    let before = harness.popup_pixel(menu.id, below.0, below.1);
    harness.wait_for_wakeup();
    harness.settle();
    let shown = harness.popup_pixel(menu.id, below.0, below.1);
    assert_ne!(shown, before, "名字浮出来了");
    harness.point_at(Some(menu.id), spot.0, spot.1 + 34.0 + 9.0);
    harness.settle();
    assert_eq!(harness.popup_pixel(menu.id, below.0, below.1), before);
}
