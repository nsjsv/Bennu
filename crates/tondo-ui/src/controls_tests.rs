//! 开关、勾选、单选、标签、分段、滑块、进度：点、拖以后应用状态对，动画停得下来，每一帧都和整窗
//! 重画一样（见 [`super::harness`]）。

use tondo::{Application, Color, InputEvent, PointerButton};

use super::harness::Harness;
use crate::{
    checkbox, chip, column, mixed_chip, progress, radio, row, segmented, slider, switch, App,
    Element, WindowId, MAIN_WINDOW,
};

#[derive(Default)]
struct Prefs {
    light: bool,
    hidden: bool,
    images: bool,
    sort: usize,
    work: bool,
    view: usize,
    size: f64,
    /// 松开滑块几次了。
    released: usize,
    copied: f64,
}

impl App for Prefs {
    fn theme(&self) -> crate::Theme {
        match self.light {
            true => crate::Theme::light(),
            false => crate::Theme::dark(),
        }
    }

    fn view(&self, _window: WindowId) -> Element<Self> {
        column![
            switch("显示隐藏文件", self.hidden).on_toggle(|app: &mut Prefs, on| app.hidden = on),
            checkbox("图片", self.images).on_toggle(|app: &mut Prefs, on| app.images = on),
            row![
                radio("名称", self.sort == 0).on_select(|app: &mut Prefs| app.sort = 0),
                radio("大小", self.sort == 1).on_select(|app: &mut Prefs| app.sort = 1),
            ]
            .gap(16.0),
            chip("工作", self.work)
                .dot(crate::Dot::Hue(255.0))
                .on_toggle(|app: &mut Prefs, on| app.work = on),
            segmented(["列表", "图标", "分栏"], self.view)
                .on_select(|app: &mut Prefs, index| app.view = index),
            slider(32.0..=256.0, self.size)
                .on_change(|app: &mut Prefs, value| app.size = value)
                .on_release(|app: &mut Prefs| app.released += 1),
            progress(self.copied),
        ]
        .gap(8.0)
        .padding(16)
        .into()
    }
}

const WIDTH: u32 = 420;
const HEIGHT: u32 = 420;

fn press_drag_release(harness: &mut Harness<Prefs>, from: (f64, f64), to: (f64, f64)) {
    harness.send(InputEvent::PointerMoved {
        x: from.0,
        y: from.1,
    });
    harness.send(InputEvent::PointerPressed {
        x: from.0,
        y: from.1,
        button: PointerButton::Primary,
    });
    harness.frames(3);
    for step in 1..=8 {
        let t = f64::from(step) / 8.0;
        let (x, y) = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
        harness.send(InputEvent::PointerMoved { x, y });
        harness.frame();
    }
    harness.send(InputEvent::PointerReleased {
        x: to.0,
        y: to.1,
        button: PointerButton::Primary,
    });
}

/// 某个控件的中心（按从上往下第几个找）。
fn center_of(harness: &Harness<Prefs>, index: usize) -> (f64, f64) {
    let tree = &harness.tree();
    let root = tree.hit(crate::tree::Surface::Window, 1.0, 1.0)[0];
    let bounds = tree.bounds(tree.children(root)[index]);
    (
        f64::from(bounds.x) + f64::from(bounds.width) / 2.0,
        f64::from(bounds.y) + f64::from(bounds.height) / 2.0,
    )
}

/// 不透明颜色落到画布上的样子。
fn opaque(color: Color) -> [u8; 4] {
    let byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    [byte(color.r), byte(color.g), byte(color.b), 255]
}

/// 开关轨道上圆钮不在的那一头的颜色：开着看左头，关着看右头。
fn switch_track(harness: &Harness<Prefs>, on: bool) -> [u8; 4] {
    let tree = &harness.tree();
    let root = tree.hit(crate::tree::Surface::Window, 1.0, 1.0)[0];
    let bounds = tree.bounds(tree.children(root)[0]);
    let x = if on {
        bounds.right() - 44 + 6
    } else {
        bounds.right() - 6
    };
    harness.pixel(x, bounds.y + bounds.height / 2)
}

