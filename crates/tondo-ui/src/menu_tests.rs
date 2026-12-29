//! 右键菜单、子菜单、键盘：每块菜单是自己的面，子菜单挂在开它的那一块上；点了一项全部收起，
//! 淡出时点不到；合成器收掉菜单时跟着收。每一帧照样核对窗口和每块弹出面（见
//! [`super::harness`]）。

use tondo::{
    Application, InputEvent, Key, KeyInput, Modifiers, PointerButton, Popup, PopupSide, WindowState,
};

use super::harness::Harness;
use crate::{
    context_menu, menu_item, nav_sizes, separator, text, App, Element, WindowId, MAIN_WINDOW,
};

#[derive(Default)]
struct Desk {
    opened: u32,
    sorted_by: Option<&'static str>,
    /// 交到应用手里的键。
    reached_app: Vec<Key>,
}

impl App for Desk {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let items = |_: &Desk| {
            vec![
                menu_item("打开").on_press(|app: &mut Desk| app.opened += 1),
                menu_item("不可用"),
                separator(),
                menu_item("排序").submenu(vec![
                    menu_item("名称").on_press(|app: &mut Desk| app.sorted_by = Some("名称")),
                    menu_item("大小").on_press(|app: &mut Desk| app.sorted_by = Some("大小")),
                ]),
            ]
        };
        context_menu(
            text("右键这里").width(crate::fill()).height(crate::fill()),
            items,
        )
        .into()
    }

    fn shortcut(&mut self, _window: WindowId, input: &KeyInput) -> bool {
        self.reached_app.push(input.key);
        true
    }
}

const WIDTH: u32 = 400;
const HEIGHT: u32 = 300;

fn right_click(harness: &mut Harness<Desk>, x: f64, y: f64) {
    harness.point_at(None, x, y);
    harness.send(InputEvent::PointerPressed {
        x,
        y,
        button: PointerButton::Secondary,
    });
    harness.send(InputEvent::PointerReleased {
        x,
        y,
        button: PointerButton::Secondary,
    });
    harness.settle();
}

/// 菜单开着时，它没用上的左右、翻页键到它为止：底下的列表不跟着走，不然菜单就对着别的了。应用的快捷键照样响。
#[test]
fn keys_that_move_stop_at_an_open_menu() {
    let mut harness = Harness::new(Desk::default(), WIDTH, HEIGHT);
    harness.settle();
    let moves = [Key::Left, Key::Right, Key::PageUp, Key::PageDown];
    right_click(&mut harness, 50.0, 50.0);
    for pressed in moves.into_iter().chain([Key::Delete]) {
        key(&mut harness, pressed);
    }
    assert_eq!(harness.runtime.app().reached_app, [Key::Delete]);
    key(&mut harness, Key::Escape);
    for pressed in moves {
        key(&mut harness, pressed);
    }
    assert_eq!(harness.runtime.app().reached_app[1..], moves);
}

/// 菜单面上第 `row` 行（按行高算，不管分隔线）的中间。
fn row_center(popup: &Popup, top: f64) -> (f64, f64) {
    (
        f64::from(popup.body.x) + 40.0,
        f64::from(popup.body.y) + 6.0 + top,
    )
}

fn key(harness: &mut Harness<Desk>, key: Key) {
    harness.send(InputEvent::Key(KeyInput {
        key,
        text: None,
        modifiers: Modifiers::default(),
    }));
    harness.settle();
}

