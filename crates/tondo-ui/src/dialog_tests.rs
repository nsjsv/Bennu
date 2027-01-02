//! 对话框：开着时焦点挪进框里、Tab 只在框里转、Esc 和回车、点背后落不到底下、快捷键不响，关了焦点
//! 回到原处、框里的东西拿掉。每一帧照样核对两条不变量（见 [`super::harness`]）。

use tondo::{InputEvent, Key, KeyInput, Modifiers};

use super::harness::Harness;
use crate::{
    button, column, dialog, row, scroll, select, text, text_input, App, Element, Length, WindowId,
};

const WIDTH: u32 = 480;
const HEIGHT: u32 = 360;
/// 背后的输入框、「删除…」按钮在哪。
const OUTSIDE: (f64, f64) = (100.0, 24.0);
const BEHIND: (f64, f64) = (30.0, 70.0);

#[derive(Default)]
struct Files {
    deleting: bool,
    outside: String,
    note: String,
    other: String,
    /// 背后那个按钮按了几次、快捷键响了几次。
    pressed: u32,
    shortcuts: u32,
    dismissed: u32,
    confirmed: u32,
}

impl App for Files {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let confirm = column![
            text("把「报告.pdf」移到回收站？"),
            text_input(self.note.as_str()).on_change(|app: &mut Files, text| app.note = text),
            text_input(self.other.as_str()).on_change(|app: &mut Files, text| app.other = text),
            row![
                button("取消").on_press(|app: &mut Files| app.deleting = false),
                button("删除").on_press(|app: &mut Files| {
                    app.confirmed += 1;
                    app.deleting = false;
                }),
            ]
            .gap(8.0),
        ]
        .gap(12.0);
        column![
            text_input(self.outside.as_str()).on_change(|app: &mut Files, text| app.outside = text),
            button("删除…").on_press(|app: &mut Files| {
                app.pressed += 1;
                app.deleting = true;
            }),
            dialog(self.deleting.then(|| confirm.into()))
                .on_dismiss(|app: &mut Files| {
                    app.dismissed += 1;
                    app.deleting = false;
                })
                .on_confirm(|app: &mut Files| {
                    app.confirmed += 1;
                    app.deleting = false;
                }),
        ]
        .gap(8.0)
        .padding(12)
        .into()
    }

    /// 只数响了几次，不接住：Tab 照样换焦点。
    fn shortcut(&mut self, _window: WindowId, _key: &KeyInput) -> bool {
        self.shortcuts += 1;
        false
    }
}

fn files() -> Harness<Files> {
    let mut harness = Harness::new(Files::default(), WIDTH, HEIGHT);
    harness.settle();
    harness
}

fn press(harness: &mut Harness<Files>, key: Key, text: Option<&str>) {
    harness.send(InputEvent::Key(KeyInput {
        key,
        text: text.map(str::to_owned),
        modifiers: Modifiers::default(),
    }));
    harness.settle();
}

fn typed(harness: &mut Harness<Files>, letter: &str) {
    press(harness, Key::Other, Some(letter));
}

fn click(harness: &mut Harness<Files>, (x, y): (f64, f64)) {
    harness.click(x, y);
    harness.settle();
}

