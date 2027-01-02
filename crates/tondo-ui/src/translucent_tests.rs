//! 透明的窗口：窗口底、内容那张纸透多少，浮层里的滚动区不会打出洞，淡入时半透明的底不叠两层。
//! 每一帧照样核对两条不变量（见 [`super::harness`]）。

use tondo::{
    Application, Axis, Backdrop, Color, InputEvent, Key, KeyInput, Modifiers, PointerButton,
    WindowState,
};

use super::harness::Harness;
use crate::{
    column, container, context_menu, dialog, fill, menu_item, row, scroll, space, split, swap,
    text, App, Corner, Element, Grounds, Palette, Theme, Tone, Window, WindowId, MAIN_WINDOW,
};

const WIDTH: u32 = 400;
const HEIGHT: u32 = 300;

/// 左边是窗口底，右边是内容那张纸上的一个滚动区；`asking` 时上面开着一个里面能滚的对话框。
#[derive(Default)]
struct Glass {
    asking: bool,
    page: usize,
}

impl App for Glass {
    fn windows(&self) -> Vec<Window> {
        vec![Window::new(MAIN_WINDOW, "").backdrop(Backdrop::Blurred)]
    }

    fn view(&self, _window: WindowId) -> Element<Self> {
        let question = self
            .asking
            .then(|| scroll(column![text("内容")]).height(120.0).into());
        let page = Element::from(scroll(column![text("第一页")])).key(self.page);
        let sheet = container(swap(page))
            .background(Tone::Sheet)
            .width(fill())
            .height(fill());
        column![
            dialog(question),
            row![container(space(100, fill())), sheet].height(fill())
        ]
        .into()
    }
}

fn alpha_at(harness: &Harness<Glass>, x: i32, y: i32) -> u8 {
    let [.., alpha] = harness.pixel(x, y);
    alpha
}

/// 窗口底上、纸上没有字的一处。
const ON_WINDOW: (i32, i32) = (20, 280);
const ON_SHEET: (i32, i32) = (300, 280);

fn glass() -> Harness<Glass> {
    let mut harness = Harness::new(Glass::default(), WIDTH, HEIGHT);
    harness.settle();
    harness
}

#[test]
fn the_sheet_is_more_solid_than_the_window_around_it() {
    let harness = glass();
    let window = alpha_at(&harness, ON_WINDOW.0, ON_WINDOW.1);
    let sheet = alpha_at(&harness, ON_SHEET.0, ON_SHEET.1);
    assert!(window < sheet && sheet < 255, "窗口底 {window}，纸 {sheet}");
}

/// 后面的字不模糊就透上来会和自己的字叠在一起；全屏时后面什么都没有。
#[test]
fn it_is_solid_when_nothing_blurs_behind_it_and_when_fullscreen() {
    let usual = WindowState::default();
    let sharp = WindowState {
        can_blur: false,
        ..usual
    };
    let uncomposited = WindowState {
        composited: false,
        ..usual
    };
    let fullscreen = WindowState {
        fullscreen: true,
        ..usual
    };
    for state in [sharp, uncomposited, fullscreen] {
        let mut harness = glass();
        harness.send(InputEvent::WindowState(state));
        harness.settle();
        for (x, y) in [ON_WINDOW, ON_SHEET] {
            assert_eq!(alpha_at(&harness, x, y), 255, "{state:?}");
        }
        harness.send(InputEvent::WindowState(usual));
        harness.settle();
        assert!(alpha_at(&harness, ON_WINDOW.0, ON_WINDOW.1) < 255);
    }
}

#[test]
fn a_scroll_area_in_a_dialog_does_not_cut_a_hole_through_it() {
    let mut harness = glass();
    harness.change(|app| app.asking = true);
    harness.settle();
    let middle = (WIDTH as i32 / 2, HEIGHT as i32 / 2 + 30);
    assert_eq!(alpha_at(&harness, middle.0, middle.1), 255);
}