#[test]
fn a_right_click_opens_a_menu_at_the_pointer_and_an_item_closes_it() {
    let mut harness = Harness::new(Desk::default(), WIDTH, HEIGHT);
    harness.settle();
    right_click(&mut harness, 120.0, 80.0);
    let popups = harness.runtime.popups(MAIN_WINDOW);
    let [menu] = popups.as_slice() else {
        panic!("开着一块菜单：{popups:?}");
    };
    assert_eq!(
        menu.anchor,
        tondo::Rect::new(120, 80, 1, 1),
        "锚在指针那一点"
    );
    assert_eq!(menu.side, PopupSide::Below);
    // 面上：菜单本身不透明，四周画影子的那一圈在角上是透明的。
    let middle = (
        menu.body.x + menu.body.width / 2,
        menu.body.y + menu.body.height / 2,
    );
    assert_eq!(harness.popup_pixel(menu.id, middle.0, middle.1)[3], 255);
    assert_eq!(harness.popup_pixel(menu.id, 0, 0), [0, 0, 0, 0]);
    // 灰的那项点了没反应、菜单还开着；「打开」点了做事、收起。
    let (x, y) = row_center(menu, 34.0 * 1.5);
    harness.point_at(Some(menu.id), x, y);
    harness.click(x, y);
    harness.settle();
    assert_eq!(harness.runtime.popups(MAIN_WINDOW).len(), 1);
    let (x, y) = row_center(menu, 34.0 * 0.5);
    harness.click(x, y);
    harness.settle();
    assert_eq!(harness.runtime.app().opened, 1);
    assert!(harness.runtime.popups(MAIN_WINDOW).is_empty());
    assert!(!harness.wants_frame());
}

/// 换了画法（尺寸、缩放都没变）时窗口和开着的菜单都整面重画：每帧都核对画布和整面重画的一样。
#[test]
fn new_canvases_of_the_same_size_are_painted_whole() {
    let mut harness = Harness::new(Desk::default(), WIDTH, HEIGHT);
    harness.settle();
    right_click(&mut harness, 120.0, 80.0);
    let [menu] = harness
        .runtime
        .popups(MAIN_WINDOW)
        .try_into()
        .expect("开着一块菜单");
    harness.replace_canvases();
    let damage = harness.frame();
    assert_eq!(
        damage.rects(),
        [tondo::Rect::new(0, 0, WIDTH as i32, HEIGHT as i32)]
    );
    let middle = (
        menu.body.x + menu.body.width / 2,
        menu.body.y + menu.body.height / 2,
    );
    assert_eq!(harness.popup_pixel(menu.id, middle.0, middle.1)[3], 255);
}

#[test]
fn hovering_a_row_with_a_submenu_opens_it_beside_the_row() {
    let mut harness = Harness::new(Desk::default(), WIDTH, HEIGHT);
    harness.settle();
    right_click(&mut harness, 60.0, 60.0);
    let menu = harness.runtime.popups(MAIN_WINDOW)[0].clone();
    // 第四行「排序」在两行、一道分隔线下面。
    let sort_row = 34.0 * 2.0 + 9.0 + 17.0;
    let (x, y) = row_center(&menu, sort_row);
    harness.point_at(Some(menu.id), x, y);
    harness.settle();
    let popups = harness.runtime.popups(MAIN_WINDOW);
    let [_, submenu] = popups.as_slice() else {
        panic!("开着菜单和子菜单：{popups:?}");
    };
    assert_eq!(
        (submenu.parent, submenu.side),
        (Some(menu.id), PopupSide::Beside)
    );
    assert_eq!(
        submenu.anchor.width, menu.body.width,
        "锚在整行上：{:?}",
        submenu.anchor
    );
    // 进子菜单点「大小」：所有菜单都收起。
    let (x, y) = row_center(submenu, 34.0 * 1.5);
    harness.point_at(Some(submenu.id), x, y);
    harness.click(x, y);
    harness.settle();
    assert_eq!(harness.runtime.app().sorted_by, Some("大小"));
    assert!(harness.runtime.popups(MAIN_WINDOW).is_empty());
}

#[test]
fn the_keyboard_walks_menus_and_escape_closes_them_one_by_one() {
    let mut harness = Harness::new(Desk::default(), WIDTH, HEIGHT);
    harness.settle();
    right_click(&mut harness, 60.0, 60.0);
    // 下、下：跳过灰的和分隔线到「排序」；右：进子菜单，先高亮第一项。
    key(&mut harness, Key::Down);
    key(&mut harness, Key::Down);
    key(&mut harness, Key::Right);
    assert_eq!(harness.runtime.popups(MAIN_WINDOW).len(), 2);
    key(&mut harness, Key::Left);
    assert_eq!(
        harness.runtime.popups(MAIN_WINDOW).len(),
        1,
        "左：退回上一层"
    );
    key(&mut harness, Key::Right);
    key(&mut harness, Key::Escape);
    assert_eq!(
        harness.runtime.popups(MAIN_WINDOW).len(),
        1,
        "Esc 一次收一层"
    );
    key(&mut harness, Key::Right);
    key(&mut harness, Key::Enter);
    assert_eq!(harness.runtime.app().sorted_by, Some("名称"));
    assert!(harness.runtime.popups(MAIN_WINDOW).is_empty());
}