#[test]
fn focus_moves_in_tab_stays_inside_and_escape_brings_it_back() {
    let mut harness = files();
    click(&mut harness, OUTSIDE);
    typed(&mut harness, "a");
    // 快捷键、后台的事开的（点按钮开是按在输入框外面，焦点先交出去了）。
    harness.change(|app| app.deleting = true);
    harness.settle();
    typed(&mut harness, "x");
    assert_eq!(
        harness.runtime.app().note,
        "x",
        "开了焦点在框里第一个输入框"
    );
    press(&mut harness, Key::Tab, None);
    typed(&mut harness, "y");
    // 再往后是「取消」「删除」两个按钮，然后转回第一个输入框。
    for _ in 0..3 {
        press(&mut harness, Key::Tab, None);
    }
    typed(&mut harness, "z");
    let app = harness.runtime.app();
    assert_eq!(
        (app.note.as_str(), app.other.as_str(), app.outside.as_str()),
        ("xz", "y", "a"),
        "Tab 只在框里转：两个输入框、两个按钮"
    );
    // 框里空白处（卡片上边那行字）按一下：输入框交出焦点，不再被拉回第一个。
    let card = harness.runtime.bounds_of::<crate::Text>(crate::MAIN_WINDOW)[0];
    click(
        &mut harness,
        (f64::from(card.x) + 4.0, f64::from(card.y + card.height / 2)),
    );
    // 应用状态变了、描述换了一遍也不拉回去。
    harness.change(|_| {});
    harness.settle();
    typed(&mut harness, "w");
    let app = harness.runtime.app();
    assert_eq!(
        (app.note.as_str(), app.other.as_str()),
        ("xz", "y"),
        "交出去了"
    );
    // 输入框拿着焦点也是按一下 Esc 就关。
    press(&mut harness, Key::Escape, None);
    assert!(!harness.runtime.app().deleting);
    assert_eq!(harness.runtime.app().dismissed, 1);
    typed(&mut harness, "b");
    assert_eq!(
        harness.runtime.app().outside,
        "ab",
        "关了焦点回到原来的输入框"
    );
}

#[test]
fn the_backdrop_swallows_pointers_and_shortcuts_and_enter_confirms() {
    let mut harness = files();
    click(&mut harness, BEHIND);
    assert_eq!(harness.runtime.app().pressed, 1);
    let shortcuts = harness.runtime.app().shortcuts;
    click(&mut harness, BEHIND);
    assert_eq!(harness.runtime.app().pressed, 1, "点背后落不到底下");
    assert!(harness.runtime.app().deleting, "点背后不关");
    // 输入框不收的键（功能键）落到对话框外面也不响。
    press(&mut harness, Key::Other, None);
    assert_eq!(
        harness.runtime.app().shortcuts,
        shortcuts,
        "开着时快捷键不响"
    );
    press(&mut harness, Key::Enter, None);
    assert_eq!(harness.runtime.app().confirmed, 1);
    assert!(!harness.runtime.app().deleting);
    // 关了：框里的输入框拿掉了，Tab 只在背后那一个上；背后的按钮又点得到了。
    press(&mut harness, Key::Tab, None);
    typed(&mut harness, "c");
    assert_eq!(harness.runtime.app().outside, "c");
    assert_eq!(harness.runtime.app().note, "");
    click(&mut harness, BEHIND);
    assert_eq!(harness.runtime.app().pressed, 2);
}

/// 页面主体是一个说「该有焦点」的列表，上面能弹确认框。
#[derive(Default)]
struct Pager {
    selection: crate::Selection,
    confirming: bool,
}

impl App for Pager {
    fn view(&self, _window: WindowId) -> Element<Self> {
        column![
            crate::list(200, 20.0, |_: &Pager, index| {
                text(format!("第 {index} 行")).into()
            })
            .selection(self.selection.clone())
            .on_select(|app: &mut Pager, selection| app.selection = selection)
            .focused(true),
            dialog(self.confirming.then(|| text("确定？").into()))
                .on_dismiss(|app: &mut Pager| app.confirming = false),
        ]
        .into()
    }

    fn shortcut(&mut self, _window: WindowId, key: &KeyInput) -> bool {
        // 列表不管字母：`d` 落到这里，开确认框。
        let open = key.text.as_deref() == Some("d");
        self.confirming |= open;
        open
    }
}

#[test]
fn a_list_that_wants_focus_pages_by_its_own_height_and_yields_to_a_dialog() {
    // 300 高、每行 20：一页 15 行。
    let mut harness = Harness::new(Pager::default(), 300, 300);
    harness.settle();
    let cursor = |harness: &Harness<Pager>| harness.runtime.app().selection.cursor();
    press_in(&mut harness, Key::Down, None);
    assert_eq!(
        cursor(&harness),
        Some(0),
        "没点过也拿着焦点：方向键落在第一行"
    );
    press_in(&mut harness, Key::PageDown, None);
    assert_eq!(cursor(&harness), Some(15), "一页按自己看得见的高度翻");
    press_in(&mut harness, Key::Other, Some("d"));
    assert!(harness.runtime.app().confirming);
    press_in(&mut harness, Key::Down, None);
    assert_eq!(cursor(&harness), Some(15), "确认框开着：列表要焦点也不给");
    press_in(&mut harness, Key::Escape, None);
    press_in(&mut harness, Key::Down, None);
    assert_eq!(cursor(&harness), Some(16), "关了焦点回到列表");
}

