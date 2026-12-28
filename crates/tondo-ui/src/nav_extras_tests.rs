//! 侧栏一组里除了项的几样：小标题右边的控件能按、按了不换选中的项；项下面的灰字占一行、选不了，后面的组跟着往下让；
//! 应用自己画的行也占一行，点它是它自己的事，不换选中的项。
//! 每一帧照样核对两条不变量（见 [`super::harness`]）。

use tondo::{InputEvent, PointerButton};

use super::harness::Harness;
use crate::widgets::icon::IconView;
use crate::{
    icon, icon_button, item, nav, nav_entry, nav_sizes, text, App, Element, Icon, IconButton,
    Presence, WindowId, MAIN_WINDOW,
};

const WIDTH: u32 = 240;
const TOP: f64 = nav_sizes::TOP as f64;
const CAPTION: f64 = nav_sizes::CAPTION_HEIGHT as f64;
const ROW: f64 = nav_sizes::ROW_HEIGHT as f64;
const ROW_GAP: f64 = nav_sizes::ROW_GAP as f64;
const GROUP_GAP: f64 = nav_sizes::GROUP_GAP as f64;
const NOTE: f64 = nav_sizes::NOTE_HEIGHT as f64;
const DRAWN: f64 = nav_sizes::DRAWN_HEIGHT as f64;

#[derive(Default)]
struct Side {
    place: u32,
    added: u32,
    noted: bool,
    /// 第一组项下面有一行应用自己画的；点了几下。
    drawn: bool,
    pressed: u32,
    /// 第一组收着。
    folded: bool,
    /// 「U 盘」下面还有几层，点箭头展开、收起。
    opened: bool,
    /// 各组拖成了什么先后。
    arranged: Vec<usize>,
}

impl App for Side {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let mut side = nav(self.place)
            .section("网络", [("局域网", Icon::Home, 0)])
            .section_folds(!self.folded, |app: &mut Side| app.folded = !app.folded)
            .section_action(icon_button(Icon::Plus).on_press(|app: &mut Side| app.added += 1));
        if self.noted {
            side = side.section_note("还没有保存的连接");
        }
        if self.drawn {
            side = side.section_row(item(text("工作")).on_press(|app: &mut Side| app.pressed += 1));
        }
        let disk = nav_entry("U 盘", Icon::Usb, 1);
        side.section(
            "设备",
            [disk.folds(self.opened, |app: &mut Side| app.opened = !app.opened)],
        )
        .on_select(|app: &mut Side, place| app.place = place)
        .on_arrange_sections(|app: &mut Side, order| app.arranged = order)
        .width(WIDTH as f32)
        .into()
    }
}

fn side(noted: bool) -> Harness<Side> {
    let mut harness = Harness::new(
        Side {
            noted,
            ..Side::default()
        },
        WIDTH,
        300,
    );
    harness.settle();
    harness
}

/// 第二组那一项的中间：第一组一项，下面还有一行 `below` 高的。
fn second_item(below: Option<f64>) -> f64 {
    let below = below.map_or(0.0, |height| height + ROW_GAP);
    TOP + CAPTION + ROW + ROW_GAP + below + GROUP_GAP + CAPTION + ROW / 2.0
}

#[test]
fn the_button_beside_a_caption_presses_without_choosing_an_item() {
    let mut harness = side(false);
    // 按钮贴着小标题那一条的右边。
    harness.click(f64::from(WIDTH) - 20.0, TOP + CAPTION / 2.0);
    harness.settle();
    assert_eq!(harness.runtime.app().added, 1, "按到了小标题旁的按钮");
    assert_eq!(harness.runtime.app().place, 0, "选中的项没换");
}

#[test]
fn a_note_takes_a_row_that_cannot_be_chosen_and_pushes_the_next_group_down() {
    let mut harness = side(true);
    // 灰字那一行：在第一组的项下面。
    harness.click(40.0, TOP + CAPTION + ROW + ROW_GAP + NOTE / 2.0);
    harness.settle();
    assert_eq!(harness.runtime.app().place, 0, "灰字选不了");
    harness.click(40.0, second_item(Some(NOTE)));
    harness.settle();
    assert_eq!(harness.runtime.app().place, 1, "第二组的项让到灰字下面");

    // 没有灰字时第二组的项就在灰字那一行原来的地方往上。
    let mut harness = side(false);
    harness.click(40.0, second_item(None));
    harness.settle();
    assert_eq!(harness.runtime.app().place, 1);
}

#[test]
fn a_drawn_row_takes_a_row_presses_by_itself_and_pushes_the_next_group_down() {
    let mut harness = Harness::new(
        Side {
            drawn: true,
            ..Side::default()
        },
        WIDTH,
        300,
    );
    harness.settle();
    harness.click(40.0, TOP + CAPTION + ROW + ROW_GAP + DRAWN / 2.0);
    harness.settle();
    assert_eq!(harness.runtime.app().pressed, 1, "点到了自己画的那一行");
    assert_eq!(harness.runtime.app().place, 0, "选中的项没换");
    // 和一行灰字一样让出一行。
    harness.click(40.0, second_item(Some(DRAWN)));
    harness.settle();
    assert_eq!(harness.runtime.app().place, 1, "第二组的项让到那一行下面");
}

struct Folders {
    place: u32,
    presence: Presence,
}