/// End 到最后一项、Home 到头一项（跳过灰的），空格和回车一样按下高亮的那一项。
#[test]
fn home_end_and_space_work_in_a_menu() {
    let mut harness = Harness::new(Desk::default(), WIDTH, HEIGHT);
    harness.settle();
    right_click(&mut harness, 60.0, 60.0);
    key(&mut harness, Key::End);
    key(&mut harness, Key::Right);
    key(&mut harness, Key::End);
    harness.send(InputEvent::Key(KeyInput {
        key: Key::Other,
        text: Some(" ".into()),
        modifiers: Modifiers::default(),
    }));
    harness.settle();
    assert_eq!(harness.runtime.app().sorted_by, Some("大小"));
    assert!(harness.runtime.popups(MAIN_WINDOW).is_empty());
    right_click(&mut harness, 60.0, 60.0);
    key(&mut harness, Key::End);
    key(&mut harness, Key::Home);
    key(&mut harness, Key::Enter);
    assert_eq!(harness.runtime.app().opened, 1, "Home 回到头一项「打开」");
}

#[test]
fn the_compositor_closing_a_menu_closes_them_all() {
    let mut harness = Harness::new(Desk::default(), WIDTH, HEIGHT);
    harness.settle();
    right_click(&mut harness, 60.0, 60.0);
    let id = harness.runtime.popups(MAIN_WINDOW)[0].id;
    harness.send(InputEvent::PopupClosed(id));
    harness.settle();
    assert!(harness.runtime.popups(MAIN_WINDOW).is_empty());
    assert!(!harness.wants_frame());
}

#[derive(Default)]
struct Shelf;

impl App for Shelf {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let items = |_: &Shelf| {
            vec![
                menu_item("新建").submenu(vec![menu_item("文件夹").on_press(|_: &mut Shelf| {})]),
                menu_item("灰的"),
                menu_item("排序").submenu(vec![menu_item("名称").on_press(|_: &mut Shelf| {})]),
            ]
        };
        context_menu(
            text("右键").width(crate::fill()).height(crate::fill()),
            items,
        )
        .into()
    }
}

fn open_shelf_menu(harness: &mut Harness<Shelf>, x: f64, y: f64) -> Popup {
    harness.point_at(None, x, y);
    harness.send(InputEvent::PointerPressed {
        x,
        y,
        button: PointerButton::Secondary,
    });
    harness.send(InputEvent::PointerReleased {
        x,
        y,
        button: PointerButton::Secondary,
    });
    harness.settle();
    harness.runtime.popups(MAIN_WINDOW)[0].clone()
}

fn hover(harness: &mut Harness<Shelf>, menu: &Popup, top: f64) {
    let (x, y) = (
        f64::from(menu.body.x) + 40.0,
        f64::from(menu.body.y) + 6.0 + top,
    );
    harness.point_at(Some(menu.id), x, y);
}

#[test]
fn another_row_opens_a_new_submenu_that_fades_in_again() {
    let mut harness = Harness::new(Shelf, WIDTH, HEIGHT);
    harness.settle();
    let menu = open_shelf_menu(&mut harness, 60.0, 60.0);
    hover(&mut harness, &menu, 17.0);
    harness.settle();
    let first = harness.runtime.popups(MAIN_WINDOW)[1].clone();
    // 顺着菜单往下移（不是往子菜单走）：马上换。换了一行就是新的一块：新的编号，从透明开始淡入。
    hover(&mut harness, &menu, 34.0 * 2.0 + 17.0);
    harness.frame();
    let second = harness.runtime.popups(MAIN_WINDOW)[1].clone();
    assert_ne!(first.id, second.id);
    let middle = (
        second.body.x + second.body.width / 2,
        second.body.y + second.body.height / 2,
    );
    assert!(
        harness.popup_pixel(second.id, middle.0, middle.1)[3] < 200,
        "刚换上来还在淡入"
    );
    harness.settle();
    assert_eq!(harness.popup_pixel(second.id, middle.0, middle.1)[3], 255);
}