fn press_in(harness: &mut Harness<Pager>, key: Key, text: Option<&str>) {
    harness.send(InputEvent::Key(KeyInput {
        key,
        text: text.map(str::to_owned),
        modifiers: Modifiers::default(),
    }));
    harness.settle();
}

/// 问的是哪一个由应用记着；关上时它已经清掉了。
#[derive(Default)]
struct Asking {
    file: Option<String>,
}

impl App for Asking {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let Some(file) = &self.file else {
            return column![dialog(None)].into();
        };
        let question = text(format!("删掉「{file}」？")).width(crate::fill());
        column![dialog(Some(question.into()))
            .width(560.0)
            .on_dismiss(|app: &mut Asking| app.file = None)]
        .into()
    }
}

/// 关上时应用只说没有了，卡片照原来的话、原来的宽淡出去，只往下退几个像素。
#[test]
fn a_closing_dialog_keeps_saying_what_it_asked_until_it_is_gone() {
    let mut harness = Harness::new(
        Asking {
            file: Some("报告.pdf".into()),
        },
        700,
        200,
    );
    harness.settle();
    let question = |harness: &Harness<Asking>| {
        let texts = harness.runtime.bounds_of::<crate::Text>(crate::MAIN_WINDOW);
        texts.first().copied()
    };
    let open = question(&harness).expect("开着");
    press_in_asking(&mut harness, Key::Escape);
    assert_eq!(harness.runtime.app().file, None);
    let mut last = open;
    let mut frames = 0;
    while let Some(now) = question(&harness) {
        assert_eq!((now.x, now.width), (open.x, open.width));
        assert_eq!(now.height, open.height);
        assert!(now.y >= last.y, "{now:?}");
        last = now;
        frames += 1;
        harness.frame();
    }
    assert!(frames > 3 && last.y > open.y);
}

fn press_in_asking(harness: &mut Harness<Asking>, key: Key) {
    harness.send(InputEvent::Key(KeyInput {
        key,
        text: None,
        modifiers: Modifiers::default(),
    }));
}

/// 标题、一列能滚的行、底下一个按钮。
struct Long {
    lines: usize,
}

impl App for Long {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let lines = (0..self.lines)
            .map(|line| text(format!("第 {line} 行")).into())
            .collect();
        let content = column![
            text("标题"),
            scroll(crate::column(lines)).height(Length::Shrink),
            button("好"),
        ]
        .gap(8.0);
        column![dialog(Some(content.into()))].into()
    }
}

#[test]
fn a_dialog_taller_than_the_window_shrinks_only_its_scroll_area() {
    let mut harness = Harness::new(Long { lines: 3 }, 400, 600);
    harness.settle();
    let scroll = harness
        .runtime
        .bounds_of::<crate::Scroll<Long>>(crate::MAIN_WINDOW)[0];
    let texts = harness.runtime.bounds_of::<crate::Text>(crate::MAIN_WINDOW);
    let last = texts[3];
    assert_eq!(
        scroll.y + scroll.height,
        last.y + last.height,
        "放得下时滚动区和里面的行一样高，框不撑满窗口"
    );
    harness.change(|app| app.lines = 200);
    harness.settle();
    let scroll = harness
        .runtime
        .bounds_of::<crate::Scroll<Long>>(crate::MAIN_WINDOW)[0];
    let button = harness
        .runtime
        .bounds_of::<crate::Button<Long>>(crate::MAIN_WINDOW)[0];
    assert!(
        button.y + button.height <= 600 && button.y > scroll.y + scroll.height,
        "放不下时按钮还在窗口里、在滚动区下面：{scroll:?} {button:?}"
    );
}

/// 框里是一个多行输入框；Ctrl+回车是填完了。
#[derive(Default)]
struct Names {
    draft: String,
    done: u32,
}