/// 换了一页淡入时，纸从头到尾一样透：叠成两层的话会先变实、淡完那一下又跳回来。
#[test]
fn content_fading_in_leaves_the_sheet_as_see_through_as_before() {
    let mut harness = glass();
    let before = harness.pixel(ON_SHEET.0, ON_SHEET.1);
    harness.change(|app| app.page = 1);
    let mut frames = 0;
    while harness.wants_frame() {
        harness.frame();
        frames += 1;
        assert_eq!(
            harness.pixel(ON_SHEET.0, ON_SHEET.1),
            before,
            "第 {frames} 帧"
        );
    }
    assert!(frames > 3, "没有淡入");
}

/// 后面是最亮的白、最暗的黑时，窗口底、纸、悬浮的侧栏、菜单上的字也看得清：正文 4.5:1，次要的字 3:1。
#[test]
fn text_reads_well_whatever_is_behind_the_window() {
    for theme in [Theme::dark(), Theme::light()] {
        let palette = &theme.palette;
        for back in grounds_over_anything(palette) {
            let (text, muted) = (palette.text.contrast(back), palette.muted.contrast(back));
            assert!(
                text >= 4.5 && muted >= 3.0,
                "{back:?}：正文 {text:.2}，次要的字 {muted:.2}"
            );
        }
    }
}

/// 透明窗口的几种底，后面分别是最亮的白、最暗的黑时露出来的样子。
fn grounds_over_anything(palette: &Palette) -> [Color; 8] {
    let Grounds {
        window,
        sheet,
        rail,
        menu,
    } = palette.grounds(Backdrop::Blurred);
    let (white, black) = (Color::hex(0xffffff), Color::hex(0x000000));
    [
        white.over(window),
        white.over(sheet),
        white.over(rail),
        white.over(menu),
        black.over(window),
        black.over(sheet),
        black.over(rail),
        black.over(menu),
    ]
}

/// 后面是什么颜色，选中的和悬停的都一眼分得出（实色的淡底在白的前面和深色窗口底是同一个颜色），按钮的灰底也不和
/// 底混在一起；选中的字看得清。
#[test]
fn selection_and_controls_stand_out_whatever_is_behind_the_window() {
    for theme in [Theme::dark(), Theme::light()] {
        let palette = &theme.palette;
        for back in grounds_over_anything(palette) {
            let hovered = back.over(palette.state_layer(crate::glow::HOVER_LAYER));
            let selected = back.over(palette.accent_soft);
            let apart = selected.contrast(hovered);
            let button = back.over(palette.high).contrast(back);
            let read = palette.on_accent_soft.contrast(selected);
            let mark = palette.accent_ink.contrast(selected);
            assert!(apart >= 1.2, "{back:?}：选中和悬停只差 {apart:.2}");
            assert!(button >= 1.12, "{back:?}：按钮和底只差 {button:.2}");
            assert!(read >= 4.5 && mark >= 3.0, "{back:?}：{read:.2} {mark:.2}");
        }
    }
}

/// 悬浮的侧栏比四周的纸透，圆角外面还是纸；垫在它上面的滚动区清成的是它，不是纸。
#[test]
fn a_floating_rail_is_more_see_through_than_the_sheet_it_floats_on() {
    struct Rail;
    impl App for Rail {
        fn windows(&self) -> Vec<Window> {
            vec![Window::new(MAIN_WINDOW, "").backdrop(Backdrop::Blurred)]
        }
        fn view(&self, _window: WindowId) -> Element<Self> {
            let rail = scroll(column![text("侧栏")]).height(fill());
            let sheet = container(space(fill(), fill())).background(Tone::Sheet);
            split(Axis::Horizontal, Element::from(rail), Element::from(sheet))
                .floating(8.0, Corner::Panel)
                .into()
        }
    }
    let mut harness = Harness::new(Rail, WIDTH, HEIGHT);
    harness.settle();
    let alpha = |x: i32, y: i32| harness.pixel(x, y)[3];
    let (inside, corner) = (alpha(200, 200), alpha(8, 8));
    assert!(
        inside < corner && corner < 255,
        "里面 {inside}，角外 {corner}"
    );
}

/// 在 `backdrop` 的窗口里开着一个右键菜单。
struct Desk(Backdrop);