#[test]
fn leaving_the_menus_or_resting_on_a_grey_row_closes_the_submenu() {
    let mut harness = Harness::new(Shelf, WIDTH, HEIGHT);
    harness.settle();
    let menu = open_shelf_menu(&mut harness, 60.0, 60.0);
    hover(&mut harness, &menu, 17.0);
    harness.settle();
    assert_eq!(harness.runtime.popups(MAIN_WINDOW).len(), 2);
    // 移到灰的那一行上：子菜单收起，菜单本身还开着。
    hover(&mut harness, &menu, 34.0 + 17.0);
    harness.settle();
    assert_eq!(harness.runtime.popups(MAIN_WINDOW).len(), 1);
    // 再开，然后指针走到菜单外面（回到窗口上）：也收起。
    hover(&mut harness, &menu, 17.0);
    harness.settle();
    assert_eq!(harness.runtime.popups(MAIN_WINDOW).len(), 2);
    harness.point_at(None, f64::from(WIDTH) - 5.0, f64::from(HEIGHT) - 5.0);
    harness.wait_for_wakeup();
    harness.settle();
    assert_eq!(
        harness.runtime.popups(MAIN_WINDOW).len(),
        1,
        "子菜单收起，菜单还在等点外面"
    );
    assert!(!harness.wants_frame());
}

#[test]
fn moving_into_the_submenu_keeps_it_open() {
    let mut harness = Harness::new(Shelf, WIDTH, HEIGHT);
    harness.settle();
    let menu = open_shelf_menu(&mut harness, 60.0, 60.0);
    hover(&mut harness, &menu, 17.0);
    harness.settle();
    let submenu = harness.runtime.popups(MAIN_WINDOW)[1].clone();
    harness.point_at(
        Some(submenu.id),
        f64::from(submenu.body.x) + 30.0,
        f64::from(submenu.body.y) + 20.0,
    );
    // 换面时先报了一下离开：停够了也不收，指针已经回来了。
    if harness.runtime.next_wakeup(MAIN_WINDOW).is_some() {
        harness.wait_for_wakeup();
    }
    harness.settle();
    assert_eq!(harness.runtime.popups(MAIN_WINDOW).len(), 2);
}

#[test]
fn right_clicking_somewhere_else_opens_a_new_menu() {
    let mut harness = Harness::new(Shelf, WIDTH, HEIGHT);
    harness.settle();
    let first = open_shelf_menu(&mut harness, 60.0, 60.0);
    // 菜单开着时在窗口上按一下只是收起它；再按右键才开新的，是新的一块面，重新淡入。
    harness.point_at(None, 200.0, 120.0);
    harness.send(InputEvent::PointerPressed {
        x: 200.0,
        y: 120.0,
        button: PointerButton::Secondary,
    });
    harness.send(InputEvent::PointerReleased {
        x: 200.0,
        y: 120.0,
        button: PointerButton::Secondary,
    });
    harness.settle();
    assert!(harness.runtime.popups(MAIN_WINDOW).is_empty());
    let second = open_shelf_menu(&mut harness, 200.0, 120.0);
    assert_ne!(second.id, first.id);
    assert_eq!(second.anchor, tondo::Rect::new(200, 120, 1, 1));
}

/// 面上菜单正中间的不透明度。
fn middle_alpha<A: App>(harness: &Harness<A>, popup: &Popup) -> u8 {
    let middle = (
        popup.body.x + popup.body.width / 2,
        popup.body.y + popup.body.height / 2,
    );
    harness.popup_pixel(popup.id, middle.0, middle.1)[3]
}

#[test]
fn a_closing_menu_fades_out_and_takes_no_clicks() {
    let mut harness = Harness::new(Desk::default(), WIDTH, HEIGHT);
    harness.settle();
    right_click(&mut harness, 60.0, 60.0);
    let menu = harness.runtime.popups(MAIN_WINDOW)[0].clone();
    let (x, y) = row_center(&menu, 17.0);
    harness.point_at(Some(menu.id), x, y);
    harness.click(x, y);
    harness.frame();
    // 点完一项：菜单不算开着了，面还在、整块不收指针，一帧比一帧淡。
    assert_eq!(harness.runtime.app().opened, 1);
    assert!(harness.tree().open_menu().is_none());
    let popups = harness.runtime.popups(MAIN_WINDOW);
    let [closing] = popups.as_slice() else {
        panic!("还在淡出：{popups:?}");
    };
    assert_eq!(closing.id, menu.id);
    assert!(closing.closing);
    let first = middle_alpha(&harness, closing);
    assert!(first < 255, "开始淡出");
    harness.click(x, y);
    harness.frame();
    assert_eq!(harness.runtime.app().opened, 1, "淡出中点不到");
    assert!(middle_alpha(&harness, closing) < first);
    harness.settle();
    assert!(harness.runtime.popups(MAIN_WINDOW).is_empty());
    assert!(!harness.wants_frame());
}