impl App for Names {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let draft = crate::text_area(self.draft.as_str())
            .on_change(|app: &mut Names, draft| app.draft = draft);
        dialog(Some(draft.into()))
            .on_key(|input| {
                (input.key == Key::Enter && input.modifiers.ctrl)
                    .then(|| Box::new(|app: &mut Names| app.done += 1) as crate::KeyAction<Names>)
            })
            .into()
    }
}

#[test]
fn a_dialog_takes_the_keys_its_fields_leave() {
    let mut harness = Harness::new(Names::default(), WIDTH, HEIGHT);
    harness.settle();
    let mut enter = |ctrl| {
        harness.send(InputEvent::Key(KeyInput {
            key: Key::Enter,
            text: None,
            modifiers: Modifiers {
                ctrl,
                ..Modifiers::default()
            },
        }));
        harness.settle();
        let app = harness.runtime.app();
        (app.draft.clone(), app.done)
    };
    assert_eq!(enter(false), ("\n".to_owned(), 0), "单按是换行");
    assert_eq!(enter(true), ("\n".to_owned(), 1));
}

/// 新建压缩包那样的框：里面有一个下拉选择。
#[derive(Default)]
struct Packing {
    dismissed: bool,
}

impl App for Packing {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let formats = select(["zip", "7z", "tar"], 0).on_select(|_: &mut Packing, _| {});
        let packing = (!self.dismissed).then(|| column![formats].into());
        column![dialog(packing).on_dismiss(|app: &mut Packing| app.dismissed = true)].into()
    }
}

/// 展开着下拉时 Esc 先收下拉，再按一次才关对话框：不然选错一样就把填好的整个框丢了。
#[test]
fn escape_closes_an_open_drop_down_before_the_dialog_it_is_in() {
    let mut harness = Harness::new(Packing::default(), 480, 360);
    harness.settle();
    let formats = harness
        .runtime
        .bounds_of::<crate::Select<Packing>>(crate::MAIN_WINDOW)[0];
    harness.click(
        f64::from(formats.x + formats.width / 2),
        f64::from(formats.y + formats.height / 2),
    );
    harness.settle();
    let escape = |harness: &mut Harness<Packing>| {
        harness.send(InputEvent::Key(KeyInput {
            key: Key::Escape,
            text: None,
            modifiers: Modifiers::default(),
        }));
        harness.settle();
    };

    let open = tondo::Application::popups(&harness.runtime, crate::MAIN_WINDOW);
    assert_eq!(open.len(), 1, "下拉展开着");
    escape(&mut harness);
    assert!(!harness.runtime.app().dismissed, "只收了下拉");
    escape(&mut harness);
    assert!(harness.runtime.app().dismissed);
}

/// 上面一个输入框拿着焦点，下面 `lists` 处长得滚的。
struct Sheet {
    lists: usize,
}

impl App for Sheet {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let list = |index: usize| {
            let lines = (0..60).map(|line| text(format!("{index} 第 {line} 行")).into());
            scroll(crate::column(lines.collect())).height(100.0).into()
        };
        let mut content = vec![text_input("").autofocus().into()];
        content.extend((0..self.lists).map(list));
        column![dialog(Some(crate::column(content).into())).width(300.0)].into()
    }
}

#[test]
fn page_keys_the_focused_field_has_no_use_for_turn_the_only_thing_that_scrolls() {
    let top_of_the_list = |lists: usize, key: Key| {
        let mut harness = Harness::new(Sheet { lists }, 400, 400);
        harness.settle();
        let first = |harness: &Harness<Sheet>| {
            harness.runtime.bounds_of::<crate::Text>(crate::MAIN_WINDOW)[0].y
        };
        let before = first(&harness);
        harness.send(InputEvent::Key(KeyInput {
            key,
            text: None,
            modifiers: Modifiers::default(),
        }));
        harness.settle();
        first(&harness) - before
    };
    assert!(top_of_the_list(1, Key::PageDown) < -50, "框里只有它能滚");
    assert_eq!(top_of_the_list(2, Key::PageDown), 0, "说不准是哪一个");
}