#[test]
fn clicking_two_state_controls_hands_the_new_state_to_the_app() {
    let mut harness = Harness::new(
        Prefs {
            size: 96.0,
            ..Prefs::default()
        },
        WIDTH,
        HEIGHT,
    );
    harness.settle();
    for index in [0, 1, 3] {
        let (x, y) = center_of(&harness, index);
        harness.click(x, y);
        harness.settle();
    }
    let app = harness.runtime.app();
    assert!(app.hidden && app.images && app.work);
    let palette = harness.runtime.common.shared.theme.palette;
    assert_eq!(
        switch_track(&harness, true),
        opaque(palette.accent),
        "开了以后轨道是强调色"
    );
    // 第二个单选在那一行的右半边。
    let (x, y) = center_of(&harness, 2);
    harness.click(x + 40.0, y);
    harness.settle();
    assert_eq!(harness.runtime.app().sort, 1);
    // 再点开关关掉：圆钮滑回去，最后停住不再要帧。
    let (x, y) = center_of(&harness, 0);
    harness.click(x, y);
    // 指针移开：悬停时轨道自己亮一点。
    harness.send(InputEvent::PointerLeft);
    harness.settle();
    assert!(!harness.runtime.app().hidden);
    assert!(!harness.wants_frame());
    assert_eq!(
        switch_track(&harness, false),
        harness.on_window(palette.high),
        "关了以后轨道回到底色"
    );
}

/// 勾选框悬停时垫的底和方框同心：四个角外面也垫着一圈，不是一个圆让框角快戳出去（2026-12-14 用户：「直角都快
/// 从高亮里戳出去了」）。
#[test]
fn the_checkbox_hover_wraps_its_corners_too() {
    let mut harness = Harness::new(Prefs::default(), WIDTH, HEIGHT);
    harness.settle();
    let tree = &harness.tree();
    let root = tree.hit(crate::tree::Surface::Window, 1.0, 1.0)[0];
    let bounds = tree.bounds(tree.children(root)[1]);
    let (left, top) = (bounds.x, bounds.y + (bounds.height - 20) / 2);
    // 方框四个角往外斜着各三个像素：圆的话这里已经在圆外面了。
    let corners = [
        (left - 3, top - 3),
        (left + 22, top - 3),
        (left - 3, top + 22),
        (left + 22, top + 22),
    ];
    let before = corners.map(|(x, y)| harness.pixel(x, y));
    let (x, y) = center_of(&harness, 1);
    harness.point_at(None, x, y);
    harness.settle();
    let after = corners.map(|(x, y)| harness.pixel(x, y));
    for (corner, (before, after)) in corners.iter().zip(before.iter().zip(after)) {
        assert_ne!(*before, after, "角外 {corner:?} 也垫着");
    }
}

/// 画布上的一个像素当成颜色。
fn pixel_color([r, g, b, _]: [u8; 4]) -> Color {
    let channel = |value: u8| f32::from(value) / 255.0;
    Color::rgba(channel(r), channel(g), channel(b), 1.0)
}

/// 选中和没选的标签一眼分得出：深浅两套里底色的对比度都到界面控件的下限 3:1（2026-12-14 用户：「标签的选中和没选
/// 的颜色根本分辨不出来」）。
#[test]
fn a_chosen_chip_stands_out_from_an_unchosen_one() {
    for light in [false, true] {
        let mut harness = Harness::new(
            Prefs {
                light,
                ..Prefs::default()
            },
            WIDTH,
            HEIGHT,
        );
        harness.settle();
        let tree = &harness.tree();
        let root = tree.hit(crate::tree::Surface::Window, 1.0, 1.0)[0];
        let chip = tree.bounds(tree.children(root)[3]);
        // 右边内边距里：不碰字和色点。
        let (x, y) = (chip.right() - 4, chip.y + chip.height / 2);
        let off = harness.pixel(x, y);
        harness.click(f64::from(x), f64::from(y));
        harness.send(InputEvent::PointerLeft);
        harness.settle();
        assert!(harness.runtime.app().work);
        let on = harness.pixel(x, y);
        let contrast = pixel_color(on).contrast(pixel_color(off));
        assert!(
            contrast >= 3.0,
            "浅色 {light}：选中 {on:?}、没选 {off:?} 对比度只有 {contrast:.2}"
        );
    }
}

/// 好几样东西，有的开着有的关着；点过以后都一样。
#[derive(Default)]
struct Several {
    all: Option<bool>,
}