/// 没有混合器的 X 上透明的地方是黑的。
#[test]
fn without_a_compositor_a_menu_is_solid_to_its_corners_from_the_first_frame() {
    let mut harness = Harness::new(Desk::default(), WIDTH, HEIGHT);
    harness.send(InputEvent::WindowState(WindowState {
        composited: false,
        ..WindowState::default()
    }));
    harness.settle();
    let (x, y, button) = (60.0, 60.0, PointerButton::Secondary);
    harness.point_at(None, x, y);
    harness.send(InputEvent::PointerPressed { x, y, button });
    harness.send(InputEvent::PointerReleased { x, y, button });
    harness.frame();
    let opening = harness.runtime.popups(MAIN_WINDOW)[0].clone();
    let solid = |harness: &Harness<Desk>, popup: &Popup| {
        let body = popup.body;
        for (x, y) in [(body.x, body.y), (body.right() - 1, body.bottom() - 1)] {
            assert_eq!(harness.popup_pixel(popup.id, x, y)[3], 255, "角上 {x},{y}");
        }
        assert_eq!(middle_alpha(harness, popup), 255);
    };
    solid(&harness, &opening);
    harness.settle();
    let (x, y) = row_center(&opening, 17.0);
    harness.point_at(Some(opening.id), x, y);
    harness.click(x, y);
    harness.frame();
    let closing = harness.runtime.popups(MAIN_WINDOW)[0].clone();
    assert!(closing.closing);
    solid(&harness, &closing);
}

#[test]
fn a_menu_opening_while_another_fades_out_takes_its_place_at_once() {
    let mut harness = Harness::new(Shelf, WIDTH, HEIGHT);
    harness.settle();
    let menu = open_shelf_menu(&mut harness, 60.0, 60.0);
    hover(&mut harness, &menu, 17.0);
    harness.settle();
    let fading = harness.runtime.popups(MAIN_WINDOW)[1].clone();
    // 移到灰的那一行上：子菜单开始淡出，还叠在菜单上面。
    hover(&mut harness, &menu, 34.0 + 17.0);
    harness.frame();
    let popups = harness.runtime.popups(MAIN_WINDOW);
    assert_eq!(popups.len(), 2);
    assert!(popups[1].closing && popups[1].id == fading.id);
    // 移到「排序」：新的子菜单马上开，淡出中的那块先收掉（每一帧都核对弹出面排成一串）。
    hover(&mut harness, &menu, 34.0 * 2.0 + 17.0);
    harness.frame();
    let popups = harness.runtime.popups(MAIN_WINDOW);
    let [_, opened] = popups.as_slice() else {
        panic!("菜单和新的子菜单：{popups:?}");
    };
    assert!(opened.id != fading.id && !opened.closing);
    harness.settle();
    assert_eq!(
        middle_alpha(&harness, &harness.runtime.popups(MAIN_WINDOW)[1]),
        255
    );
}

#[test]
fn heading_for_the_submenu_across_another_row_keeps_it_until_the_pointer_rests() {
    let mut harness = Harness::new(Shelf, WIDTH, HEIGHT);
    harness.settle();
    let menu = open_shelf_menu(&mut harness, 60.0, 60.0);
    hover(&mut harness, &menu, 30.0);
    harness.settle();
    let submenu = harness.runtime.popups(MAIN_WINDOW)[1].clone();
    // 从「新建」靠下的地方斜着往右下的子菜单走，路过灰的那一行：子菜单留着。
    let (x, y) = (
        f64::from(menu.body.x) + 150.0,
        f64::from(menu.body.y) + 44.0,
    );
    harness.point_at(Some(menu.id), x, y);
    harness.frame();
    assert_eq!(harness.runtime.popups(MAIN_WINDOW)[1].id, submenu.id);
    assert!(!harness.runtime.popups(MAIN_WINDOW)[1].closing);
    // 停在灰的那一行上不动：停够了收起。
    harness.wait_for_wakeup();
    harness.settle();
    assert_eq!(harness.runtime.popups(MAIN_WINDOW).len(), 1);
}

