//! 图片、SVG、网格：缩放后的样子、网格只生成看得见的格子、列数跟着宽度、选中块落在对的格子上。
//! 每一帧照样核对两条不变量（见 [`super::harness`]）。

use tondo::{Application, Image, InputEvent, PointerButton, Size, Svg};

use super::harness::Harness;
use crate::{
    column, grid, image, svg, text, App, Corner, Element, Fit, Selection, TextSize, WindowId,
    MAIN_WINDOW,
};

/// 几张颜色不同的「缩略图」，按序号轮着用（同一张图同一份像素，换行不重缩）。
fn thumbnails() -> Vec<Image> {
    (0..6)
        .map(|index| {
            let shade = 40 + index * 30;
            let data = (0..64 * 48)
                .flat_map(|pixel| [shade as u8, (pixel % 64 * 4) as u8, 200, 255])
                .collect();
            Image::from_rgba(64, 48, data).expect("尺寸对")
        })
        .collect()
}

struct Album {
    pictures: Vec<Image>,
    selection: Selection,
}

impl App for Album {
    fn view(&self, _window: WindowId) -> Element<Self> {
        grid(100_000, (96.0, 112.0), |app: &Album, index| {
            let picture = image(app.pictures[index % app.pictures.len()].clone())
                .fit(Fit::Cover)
                .corner(Corner::Row)
                .width(80)
                .height(72);
            let cell = column![picture, text(format!("{index}")).size(TextSize::Caption)]
                .gap(6.0)
                .padding(8);
            cell.into()
        })
        .selection(self.selection.clone())
        .on_select(|app: &mut Album, selection| app.selection = selection)
        .into()
    }
}

/// 网格里生成了几格（子控件减去选中块和滑块；没在拉框）。
fn cells(harness: &Harness<Album>) -> usize {
    let tree = &harness.tree();
    let grid = tree.hit(crate::tree::Surface::Window, 1.0, 1.0)[0];
    tree.children(grid).len() - 2
}

#[test]
fn a_grid_builds_only_the_visible_cells_and_follows_the_width() {
    let mut harness = Harness::new(
        Album {
            pictures: thumbnails(),
            selection: Selection::default(),
        },
        400,
        300,
    );
    harness.settle();
    // (400 - 14) / 96 → 4 列，300 / 112 → 3 行露着。
    assert_eq!(cells(&harness), 12);
    harness.runtime.configure(
        MAIN_WINDOW,
        Size {
            width: 600,
            height: 300,
        },
        1.0,
    );
    harness.resize(600, 300);
    harness.settle();
    assert_eq!(cells(&harness), 18, "宽了放 6 列");
}

#[test]
fn scrolling_a_grid_moves_pixels_and_selection_lands_on_the_cell() {
    let mut harness = Harness::new(
        Album {
            pictures: thumbnails(),
            selection: Selection::default(),
        },
        400,
        300,
    );
    harness.settle();
    for _ in 0..4 {
        harness.wheel(100.0, 100.0, 1.0);
        harness.frames(3);
    }
    harness.settle();
    // 点第二行第三格。
    let cell = harness
        .runtime
        .bounds_of::<crate::widgets::list::cell::Cell<Album>>(MAIN_WINDOW)[4 + 2];
    harness.send(InputEvent::PointerMoved {
        x: f64::from(cell.x + 20),
        y: f64::from(cell.y + 20),
    });
    harness.send(InputEvent::PointerPressed {
        x: f64::from(cell.x + 20),
        y: f64::from(cell.y + 20),
        button: PointerButton::Primary,
    });
    harness.send(InputEvent::PointerReleased {
        x: f64::from(cell.x + 20),
        y: f64::from(cell.y + 20),
        button: PointerButton::Primary,
    });
    harness.settle();
    let selected = harness.runtime.app().selection.cursor().expect("点了一格");
    assert_eq!(selected % 4, 2, "第三列");
    let pill = harness
        .runtime
        .bounds_of::<crate::widgets::list::glow::Glow>(MAIN_WINDOW)[0];
    assert_eq!(
        (pill.x, pill.width),
        (cell.x, cell.width),
        "选中块垫在那一格底下"
    );
}

struct Icons {
    icon: Svg,
}

impl App for Icons {
    fn view(&self, _window: WindowId) -> Element<Self> {
        column![svg(self.icon.clone()).width(40).height(40)]
            .padding(10)
            .into()
    }
}

#[test]
#[allow(clippy::disallowed_methods, reason = "测试自己写的 SVG")]
fn an_svg_is_drawn_at_the_size_it_is_shown() {
    let icon = Svg::parse(br##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect width="8" height="8" fill="#00ff00"/></svg>"##)
        .expect("合法的 SVG");
    let mut harness = Harness::new(Icons { icon }, 100, 100);
    harness.settle();
    assert_eq!(harness.pixel(30, 30), [0, 255, 0, 255]);
}

/// 给的地方比图标小（行比图标矮）：图标缩小放进去，不画出自己的范围被裁掉一截。
struct Squeezed {
    icon: Svg,
}

impl App for Squeezed {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let squeezed = crate::icon(crate::Icon::Svg(self.icon.clone())).size(20.0);
        column![crate::row(vec![squeezed.into()]).height(14)]
            .padding(10)
            .into()
    }
}