impl App for Several {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let each = match self.all {
            Some(on) => chip("写入", on),
            None => mixed_chip("写入"),
        };
        column![each.on_toggle(|app: &mut Several, on| app.all = Some(on))]
            .padding(16)
            .into()
    }
}

/// 只有一部分开着的标签和开着、关着的都分得出；点一下全开，再点一下全关。
#[test]
fn a_mixed_chip_looks_like_neither_and_turns_all_on_first() {
    let mut harness = Harness::new(Several::default(), 160, 64);
    harness.settle();
    let tree = &harness.tree();
    let root = tree.hit(crate::tree::Surface::Window, 1.0, 1.0)[0];
    let chip = tree.bounds(tree.children(root)[0]);
    let middle = chip.y + chip.height / 2;
    // 边上和右边内边距里，都不碰字。
    let look = |harness: &Harness<Several>| {
        [chip.right() - 1, chip.right() - 6].map(|x| harness.pixel(x, middle))
    };
    let click = |harness: &mut Harness<Several>| {
        harness.click(f64::from(chip.right() - 6), f64::from(middle));
        harness.send(InputEvent::PointerLeft);
        harness.settle();
        (harness.runtime.app().all, look(harness))
    };
    let mixed = look(&harness);

    let (all, on) = click(&mut harness);
    assert_eq!(all, Some(true));
    let (all, off) = click(&mut harness);
    assert_eq!(all, Some(false));
    assert_eq!(mixed[0], on[0], "边是强调色的");
    assert_ne!(mixed[1], on[1], "里面不是实底");
    assert_ne!(mixed[0], off[0]);
}

#[test]
fn controls_follow_state_changed_elsewhere() {
    let mut harness = Harness::new(Prefs::default(), WIDTH, HEIGHT);
    harness.settle();
    harness.change(|app| app.hidden = true);
    harness.settle();
    let palette = harness.runtime.common.shared.theme.palette;
    assert_eq!(
        switch_track(&harness, true),
        opaque(palette.accent),
        "别处改了状态，开关也要滑过去"
    );
}

#[test]
fn dragging_the_segment_knob_selects_where_it_is_released() {
    let mut harness = Harness::new(Prefs::default(), WIDTH, HEIGHT);
    harness.settle();
    let (x, y) = center_of(&harness, 4);
    let tree = &harness.tree();
    let root = tree.hit(crate::tree::Surface::Window, 1.0, 1.0)[0];
    let bounds = tree.bounds(tree.children(root)[4]);
    let segment = f64::from(bounds.width) / 3.0;
    let first = f64::from(bounds.x) + segment / 2.0;
    press_drag_release(&mut harness, (first, y), (first + 2.0 * segment, y));
    harness.settle();
    assert_eq!(harness.runtime.app().view, 2);
    // 拖到一半松手：按离得最近的那段选。
    press_drag_release(
        &mut harness,
        (first + 2.0 * segment, y),
        (x - segment * 0.3, y),
    );
    harness.settle();
    assert_eq!(harness.runtime.app().view, 1);
}

#[test]
fn a_pressed_segment_knob_takes_its_shadow_along_when_it_shrinks() {
    let mut harness = Harness::new(Prefs::default(), WIDTH, HEIGHT);
    harness.settle();
    let tree = &harness.tree();
    let root = tree.hit(crate::tree::Surface::Window, 1.0, 1.0)[0];
    let bounds = tree.bounds(tree.children(root)[4]);
    let (x, y) = (
        f64::from(bounds.x + bounds.width / 6),
        f64::from(bounds.y + bounds.height / 2),
    );
    harness.send(InputEvent::PointerMoved { x, y });
    harness.send(InputEvent::PointerPressed {
        x,
        y,
        button: PointerButton::Primary,
    });
    harness.frames(20);
    // 选中块原大时的左边（离轨道边 3 像素）：按下缩小以后离块两个像素，影子得跟着块走、贴在这里；
    // 影子还按原大画的话，这里是一道没影子的缝，影子成了离开块的一圈框。
    let track = harness.on_window(harness.runtime.common.shared.theme.palette.high);
    let shown = harness.pixel(bounds.x + 3, y as i32);
    let shade = |pixel: [u8; 4]| {
        pixel[..3]
            .iter()
            .map(|&value| i32::from(value))
            .sum::<i32>()
    };
    assert!(
        shade(track) - shade(shown) >= 4,
        "缩小的块旁边该有影子：{shown:?}，轨道 {track:?}"
    );
    harness.send(InputEvent::PointerReleased {
        x,
        y,
        button: PointerButton::Primary,
    });
    harness.settle();
    assert!(!harness.wants_frame());
}