#[test]
fn moving_along_the_menu_switches_the_submenu_at_once() {
    let mut harness = Harness::new(Shelf, WIDTH, HEIGHT);
    harness.settle();
    let menu = open_shelf_menu(&mut harness, 60.0, 60.0);
    hover(&mut harness, &menu, 17.0);
    harness.settle();
    let first = harness.runtime.popups(MAIN_WINDOW)[1].clone();
    // 从「新建」往下移到灰的那一行：不是往子菜单走，不等。
    hover(&mut harness, &menu, 34.0 + 17.0);
    harness.frame();
    let popups = harness.runtime.popups(MAIN_WINDOW);
    assert!(popups.len() == 1 || popups[1].closing, "{popups:?}");
    // 再往下到「排序」：马上开它的子菜单。
    hover(&mut harness, &menu, 34.0 * 2.0 + 17.0);
    harness.frame();
    let popups = harness.runtime.popups(MAIN_WINDOW);
    assert!(popups[1].id != first.id && !popups[1].closing);
}

#[test]
fn a_menu_on_a_screen_with_another_scale_is_laid_out_and_hit_at_that_scale() {
    let mut harness = Harness::new(Desk::default(), WIDTH, HEIGHT);
    harness.settle();
    right_click(&mut harness, 60.0, 60.0);
    let before = harness.runtime.popups(MAIN_WINDOW)[0].clone();
    // 合成器说菜单在 2 倍屏上：同一块面（编号、锚点不变），缓冲区大一倍，每帧照样核对。
    harness.send(InputEvent::PopupScaled {
        id: before.id,
        scale: 2.0,
    });
    harness.settle();
    let menu = harness.runtime.popups(MAIN_WINDOW)[0].clone();
    assert_eq!(
        (menu.id, menu.anchor, menu.scale),
        (before.id, before.anchor, 2.0)
    );
    assert_eq!(menu.size.width, before.size.width * 2);
    assert_eq!(menu.body.width, before.body.width * 2);
    // 按 2 倍的坐标指「排序」：子菜单跟着它的菜单按 2 倍画，锚在 2 倍的那一行上。
    let at = |top: f64| {
        (
            f64::from(menu.body.x) + 80.0,
            f64::from(menu.body.y) + 2.0 * (6.0 + top),
        )
    };
    let (x, y) = at(34.0 * 2.0 + 9.0 + 17.0);
    harness.point_at(Some(menu.id), x, y);
    harness.settle();
    let submenu = harness.runtime.popups(MAIN_WINDOW)[1].clone();
    assert_eq!(submenu.scale, 2.0);
    assert_eq!(submenu.anchor.height, 2 * 34);
    // 按 2 倍的坐标指「打开」：按 2 倍画的高亮落在这一行上，下一行没有。
    let (x, y) = at(17.0);
    harness.point_at(Some(menu.id), x, y);
    harness.settle();
    let middle = menu.body.x + menu.body.width / 2;
    let row = |top: f64| harness.popup_pixel(menu.id, middle, at(top).1 as i32);
    assert_ne!(row(17.0), row(34.0 + 17.0), "高亮在 2 倍的第一行上");
    harness.click(x, y);
    harness.settle();
    assert_eq!(harness.runtime.app().opened, 1);
}

