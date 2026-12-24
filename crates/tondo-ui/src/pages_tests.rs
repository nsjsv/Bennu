//! 一层层进去的页（[`crate::pages`]）：进去时新页从右边盖上来、旧页往左退着淡掉；退出来反过来；同一层换页直接换；
//! 走着的那页点不到，走完拿掉。每一帧照样核对两条不变量（见 [`super::harness`]）。

use tondo::Application;

use super::harness::Harness;
use crate::{
    button, column, container, fill, pages, switch, App, Button, Choice, Element, Tone, WindowId,
    MAIN_WINDOW,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
enum Page {
    #[default]
    Home,
    Other,
    Logs,
}

#[derive(Default)]
struct Settings {
    page: Page,
    opened: u32,
    detailed: bool,
}

impl Settings {
    fn depth(&self) -> usize {
        usize::from(self.page == Page::Logs)
    }
}

impl App for Settings {
    fn view(&self, _window: WindowId) -> Element<Self> {
        // 主页、别的页上是一个按钮，日志页上是一个开关：按控件的种类认是哪一页。
        let content: Element<Self> = match self.page {
            Page::Home | Page::Other => button("日志")
                .on_press(|app: &mut Settings| {
                    app.opened += 1;
                    app.page = Page::Logs;
                })
                .into(),
            Page::Logs => switch("详细", self.detailed)
                .on_toggle(|app: &mut Settings, on| app.detailed = on)
                .into(),
        };
        let page = container(column![content].padding(20))
            .background(Tone::Card)
            .width(fill())
            .height(fill());
        pages(self.depth(), Element::from(page).key(self.page)).into()
    }
}

fn settings() -> Harness<Settings> {
    let mut harness = Harness::new(Settings::default(), 400, 200);
    harness.settle();
    harness
}

fn home_button(harness: &Harness<Settings>) -> Option<tondo::Rect> {
    harness
        .runtime
        .bounds_of::<Button<Settings>>(MAIN_WINDOW)
        .first()
        .copied()
}

fn logs_switch(harness: &Harness<Settings>) -> Option<tondo::Rect> {
    harness
        .runtime
        .bounds_of::<Choice<Settings>>(MAIN_WINDOW)
        .first()
        .copied()
}

#[test]
fn going_deeper_slides_the_new_page_in_over_the_old_one() {
    let mut harness = settings();
    let home = home_button(&harness).expect("主页");
    harness.click(f64::from(home.x) + 4.0, f64::from(home.y) + 4.0);
    assert_eq!(harness.runtime.app().opened, 1);
    let mut frames = Vec::new();
    while harness.wants_frame() {
        harness.frame();
        if let (Some(old), Some(new)) = (home_button(&harness), logs_switch(&harness)) {
            frames.push((old.x, new.x));
        }
    }
    let settled = logs_switch(&harness).expect("日志页");
    assert_eq!(settled.x, home.x, "落在原来那页的位置");
    assert!(home_button(&harness).is_none(), "走完的那页拿掉了");
    assert!(frames.len() > 3, "滑了几帧：{frames:?}");
    assert!(
        frames
            .windows(2)
            .all(|pair| pair[1].0 <= pair[0].0 && pair[1].1 <= pair[0].1),
        "两页一起往左走：{frames:?}"
    );
    let (old_x, new_x) = frames[1];
    assert!(
        new_x > settled.x && old_x < home.x,
        "新页从右边来，旧页往左退：{frames:?}"
    );
    let (old_moved, new_moved) = (home.x - old_x, 400 + settled.x - new_x);
    assert!(
        (old_moved * 4 - new_moved).abs() <= 4,
        "旧页只退新页走的四分之一：{frames:?}"
    );
}

#[test]
fn the_page_on_its_way_out_cannot_be_pressed() {
    let mut harness = settings();
    let home = home_button(&harness).expect("主页");
    harness.click(f64::from(home.x) + 4.0, f64::from(home.y) + 4.0);
    harness.frames(2);
    let leaving = home_button(&harness).expect("还在走");
    harness.change(|app| app.page = Page::Logs);
    harness.click(f64::from(leaving.x) + 2.0, f64::from(leaving.y) + 4.0);
    assert_eq!(harness.runtime.app().opened, 1, "走着的那页点不到");
    harness.settle();
}

#[test]
fn coming_back_slides_the_page_away_and_the_one_below_returns() {
    let mut harness = settings();
    let home = home_button(&harness).expect("主页");
    harness.change(|app| app.page = Page::Logs);
    harness.settle();
    let logs = logs_switch(&harness).expect("日志页");
    harness.change(|app| app.page = Page::Home);
    let mut frames = Vec::new();
    while harness.wants_frame() {
        harness.frame();
        if let (Some(below), Some(leaving)) = (home_button(&harness), logs_switch(&harness)) {
            let shown = harness
                .runtime
                .opacities_of::<Button<Settings>>(MAIN_WINDOW)[0];
            frames.push((below.x, leaving.x, shown));
        }
    }
    assert_eq!(home_button(&harness).map(|rect| rect.x), Some(home.x));
    assert!(logs_switch(&harness).is_none());
    assert!(
        frames
            .windows(2)
            .all(|pair| pair[1].0 >= pair[0].0 && pair[1].1 >= pair[0].1),
        "两页一起往右走：{frames:?}"
    );
    let (below_x, leaving_x, _) = frames[frames.len() / 2];
    assert!(below_x < home.x && leaving_x > logs.x, "{frames:?}");
}

#[test]
fn switching_pages_at_the_same_depth_is_immediate() {
    let mut harness = settings();
    let home = home_button(&harness).expect("主页");
    harness.change(|app| app.page = Page::Other);
    harness.frame();
    let buttons = harness.runtime.bounds_of::<Button<Settings>>(MAIN_WINDOW);
    assert_eq!(buttons.len(), 1, "原来那页这就拿掉了");
    assert_eq!(buttons[0].x, home.x, "新页直接在原处，不滑");
}

#[test]
fn going_back_halfway_turns_around_from_where_it_is() {
    let mut harness = settings();
    harness.change(|app| app.page = Page::Logs);
    harness.frames(4);
    let halfway = logs_switch(&harness).expect("在来").x;
    harness.change(|app| app.page = Page::Home);
    let mut frames = Vec::new();
    while harness.wants_frame() {
        harness.frame();
        if let Some(switch) = logs_switch(&harness) {
            frames.push(switch.x);
        }
    }
    assert!(
        frames.windows(2).all(|pair| pair[1] >= pair[0]),
        "从半路往右回去，不先跳：{halfway} → {frames:?}"
    );
    assert!(
        frames[0] < halfway + 400 / 4,
        "从半路接着走：{halfway} → {frames:?}"
    );
    assert!(logs_switch(&harness).is_none());
    assert!(home_button(&harness).is_some());
}

#[test]
fn a_new_description_mid_slide_carries_on() {
    let mut harness = settings();
    harness.change(|app| app.page = Page::Logs);
    harness.frames(3);
    let before = logs_switch(&harness).expect("在来").x;
    harness.change(|app| app.detailed = true);
    harness.frame();
    let after = logs_switch(&harness).expect("在来").x;
    assert!(after < before, "接着往左走，不从头来：{before} → {after}");
    harness.settle();
    assert!(home_button(&harness).is_none());
}

#[test]
fn with_reduced_motion_the_new_page_is_there_at_once() {
    let mut harness = settings();
    harness.runtime.system_settings(tondo::SystemSettings {
        reduced_motion: true,
        ..tondo::SystemSettings::default()
    });
    let home = home_button(&harness).expect("主页");
    harness.change(|app| app.page = Page::Logs);
    harness.frames(2);
    assert_eq!(logs_switch(&harness).map(|rect| rect.x), Some(home.x));
    assert!(home_button(&harness).is_none());
    tondo::set_reduced_motion(false);
}

/// 新页里一出现就要焦点的输入框（排版时才建出来）。
#[derive(Default)]
struct Search {
    deeper: bool,
    typed: String,
}

impl App for Search {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let page: Element<Self> = match self.deeper {
            false => button("搜").into(),
            true => crate::text_input(self.typed.as_str())
                .focused(true)
                .on_change(|app: &mut Search, text| app.typed = text)
                .into(),
        };
        pages(usize::from(self.deeper), page.key(self.deeper)).into()
    }
}