impl App for Desk {
    fn windows(&self) -> Vec<Window> {
        vec![Window::new(MAIN_WINDOW, "").backdrop(self.0)]
    }

    fn view(&self, _window: WindowId) -> Element<Self> {
        context_menu(container(space(fill(), fill())), |_: &Desk| {
            vec![menu_item("打开").on_press(|_: &mut Desk| {})]
        })
        .into()
    }
}

/// 右键，画出第一帧。
fn desk_with_a_menu(backdrop: Backdrop) -> Harness<Desk> {
    let mut harness = Harness::new(Desk(backdrop), WIDTH, HEIGHT);
    harness.settle();
    harness.point_at(None, 80.0, 60.0);
    harness.send(InputEvent::PointerPressed {
        x: 80.0,
        y: 60.0,
        button: PointerButton::Secondary,
    });
    harness.frame();
    harness
}

/// 菜单的底多不透明（上边的内边距里，没有字、没有高亮），要不要合成器糊它后面；菜单没了是 `None`。
fn menu_ground(harness: &Harness<Desk>) -> Option<(u8, bool)> {
    let popups = harness.runtime.popups(MAIN_WINDOW);
    let menu = popups.first()?;
    let (x, y) = (menu.body.x + menu.body.width / 2, menu.body.y + 7);
    Some((harness.popup_pixel(menu.id, x, y)[3], menu.blur_behind))
}

/// 菜单跟着它的窗口透，后面请合成器糊；用户关了特效，菜单和窗口一起变成不透明，再打开又变回来。
#[test]
fn a_menu_is_as_see_through_as_its_window() {
    let mut harness = desk_with_a_menu(Backdrop::Blurred);
    harness.settle();
    let solid = 1.0 - Theme::default().palette.see_through;
    let clear = Some(((solid * 255.0).round() as u8, true));
    assert_eq!(menu_ground(&harness), clear);
    let usual = WindowState::default();
    harness.send(InputEvent::WindowState(WindowState {
        can_blur: false,
        ..usual
    }));
    harness.settle();
    assert_eq!(menu_ground(&harness), Some((255, false)));
    harness.send(InputEvent::WindowState(usual));
    harness.settle();
    assert_eq!(menu_ground(&harness), clear);
}

/// 合成器的模糊只能开、关：没糊的每一帧（淡入、淡出的半路）菜单的底和不透明窗口里的一样实，后面的字不会清清楚楚透上来；
/// 糊好了才慢慢透。
#[test]
fn a_menu_lets_nothing_through_until_it_is_blurred_behind() {
    let mut glass = desk_with_a_menu(Backdrop::Blurred);
    let mut solid = desk_with_a_menu(Backdrop::Opaque);
    let (mut sharp, mut first_blurred) = (0, None);
    let compare = |glass: &Harness<Desk>, solid: &Harness<Desk>| {
        let (shown, opaque) = (menu_ground(glass), menu_ground(solid));
        match (shown, opaque) {
            (Some((alpha, false)), Some((expected, _))) => assert_eq!(alpha, expected),
            (Some((alpha, true)), _) => return Some(alpha),
            (None, _) | (_, None) => assert_eq!(shown, None),
        }
        None
    };
    while glass.wants_frame() {
        match compare(&glass, &solid) {
            Some(alpha) => first_blurred = first_blurred.or(Some(alpha)),
            None => sharp += 1,
        }
        glass.frame();
        solid.frame();
    }
    assert!(sharp > 3, "没有淡入");
    assert_eq!(first_blurred, Some(255), "刚糊好时还是实的");
    for harness in [&mut glass, &mut solid] {
        harness.send(InputEvent::Key(KeyInput {
            key: Key::Escape,
            text: None,
            modifiers: Modifiers::default(),
        }));
        harness.frame();
    }
    sharp = 0;
    while menu_ground(&glass).is_some() {
        sharp += i32::from(compare(&glass, &solid).is_none());
        glass.frame();
        solid.frame();
    }
    assert!(sharp > 3, "没有淡出");
}