#[test]
fn a_menu_slides_down_into_place_without_changing_its_size() {
    let mut harness = Harness::new(Desk::default(), WIDTH, HEIGHT);
    harness.settle();
    harness.point_at(None, 60.0, 60.0);
    harness.send(InputEvent::PointerPressed {
        x: 60.0,
        y: 60.0,
        button: PointerButton::Secondary,
    });
    harness.frame();
    let menu = harness.runtime.popups(MAIN_WINDOW)[0].clone();
    // 正中那一列上菜单从哪到哪：不透明度过了这一列最大值一半的地方（影子比菜单淡得多）。
    let extent = |harness: &Harness<Desk>| -> (usize, usize) {
        let x = menu.body.x + menu.body.width / 2;
        let alphas: Vec<u16> = (0..menu.size.height as i32)
            .map(|y| u16::from(harness.popup_pixel(menu.id, x, y)[3]))
            .collect();
        let strongest = *alphas.iter().max().expect("有像素");
        let solid = |alpha: &u16| alpha * 2 >= strongest;
        (
            alphas.iter().position(solid).expect("画了菜单"),
            alphas.iter().rposition(solid).expect("画了菜单"),
        )
    };
    // 淡入到看得清（过四分之一）时还没滑到。
    let middle = (
        menu.body.x + menu.body.width / 2,
        menu.body.y + menu.body.height / 2,
    );
    while harness.popup_pixel(menu.id, middle.0, middle.1)[3] < 64 {
        harness.frame();
    }
    let (first_top, first_bottom) = extent(&harness);
    harness.settle();
    let (top, bottom) = extent(&harness);
    assert!(first_top < top, "从上面滑下来：{first_top}，落定 {top}");
    assert_eq!(first_bottom - first_top, bottom - top, "一路都是原大");
    assert_eq!(top as i32, menu.body.y);
}

/// 侧栏一项上按右键：弹出对着那一项的菜单（推出这个设备），点了对它做，菜单收起。
#[test]
fn a_right_click_on_a_nav_entry_opens_the_menu_for_that_entry() {
    #[derive(Default)]
    struct Places {
        ejected: Vec<u8>,
    }
    impl App for Places {
        fn view(&self, _window: WindowId) -> Element<Self> {
            crate::nav(0u8)
                .section(
                    "",
                    [
                        ("主目录", crate::Icon::Home, 0u8),
                        ("U 盘", crate::Icon::Usb, 1u8),
                    ],
                )
                .menu(|_: &Places, which: &u8| {
                    let which = *which;
                    vec![menu_item("推出").on_press(move |app: &mut Places| app.ejected.push(which))]
                })
                .into()
        }
    }
    let mut harness = Harness::new(Places::default(), WIDTH, HEIGHT);
    harness.settle();
    // 第二项。
    let second = nav_sizes::TOP + nav_sizes::ROW_GAP + nav_sizes::ROW_HEIGHT * 1.5;
    let (x, y) = (60.0, f64::from(second));
    harness.point_at(None, x, y);
    harness.send(InputEvent::PointerPressed {
        x,
        y,
        button: PointerButton::Secondary,
    });
    harness.settle();
    let popups = harness.runtime.popups(MAIN_WINDOW);
    let [menu] = popups.as_slice() else {
        panic!("开着一块菜单：{popups:?}");
    };
    let (x, y) = row_center(menu, 34.0 * 0.5);
    harness.point_at(Some(menu.id), x, y);
    harness.click(x, y);
    harness.settle();
    assert_eq!(harness.runtime.app().ejected, vec![1]);
    assert!(harness.runtime.popups(MAIN_WINDOW).is_empty());
}

/// 点菜单按钮在它下面弹出菜单（至少和按钮一样宽），点一项做事、收起。
#[test]
fn a_menu_button_drops_its_menu_below_and_an_item_closes_it() {
    #[derive(Default)]
    struct Filters {
        picked: Option<&'static str>,
    }
    impl App for Filters {
        fn view(&self, _window: WindowId) -> Element<Self> {
            crate::column![crate::menu_button(
                text("范围").width(120.0).height(30.0),
                |_: &Filters| {
                    vec![
                        menu_item("这里").on_press(|app: &mut Filters| app.picked = Some("这里")),
                        menu_item("所有位置")
                            .on_press(|app: &mut Filters| app.picked = Some("所有位置")),
                    ]
                },
            )]
            .padding(10)
            .into()
        }
    }
    let mut harness = Harness::new(Filters::default(), WIDTH, HEIGHT);
    harness.settle();
    harness.click(40.0, 25.0);
    harness.settle();
    let popups = harness.runtime.popups(MAIN_WINDOW);
    let [menu] = popups.as_slice() else {
        panic!("开着一块菜单：{popups:?}");
    };
    assert_eq!(menu.side, PopupSide::Below);
    assert!(menu.body.width >= 120, "{menu:?}");
    let (x, y) = row_center(menu, 34.0 * 1.5);
    harness.point_at(Some(menu.id), x, y);
    harness.click(x, y);
    harness.settle();
    assert_eq!(harness.runtime.app().picked, Some("所有位置"));
    assert!(harness.runtime.popups(MAIN_WINDOW).is_empty());
}