impl App for Folders {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let games = nav_entry("游戏", Icon::Home, 1)
            .picture(icon(Icon::Usb).size(nav_sizes::ICON))
            .presence(self.presence);
        nav(self.place)
            .section("收藏", [games])
            .on_select(|app: &mut Folders, place| app.place = place)
            .width(WIDTH as f32)
            .into()
    }
}

/// 应用自己画的正好占图标那一格，按在它上面也是选这一项；忙着时换成转圈，忙完还是它。
#[test]
fn a_picture_takes_the_place_of_the_icon() {
    let app = Folders {
        place: 0,
        presence: Presence::Here,
    };
    let mut harness = Harness::new(app, WIDTH, 300);
    harness.settle();
    let pictures = |harness: &Harness<Folders>| harness.runtime.bounds_of::<IconView>(MAIN_WINDOW);
    let row = TOP + CAPTION + ROW / 2.0;
    let side = nav_sizes::ICON as i32;
    let slot = tondo::Rect::new(nav_sizes::INSET as i32, row as i32 - side / 2, side, side);
    assert_eq!(pictures(&harness), [slot]);

    harness.click(f64::from(nav_sizes::AXIS), row);
    harness.settle();
    assert_eq!(harness.runtime.app().place, 1);

    for (presence, shown) in [(Presence::Busy, 0), (Presence::Here, 1)] {
        harness.change(|app| app.presence = presence);
        // 转圈一直在动，不等它停。
        harness.frame();
        assert_eq!(pictures(&harness).len(), shown, "{presence:?}");
    }
}

/// 点小标题哪里都行（字上、后面的空白）；按着拖还是换组的先后，不收起；旁边的按钮还是它自己的。
#[test]
fn pressing_a_caption_folds_its_group_and_dragging_it_still_moves_the_group() {
    let mut harness = side(false);
    let caption = TOP + CAPTION / 2.0;
    for (x, folded) in [(24.0, true), (120.0, false), (120.0, true)] {
        harness.click(x, caption);
        harness.settle();
        assert_eq!(harness.runtime.app().folded, folded);
    }
    // 收着时第二组跟着上来：小标题紧接在第一组的小标题下面。
    harness.click(40.0, TOP + CAPTION + ROW_GAP + CAPTION + ROW / 2.0);
    harness.settle();
    assert_eq!(harness.runtime.app().place, 1);

    let (x, button) = (24.0, PointerButton::Primary);
    harness.send(InputEvent::PointerMoved { x, y: caption });
    harness.send(InputEvent::PointerPressed {
        x,
        y: caption,
        button,
    });
    for y in [caption + 45.0, caption + 90.0] {
        harness.send(InputEvent::PointerMoved { x, y });
        harness.frame();
    }
    harness.send(InputEvent::PointerReleased {
        x,
        y: caption + 90.0,
        button,
    });
    harness.settle();
    assert_eq!(harness.runtime.app().arranged, [1, 0]);
    assert!(harness.runtime.app().folded, "拖了不算点");
}

/// 一项下面还有几层时，收起、展开的箭头平时看不见，指针停在那一行上才出来；点它不选那一项。
#[test]
fn the_arrow_of_an_item_shows_only_while_the_pointer_is_on_it() {
    let mut harness = side(false);
    // 依次是小标题旁的「+」、箭头。
    let arrow = |harness: &Harness<Side>| {
        let shades = harness
            .runtime
            .opacities_of::<IconButton<Side>>(MAIN_WINDOW);
        let places = harness.runtime.bounds_of::<IconButton<Side>>(MAIN_WINDOW);
        let shown: Vec<_> = shades.into_iter().zip(places).collect();
        *shown.iter().max_by_key(|(_, at)| at.y).expect("箭头")
    };
    assert_eq!(arrow(&harness).0, 0.0);
    harness.point_at(None, 40.0, second_item(None));
    harness.settle();
    let (shade, at) = arrow(&harness);
    assert_eq!(shade, 1.0);
    let middle = f64::from(at.x) + f64::from(at.width) / 2.0;
    assert_eq!(f64::from(WIDTH) - middle, f64::from(nav_sizes::AXIS));

    harness.click(middle, second_item(None));
    harness.settle();
    assert!(harness.runtime.app().opened);
    assert_eq!(harness.runtime.app().place, 0, "点箭头不选那一项");
    harness.point_at(None, 40.0, 290.0);
    harness.settle();
    assert_eq!(arrow(&harness).0, 0.0, "挪走了又收起来");
}

/// 小标题后面的箭头也是平时不画，指针停在小标题上才出来。
#[test]
fn the_arrow_of_a_caption_shows_only_while_the_pointer_is_on_it() {
    let mut harness = side(false);
    // 小标题那一条里，字后面、「+」前面。
    let inked = |harness: &Harness<Side>| {
        let ground = harness.pixel(150, (TOP + 2.0) as i32);
        let band = TOP as i32..(TOP + CAPTION) as i32;
        band.flat_map(|y| (48..80).map(move |x| (x, y)))
            .filter(|(x, y)| harness.pixel(*x, *y) != ground)
            .count()
    };
    assert_eq!(inked(&harness), 0);
    harness.point_at(None, 24.0, TOP + CAPTION / 2.0);
    harness.settle();
    assert!(inked(&harness) > 0);
}
