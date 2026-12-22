//! 透明的窗口：窗口底、内容那张纸透多少，浮层里的滚动区不会打出洞，淡入时半透明的底不叠两层。
//! 每一帧照样核对两条不变量（见 [`super::harness`]）。

use tondo::{Backdrop, Color, InputEvent, WindowState};

use super::{grounds, harness::Harness};
use crate::theme::contrast;
use crate::{
    column, container, dialog, fade_in, fill, row, scroll, space, text, App, Element, Theme, Tone,
    Window, WindowId, MAIN_WINDOW,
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
        let sheet = container(fade_in(page))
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
    let fullscreen = WindowState {
        fullscreen: true,
        ..usual
    };
    for state in [sharp, fullscreen] {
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

/// 后面是最亮的白、最暗的黑时，窗口底和纸上的字也看得清：正文 4.5:1，次要的字 3:1。
#[test]
fn text_reads_well_whatever_is_behind_the_window() {
    for theme in [Theme::dark(), Theme::light()] {
        let (window, sheet) = grounds(Backdrop::Blurred, &theme);
        for behind in [Color::hex(0xffffff), Color::hex(0x000000)] {
            for ground in [window, sheet] {
                let back = behind.over(ground);
                let palette = &theme.palette;
                let (text, muted) = (contrast(palette.text, back), contrast(palette.muted, back));
                assert!(
                    text >= 4.5 && muted >= 3.0,
                    "{back:?}：正文 {text:.2}，次要的字 {muted:.2}"
                );
            }
        }
    }
}