/// 一块菜单里各种样子的行：自己有事、又有子菜单的，勾上去掉、菜单留着的。
#[derive(Default)]
struct Bench {
    /// 菜单里什么都没有。
    bare: bool,
    asked: usize,
    done: Vec<&'static str>,
}

impl App for Bench {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let bare = self.bare;
        context_menu(
            text("台面").width(crate::fill()).height(crate::fill()),
            move |app: &Bench| {
                if bare {
                    return Vec::new();
                }
                vec![
                    menu_item("复制")
                        .shortcut("Ctrl+C")
                        .on_press(|app: &mut Bench| app.done.push("复制"))
                        .submenu(vec![menu_item("复制路径")
                            .on_press(|app: &mut Bench| app.done.push("复制路径"))]),
                    menu_item("标签")
                        .dot(crate::Dot::Hue(30.0))
                        .checked(app.done.contains(&"标签"))
                        .on_toggle(|app: &mut Bench| app.done.push("标签")),
                ]
            },
        )
        .on_open(|app: &mut Bench| app.asked += 1)
        .keys(|_, input| (input.text.as_deref() == Some("j")).then_some(Key::Down))
        .into()
    }
}

fn open_bench(bench: Bench) -> Harness<Bench> {
    let mut harness = Harness::new(bench, WIDTH, HEIGHT);
    harness.settle();
    harness.point_at(None, 60.0, 60.0);
    harness.send(InputEvent::PointerPressed {
        x: 60.0,
        y: 60.0,
        button: PointerButton::Secondary,
    });
    harness.settle();
    harness
}

/// 有子菜单的一行也有自己的事（「复制」里收着「复制路径」）：点它做它的事、菜单收起；键盘的回车进子菜单。勾上、去掉
/// 的一行点了菜单留着，勾跟着变。
#[test]
fn a_row_does_its_own_thing_and_toggles_leave_the_menu_open() {
    let mut harness = open_bench(Bench::default());
    assert_eq!(harness.runtime.app().asked, 1, "打开时先让应用准备");
    let menu = harness.runtime.popups(MAIN_WINDOW)[0].clone();
    let toggle = row_center(&menu, 34.0 * 1.5);
    harness.point_at(Some(menu.id), toggle.0, toggle.1);
    harness.click(toggle.0, toggle.1);
    harness.settle();
    assert_eq!(harness.runtime.app().done, ["标签"]);
    assert_eq!(harness.runtime.popups(MAIN_WINDOW).len(), 1, "菜单还在");
    let copy = row_center(&menu, 34.0 * 0.5);
    harness.point_at(Some(menu.id), copy.0, copy.1);
    harness.click(copy.0, copy.1);
    harness.settle();
    assert_eq!(harness.runtime.app().done, ["标签", "复制"]);
    assert!(harness.runtime.popups(MAIN_WINDOW).is_empty());

    let mut harness = open_bench(Bench::default());
    let press = |harness: &mut Harness<Bench>, key, text: Option<&str>| {
        harness.send(InputEvent::Key(KeyInput {
            key,
            text: text.map(str::to_owned),
            modifiers: Modifiers::default(),
        }));
        harness.settle();
    };
    // 应用说这个字当「下」用：头一下到第一行。
    press(&mut harness, Key::Other, Some("j"));
    press(&mut harness, Key::Enter, None);
    assert_eq!(harness.runtime.popups(MAIN_WINDOW).len(), 2, "进了子菜单");
    press(&mut harness, Key::Enter, None);
    assert_eq!(harness.runtime.app().done, ["复制路径"]);
}

/// 没有一项能做的地方，右键不弹一块空的。
#[test]
fn a_menu_with_nothing_in_it_does_not_open() {
    let harness = open_bench(Bench {
        bare: true,
        ..Bench::default()
    });
    assert!(harness.runtime.popups(MAIN_WINDOW).is_empty());
}