#[test]
fn dragging_the_slider_reports_values_along_the_way() {
    let mut harness = Harness::new(
        Prefs {
            size: 96.0,
            ..Prefs::default()
        },
        WIDTH,
        HEIGHT,
    );
    harness.settle();
    let (_, y) = center_of(&harness, 5);
    press_drag_release(&mut harness, (40.0, y), (f64::from(WIDTH), y));
    harness.settle();
    assert_eq!(harness.runtime.app().size, 256.0);
    assert_eq!(harness.runtime.app().released, 1, "松手报一次");
    press_drag_release(&mut harness, (f64::from(WIDTH) - 30.0, y), (0.0, y));
    harness.settle();
    assert_eq!(harness.runtime.app().size, 32.0);
    assert_eq!(harness.runtime.app().released, 2);
}

#[test]
fn progress_glides_to_new_values_and_stops() {
    let mut harness = Harness::new(Prefs::default(), WIDTH, HEIGHT);
    harness.settle();
    harness.change(|app| app.copied = 0.6);
    assert!(harness.wants_frame());
    harness.settle();
    assert!(!harness.wants_frame());
}

#[test]
fn a_small_step_lands_at_once_and_does_not_stop_a_glide() {
    let mut harness = Harness::new(
        Prefs {
            size: 100.0,
            ..Prefs::default()
        },
        WIDTH,
        HEIGHT,
    );
    harness.settle();
    harness.change(|app| {
        app.copied = 0.008;
        app.size = 101.5;
    });
    harness.frame();
    assert!(!harness.wants_frame(), "一小步一帧画完");

    harness.change(|app| app.copied = 0.6);
    harness.frame();
    harness.change(|app| app.copied = 0.605);
    harness.frame();
    assert!(harness.wants_frame(), "还在滑");
    harness.settle();
    assert!(!harness.wants_frame());
}

#[derive(Default)]
struct Rename {
    name: String,
    submitted: bool,
    canceled: bool,
    focused: bool,
}

impl App for Rename {
    fn view(&self, _window: WindowId) -> Element<Self> {
        column![crate::text_input(self.name.as_str())
            .placeholder("新建文件夹")
            .invalid(self.name.contains('/'))
            // 不收空格：显示的永远是应用里的值，打了空格也不出现。
            .on_change(|app: &mut Rename, text| {
                if !text.contains(' ') {
                    app.name = text;
                }
            })
            .on_submit(|app: &mut Rename| app.submitted = true)
            .on_cancel(|app: &mut Rename| app.canceled = true)
            .on_focus(|app: &mut Rename, focused| app.focused = focused)]
        .padding(16)
        .into()
    }
}

fn typed(text: &str) -> InputEvent {
    InputEvent::Key(tondo::KeyInput {
        key: tondo::Key::Other,
        text: Some(text.into()),
        modifiers: tondo::Modifiers::default(),
    })
}

fn key(key: tondo::Key) -> InputEvent {
    InputEvent::Key(tondo::KeyInput {
        key,
        text: None,
        modifiers: tondo::Modifiers::default(),
    })
}