#[test]
#[allow(clippy::disallowed_methods, reason = "测试自己写的 SVG")]
fn an_icon_given_less_room_shrinks_instead_of_being_cut() {
    let icon = Svg::parse(br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect width="24" height="24"/></svg>"##)
        .expect("合法的 SVG");
    let mut harness = Harness::new(Squeezed { icon }, 100, 100);
    harness.settle();
    let background = harness.pixel(5, 5);
    // 行在 (10, 10)，14 高；图标的范围 20 宽、14 高，画成 14 见方放在中间（13 到 27）。
    assert_eq!(
        harness.pixel(11, 17),
        background,
        "左边没有画出 20 见方的那一截"
    );
    for (x, y) in [(20, 11), (20, 22), (14, 17), (26, 17)] {
        assert_ne!(harness.pixel(x, y), background, "({x}, {y}) 在缩小的图标里");
    }
}

/// 工具栏按钮换上的图标：原样画（不按状态上色），和图标一样大；按不了时淡一些。
struct Pictured {
    picture: Option<Image>,
    pressable: bool,
}

impl App for Pictured {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let mut button = crate::icon_button(crate::Icon::Home);
        if let Some(picture) = &self.picture {
            let side = crate::BUTTON_ICON;
            button = button.picture(image(picture.clone()).width(side).height(side));
        }
        if self.pressable {
            button = button.on_press(|_: &mut Pictured| {});
        }
        column![button].padding(10).into()
    }
}

#[test]
fn a_picture_covers_the_icon_of_a_button_and_fades_when_it_cannot_be_pressed() {
    let red = (0..8 * 8).flat_map(|_| [255, 0, 0, 255]).collect();
    let picture = Image::from_rgba(8, 8, red).expect("尺寸对");
    let mut harness = Harness::new(
        Pictured {
            picture: None,
            pressable: true,
        },
        100,
        100,
    );
    harness.settle();
    let button = harness
        .runtime
        .bounds_of::<crate::IconButton<Pictured>>(MAIN_WINDOW)[0];
    let middle = (button.x + button.width / 2, button.y + button.height / 2);
    // 门中间那条线：图标画着什么一看就知道。
    let icon = |harness: &Harness<Pictured>| -> Vec<[u8; 4]> {
        let across = middle.0 - 9..middle.0 + 9;
        across.map(|x| harness.pixel(x, middle.1 + 4)).collect()
    };
    let bare = icon(&harness);

    harness.change(|app| app.picture = Some(picture.clone()));
    harness.frames(2);
    let [red, green, ..] = harness.pixel(middle.0, middle.1 + 4);
    assert!(
        red > green && green > 0,
        "淡入，不是一下换掉：{red}, {green}"
    );
    harness.settle();
    assert!(icon(&harness)
        .iter()
        .all(|pixel| *pixel == [255, 0, 0, 255]));
    let beside = harness.pixel(middle.0 - 12, middle.1);
    assert_ne!(beside, [255, 0, 0, 255], "和图标一样大，不铺满按钮");

    harness.change(|app| app.pressable = false);
    harness.settle();
    let [red, green, ..] = harness.pixel(middle.0, middle.1);
    assert!(red < 255 && red > green, "按不了时淡一些：{red}, {green}");

    harness.change(|app| {
        app.pressable = true;
        app.picture = None;
    });
    harness.frames(2);
    assert_ne!(icon(&harness), bare, "淡出，不是一下拿掉");
    // 淡到一半又换上。
    harness.change(|app| app.picture = Some(picture));
    harness.settle();
    assert_eq!(harness.pixel(middle.0, middle.1), [255, 0, 0, 255]);
    harness.change(|app| app.picture = None);
    harness.settle();
    assert_eq!(icon(&harness), bare);
}

/// 一张 4×2 的红图拉满 200×40：横竖各缩各的，铺满整块，不留边。
struct Stretched;

impl App for Stretched {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let red = Image::from_rgba(4, 2, [255, 0, 0, 255].repeat(8)).expect("尺寸对");
        // 套一层：窗口给根控件的是整个窗口。
        column![image(red).fit(Fit::Stretch).width(200).height(40)].into()
    }
}

#[test]
fn a_stretched_picture_fills_its_box_in_both_directions() {
    let mut harness = Harness::new(Stretched, 300, 100);
    harness.settle();
    let red = |x, y| harness.pixel(x, y)[0] > 200 && harness.pixel(x, y)[1] < 50;
    assert!(red(1, 1) && red(198, 38), "四角都铺到");
    assert!(!red(202, 20) && !red(100, 42), "外面不画");
}
