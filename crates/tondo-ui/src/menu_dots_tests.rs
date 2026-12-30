//! 菜单里的一排圆点：点一个勾上、再点去掉，菜单留着；名字那一行点不了；键盘左右走、空格勾。每一帧照样核对两条不变量
//! （见 [`super::harness`]）。

use tondo::{Application, InputEvent, Key, KeyInput, Modifiers, PointerButton, Popup};

use super::harness::Harness;
use crate::{
    context_menu, menu_dot, menu_dots, menu_item, nav, nav_sizes, text, App, Dot, Element, Icon,
    WindowId, MAIN_WINDOW,
};

/// 菜单的内边距、一行多高；圆点那一排离行顶多远、一格多大、头一格离行的左边多远（逻辑像素，和菜单里的一样）。
const PADDING: f64 = 6.0;
const ITEM: f64 = 34.0;
const TOP_GAP: f64 = 3.0;
const CELL: f64 = 28.0;
const FIRST_CELL: f64 = 7.0;

/// 十个标签：一行放不下，折成两行。
#[derive(Default)]
struct Desk {
    tagged: [bool; 10],
}

impl App for Desk {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let items = |desk: &Desk| {
            let dots = desk.tagged.iter().enumerate().map(|(index, tagged)| {
                menu_dot(
                    Dot::Gray,
                    format!("标签 {index}"),
                    move |app: &mut Desk| app.tagged[index] ^= true,
                )
                .checked(*tagged)
            });
            vec![
                menu_item("打开").on_press(|_: &mut Desk| {}),
                menu_dots("标签", dots.collect()),
            ]
        };
        context_menu(
            text("右键这里").width(crate::fill()).height(crate::fill()),
            items,
        )
        .into()
    }
}

fn opened() -> (Harness<Desk>, Popup) {
    let mut harness = Harness::new(Desk::default(), 400, 300);
    harness.settle();
    harness.point_at(None, 40.0, 40.0);
    for released in [false, true] {
        let (x, y, button) = (40.0, 40.0, PointerButton::Secondary);
        harness.send(match released {
            false => InputEvent::PointerPressed { x, y, button },
            true => InputEvent::PointerReleased { x, y, button },
        });
    }
    harness.settle();
    let menu = harness.runtime.popups(MAIN_WINDOW)[0].clone();
    (harness, menu)
}

fn click(harness: &mut Harness<Desk>, menu: &Popup, x: f64, y: f64) {
    let (x, y) = (f64::from(menu.body.x) + x, f64::from(menu.body.y) + y);
    harness.point_at(Some(menu.id), x, y);
    harness.click(x, y);
    harness.settle();
}

fn tagged(harness: &Harness<Desk>) -> Vec<usize> {
    let tagged = harness.runtime.app().tagged;
    (0..tagged.len()).filter(|index| tagged[*index]).collect()
}

#[test]
fn a_pressed_dot_is_toggled_and_the_menu_stays_open() {
    let (mut harness, menu) = opened();
    let cell = |column: f64, line: f64| {
        (
            PADDING + FIRST_CELL + (column + 0.5) * CELL,
            PADDING + ITEM + TOP_GAP + (line + 0.5) * CELL,
        )
    };
    let (third, ninth) = (cell(2.0, 0.0), cell(0.0, 1.0));
    click(&mut harness, &menu, third.0, third.1);
    click(&mut harness, &menu, ninth.0, ninth.1);
    assert_eq!(tagged(&harness), [2, 8]);
    click(&mut harness, &menu, third.0, third.1);
    // 名字那一行、第二行空着的地方点了没反应。
    let name = cell(2.0, 2.0);
    click(&mut harness, &menu, name.0, name.1);
    let empty = cell(5.0, 1.0);
    click(&mut harness, &menu, empty.0, empty.1);
    assert_eq!(tagged(&harness), [8]);
    assert_eq!(harness.runtime.popups(MAIN_WINDOW).len(), 1);
}

#[test]
fn left_and_right_walk_along_the_dots() {
    let (mut harness, _) = opened();
    let mut press = |key, text: Option<&str>| {
        harness.send(InputEvent::Key(KeyInput {
            key,
            text: text.map(Into::into),
            modifiers: Modifiers::default(),
        }));
        harness.settle();
    };
    for key in [Key::Down, Key::Down, Key::Right, Key::Right, Key::Left] {
        press(key, None);
    }
    press(Key::Other, Some(" "));
    assert_eq!(tagged(&harness), [1]);
}

/// 侧栏的菜单开着时那几行跟着变了（点了换颜色的圆点）：菜单还是那一块，不关了重开。重开要再抓一次输入，那时手上没有刚按下的
/// 那一下，有的合成器不给，菜单当场没了。
#[test]
fn an_open_nav_menu_is_still_the_same_one_after_the_rows_change() {
    struct Places(u8);
    impl App for Places {
        fn view(&self, _window: WindowId) -> Element<Self> {
            let rows = (0..self.0).map(|row| (format!("位置 {row}"), Icon::Home, row));
            nav(0u8)
                .section("", rows)
                .menu(|_: &Places, _| {
                    let more = menu_dot(Dot::Gray, "多一行", |app: &mut Places| app.0 += 1);
                    vec![menu_dots("颜色", vec![more])]
                })
                .into()
        }
    }
    let mut harness = Harness::new(Places(2), 400, 300);
    harness.settle();
    let (x, y) = (
        60.0,
        f64::from(nav_sizes::TOP + nav_sizes::ROW_HEIGHT * 0.5),
    );
    harness.point_at(None, x, y);
    let button = PointerButton::Secondary;
    harness.send(InputEvent::PointerPressed { x, y, button });
    harness.settle();
    let menu = harness.runtime.popups(MAIN_WINDOW)[0].clone();
    let x = f64::from(menu.body.x) + PADDING + FIRST_CELL + CELL * 0.5;
    let y = f64::from(menu.body.y) + PADDING + TOP_GAP + CELL * 0.5;
    harness.point_at(Some(menu.id), x, y);
    harness.click(x, y);
    harness.settle();
    assert_eq!(harness.runtime.app().0, 3);
    let open: Vec<u64> = (harness.runtime.popups(MAIN_WINDOW).iter())
        .map(|popup| popup.id)
        .collect();
    assert_eq!(open, [menu.id]);
}