#[test]
fn typing_and_the_input_method_edit_the_app_value() {
    let mut harness = Harness::new(Rename::default(), WIDTH, 120);
    harness.settle();
    assert!(
        harness.runtime.text_cursor(MAIN_WINDOW).is_none(),
        "没焦点不报光标"
    );
    harness.click(100.0, 36.0);
    harness.settle();
    for text in ["a", "b", " ", "c"] {
        harness.send(typed(text));
        harness.frame();
    }
    assert_eq!(harness.runtime.app().name, "abc");
    harness.send(InputEvent::Ime(tondo::ImeInput::Preedit(Some(
        tondo::Preedit {
            text: "wen".into(),
            cursor: None,
        },
    ))));
    harness.frame();
    assert_eq!(harness.runtime.app().name, "abc", "正在拼的字不算值");
    harness.send(InputEvent::Ime(tondo::ImeInput::Preedit(None)));
    harness.send(InputEvent::Ime(tondo::ImeInput::Commit("文件".into())));
    harness.frame();
    assert_eq!(harness.runtime.app().name, "abc文件");
    let caret = harness
        .runtime
        .text_cursor(MAIN_WINDOW)
        .expect("有焦点报光标");
    assert!(caret.x > 40 && caret.height > 10, "{caret:?}");
    harness.send(key(tondo::Key::Backspace));
    harness.send(key(tondo::Key::Home));
    harness.send(typed("/"));
    harness.send(key(tondo::Key::Enter));
    harness.settle();
    assert_eq!(harness.runtime.app().name, "/abc文");
    assert!(harness.runtime.app().submitted);
    // 点在最左边：光标放到开头。
    harness.click(31.0, 36.0);
    harness.send(typed("x"));
    harness.settle();
    assert_eq!(harness.runtime.app().name, "x/abc文");
}

/// 按 Esc 是放弃（改名放弃、不提交），点到别处只是走了焦点：应用分得开这两件事。
#[test]
fn escape_cancels_while_clicking_elsewhere_only_leaves() {
    let mut harness = Harness::new(Rename::default(), WIDTH, 120);
    harness.settle();
    harness.click(100.0, 36.0);
    harness.settle();
    assert!(harness.runtime.app().focused);
    harness.click(100.0, 100.0);
    harness.settle();
    let app = harness.runtime.app();
    assert!(!app.focused && !app.canceled, "点到别处不算放弃");
    harness.click(100.0, 36.0);
    harness.send(key(tondo::Key::Escape));
    harness.settle();
    let app = harness.runtime.app();
    assert!(!app.focused && app.canceled && !app.submitted);
}

/// 改名框拿到焦点时选中名字不带扩展名的那段：打字换掉它，扩展名留着。
#[test]
fn a_range_chosen_for_focus_is_selected_when_focus_arrives() {
    struct Stem(String);
    impl App for Stem {
        fn view(&self, _window: WindowId) -> Element<Self> {
            column![crate::text_input(self.0.as_str())
                .select_on_focus(0..6)
                .on_change(|app: &mut Stem, text| app.0 = text)]
            .padding(16)
            .into()
        }
    }
    let mut harness = Harness::new(Stem("report.txt".into()), WIDTH, 120);
    harness.settle();
    let (x, y, button) = (100.0, 36.0, PointerButton::Primary);
    harness.send(InputEvent::PointerMoved { x, y });
    harness.send(InputEvent::PointerPressed { x, y, button });
    // 手抖了一下：不算拖着选。
    harness.send(InputEvent::PointerMoved { x: x + 1.0, y });
    harness.send(InputEvent::PointerReleased {
        x: x + 1.0,
        y,
        button,
    });
    harness.settle();
    let tree = harness.tree();
    let input = tree.collect(|widget| widget.as_any().is::<crate::TextInput<Stem>>())[0];
    let input = tree
        .widget(input)
        .as_any()
        .downcast_ref::<crate::TextInput<Stem>>()
        .expect("刚按类型找的");
    assert!(input.probe().selection.is_some(), "看得出选中了");
    harness.send(typed("n"));
    harness.settle();
    assert_eq!(harness.runtime.app().0, "n.txt");
}

/// 框开着时应用再要一次全选（又按了一次编辑地址的快捷键）：接着打的字把整段换掉；没再要时重新描述不动光标。
#[test]
fn asking_again_selects_the_whole_field() {
    struct Address {
        text: String,
        requests: u64,
    }
    impl App for Address {
        fn view(&self, _window: WindowId) -> Element<Self> {
            column![crate::text_input(self.text.as_str())
                .select_all_requests(self.requests)
                .on_submit(|app: &mut Address| app.requests += 1)
                .on_change(|app: &mut Address, text| app.text = text)]
            .padding(16)
            .into()
        }
    }
    let address = Address {
        text: "/home".into(),
        requests: 1,
    };
    let mut harness = Harness::new(address, WIDTH, 120);
    harness.settle();
    harness.click(300.0, 36.0);
    harness.send(typed("/a"));
    harness.settle();
    harness.send(typed("b"));
    harness.settle();
    assert_eq!(harness.runtime.app().text, "/home/ab");
    harness.send(key(tondo::Key::Enter));
    harness.settle();
    harness.send(typed("~"));
    harness.settle();
    assert_eq!(harness.runtime.app().text, "~");
}