#[test]
fn a_new_page_that_wants_the_focus_gets_it_as_it_slides_in() {
    let mut harness = Harness::new(Search::default(), 400, 200);
    harness.settle();
    harness.change(|app| app.deeper = true);
    harness.frames(2);
    harness.send(tondo::InputEvent::Ime(tondo::ImeInput::Commit(
        "日志".into(),
    )));
    assert_eq!(harness.runtime.app().typed, "日志", "还在滑着就能打字");
    harness.settle();
}

#[test]
fn the_page_underneath_dims_instead_of_fading() {
    let mut harness = settings();
    let before = harness.pixel(4, 150);
    harness.change(|app| app.page = Page::Logs);
    harness.frames(4);
    let middle = harness.pixel(4, 150);
    assert!(
        middle[..3]
            .iter()
            .zip(&before[..3])
            .all(|(now, was)| now < was),
        "左边还露着的旧页压暗了：{before:?} → {middle:?}"
    );
    // 压暗是中间垫的一层，旧页自己照常画（不淡出：淡出要整页另画一层）。
    let tree = harness.tree();
    let old = tree.collect(|widget| widget.as_any().is::<Button<Settings>>())[0];
    assert_eq!(tree.opacity(tree.path_to(old)[1]), 1.0);
    harness.settle();
}

/// 对话框里的两页：高度跟着内容，第二页高得多。
#[derive(Default)]
struct Convert {
    advanced: bool,
}

impl App for Convert {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let height = if self.advanced { 160 } else { 40 };
        let page: Element<Self> = column![crate::space(0, height)]
            .width(fill())
            .height(crate::Length::Shrink)
            .into();
        let pages = pages(usize::from(self.advanced), page.key(self.advanced));
        // 下面那个按钮挨着页的下沿，看它就知道页有多高。
        column![pages, button("下面").on_press(|_: &mut Self| {})]
            .height(crate::Length::Shrink)
            .into()
    }
}

#[test]
fn pages_of_different_heights_grow_and_shrink_with_the_slide() {
    let below = |harness: &Harness<Convert>| {
        let buttons = harness.runtime.bounds_of::<Button<Convert>>(MAIN_WINDOW);
        buttons.last().expect("下面的按钮").y
    };
    let mut harness = Harness::new(Convert::default(), 400, 300);
    harness.settle();
    let mut watch = |advanced: bool| {
        let mut seen = vec![below(&harness)];
        harness.change(|app| app.advanced = advanced);
        while harness.wants_frame() {
            harness.frame();
            seen.push(below(&harness));
        }
        seen
    };
    let growing = watch(true);
    assert_eq!((growing[0], growing[growing.len() - 1]), (40, 160));
    let shrinking = watch(false);
    assert_eq!((shrinking[0], shrinking[shrinking.len() - 1]), (160, 40));
    for heights in [growing, shrinking] {
        let largest = heights
            .windows(2)
            .map(|pair| (pair[1] - pair[0]).abs())
            .max();
        assert!(largest < Some(45), "一步步变，不跳：{heights:?}");
    }
}