/// 清空的叉：有字才有，点了清空交给应用，光标还在框里接着打；空着时那块地方点的是框。
#[test]
fn the_clear_button_empties_the_field_and_keeps_the_focus() {
    struct Search(String);
    impl App for Search {
        fn view(&self, _window: WindowId) -> Element<Self> {
            column![crate::text_input(self.0.as_str())
                .clearable("清空")
                .on_change(|app: &mut Search, text| app.0 = text)]
            .padding(16)
            .into()
        }
    }
    let mut harness = Harness::new(Search("report".into()), WIDTH, 120);
    harness.settle();
    let field = harness
        .runtime
        .bounds_of::<crate::TextInput<Search>>(MAIN_WINDOW)[0];
    let cross = (f64::from(field.right() - 20), f64::from(field.y + 20));
    harness.click(cross.0, cross.1);
    harness.settle();
    assert_eq!(harness.runtime.app().0, "");
    harness.send(typed("a"));
    harness.settle();
    assert_eq!(harness.runtime.app().0, "a");
    harness.click(cross.0, cross.1);
    harness.settle();
    harness.click(cross.0, cross.1);
    harness.send(typed("b"));
    harness.settle();
    assert_eq!(harness.runtime.app().0, "b");
}

/// 滑块悬停时整条被窗口的悬停底包着，圆钮自己不亮光晕（2026-12-14 用户：「拖动条没有鼠标悬浮高亮。是有的，
/// 但是不是我要的」）；按住拖的时候光晕照样亮。
#[test]
fn the_slider_is_ringed_by_the_window_hover_and_its_halo_waits_for_a_press() {
    let mut harness = Harness::new(Prefs::default(), WIDTH, HEIGHT);
    harness.settle();
    let bar = harness
        .runtime
        .bounds_of::<crate::Slider<Prefs>>(MAIN_WINDOW)[0];
    let middle = bar.y + bar.height / 2;
    // 值在下限，圆钮在最左头：圆钮正上方、控件里面、光晕里面的一点。
    let knob = (bar.x + 9, middle);
    let halo = (knob.0, middle - 11);
    let plain = harness.pixel(halo.0, halo.1);
    harness.send(InputEvent::PointerMoved {
        x: f64::from(knob.0),
        y: f64::from(knob.1),
    });
    harness.settle();
    assert_eq!(
        harness.runtime.glow_rects(MAIN_WINDOW)[1],
        Some(bar.inset(-7))
    );
    assert_eq!(harness.runtime.glow_ring(MAIN_WINDOW), Some(4.0));
    assert_eq!(harness.pixel(halo.0, halo.1), plain, "悬停时圆钮不亮光晕");
    harness.send(InputEvent::PointerPressed {
        x: f64::from(knob.0),
        y: f64::from(knob.1),
        button: PointerButton::Primary,
    });
    harness.settle();
    assert_ne!(harness.pixel(halo.0, halo.1), plain, "按住时亮");
}

/// 文件拖到放得下的那一块上：接住（平台告诉对方能放），放下了地址交给应用；文字拖过来不接。
#[test]
fn files_dropped_on_a_drop_area_reach_the_app() {
    #[derive(Default)]
    struct Folder {
        dropped: Vec<(String, tondo::DragOrigin)>,
    }
    impl App for Folder {
        fn view(&self, _window: WindowId) -> Element<Self> {
            crate::drop_area(
                crate::text("文件区")
                    .width(crate::fill())
                    .height(crate::fill()),
                |_: &Folder, _| tondo::TransferKinds::FILES,
                |app: &mut Folder, dropped, origin| {
                    let Ok(tondo::Transfer::Files(uris)) = dropped else {
                        unreachable!("只收文件");
                    };
                    app.dropped
                        .extend(uris.iter().map(|uri| (uri.clone(), origin)));
                },
            )
            .into()
        }
    }
    let mut harness = Harness::new(Folder::default(), WIDTH, 120);
    harness.settle();
    let offered = |files: bool| tondo::TransferKinds {
        text: !files,
        files,
        ..tondo::TransferKinds::NONE
    };
    let accepted = |harness: &mut Harness<Folder>, files: bool| {
        harness
            .request(InputEvent::DragEntered {
                x: 50.0,
                y: 50.0,
                offered: offered(files),
                origin: tondo::DragOrigin::OtherApp,
            })
            .accept_drop
            .is_some_and(|kinds| kinds.files)
    };
    assert!(!accepted(&mut harness, false), "文字不接");
    assert!(accepted(&mut harness, true));
    harness.send(InputEvent::Dropped {
        x: 50.0,
        y: 50.0,
        transfer: Ok(tondo::Transfer::Files(vec!["file:///a".into()].into())),
        origin: tondo::DragOrigin::ThisApp,
    });
    harness.settle();
    assert_eq!(
        harness.runtime.app().dropped,
        vec![("file:///a".to_owned(), tondo::DragOrigin::ThisApp)],
        "自己拖出来的照样说是自己的"
    );
}

/// 密码框：每个字一个点，打的字照样交给应用；全选了也复制不出去、不进主选区；读屏软件也只拿到点。
#[test]
fn a_password_input_shows_dots_and_keeps_the_secret_in() {
    #[derive(Default)]
    struct Secret(String);
    impl App for Secret {
        fn view(&self, _window: WindowId) -> Element<Self> {
            column![crate::password_input(self.0.as_str())
                .on_change(|app: &mut Secret, text| app.0 = text)]
            .padding(16)
            .into()
        }
    }
    let mut harness = Harness::new(Secret::default(), WIDTH, 120);
    harness.settle();
    harness.click(100.0, 36.0);
    for each in ["p", "ä", "ß"] {
        harness.send(typed(each));
    }
    harness.settle();
    assert_eq!(harness.runtime.app().0, "päß");
    let ctrl = |text: &str| {
        InputEvent::Key(tondo::KeyInput {
            key: tondo::Key::Other,
            text: Some(text.into()),
            modifiers: tondo::Modifiers {
                ctrl: true,
                ..tondo::Modifiers::default()
            },
        })
    };
    let selected = harness.request(ctrl("a"));
    let copied = harness.request(ctrl("c"));
    assert!(selected.primary.is_none() && copied.copy.is_none());
    // 删掉中间那个：点和字一一对上。
    harness.send(key(tondo::Key::End));
    harness.send(key(tondo::Key::Left));
    harness.send(key(tondo::Key::Backspace));
    harness.settle();
    assert_eq!(harness.runtime.app().0, "pß");
}

/// 一个有时候点不了的开关。
struct Lockable {
    unlocked: bool,
}

impl App for Lockable {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let toggle = switch("切换文件时关闭", true);
        let toggle = match self.unlocked {
            true => toggle.on_toggle(|_: &mut Lockable, _| {}),
            false => toggle,
        };
        column![toggle].into()
    }
}

/// 开关变得能点、不能点时淡过去，不跳；一开始就点不了的直接是淡的。
#[test]
fn a_switch_fades_between_locked_and_unlocked() {
    let mut harness = Harness::new(Lockable { unlocked: false }, 200, 60);
    // 开着的开关，圆钮在右头：轨道左头是强调色，蓝的那一份最看得出淡没淡。
    let blue = |harness: &Harness<Lockable>| {
        let bounds = harness.bounds_at(100.0, 20.0);
        let [_, _, blue, _] = harness.pixel(bounds.right() - 38, bounds.y + bounds.height / 2);
        blue
    };
    harness.frame();
    let locked = blue(&harness);
    harness.settle();
    assert_eq!(blue(&harness), locked, "一开始就点不了：第一帧就是淡的");

    let mut seen = Vec::new();
    for unlocked in [true, false] {
        harness.change(|app| app.unlocked = unlocked);
        let from = blue(&harness);
        harness.frames(4);
        let halfway = blue(&harness);
        harness.settle();
        let to = blue(&harness);
        assert!(
            halfway > from.min(to) && halfway < from.max(to),
            "{from} → {halfway} → {to}"
        );
        seen.push(to);
    }
    assert!(seen[0] > locked);
    assert_eq!(seen[1], locked);
}
