//! 输入框后面时有时无的确定按钮（[`crate::reveal`]）：改了以后跟着让开的边滑进来、弹一下，交了滑出去；收好了不在树里。
//! 每一帧照样核对两条不变量（见 [`super::harness`]）。

use std::sync::Arc;

use tondo::{Application, ImeInput, InputEvent, Key, KeyInput, Modifiers, Rect, Transfer};

use super::harness::Harness;
use crate::markdown::{Document, Mark, Marks};
use crate::{
    button, column, fill, marked_markdown, reveal, row, scroll, text_area, text_input, App, Button,
    Element, TextInput, WindowId, MAIN_WINDOW,
};

/// 改过没交时后面多一个「确定」。
struct Entry {
    draft: String,
    saved: String,
}

impl App for Entry {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let save = button("OK").on_press(|app: &mut Entry| app.saved = app.draft.clone());
        column![row(vec![
            text_input(self.draft.as_str())
                .width(fill())
                .on_change(|app: &mut Entry, text| app.draft = text)
                .into(),
            reveal((self.draft != self.saved).then(|| save.into()))
                .gap(6.0)
                .into(),
        ])
        .width(240.0)]
        .padding(12)
        .into()
    }
}

fn entry(draft: &str, saved: &str) -> Harness<Entry> {
    let app = Entry {
        draft: draft.into(),
        saved: saved.into(),
    };
    Harness::new(app, 300, 100)
}

fn field_width(harness: &Harness<Entry>) -> i32 {
    harness.runtime.bounds_of::<TextInput<Entry>>(MAIN_WINDOW)[0].width
}

fn buttons(harness: &Harness<Entry>) -> Vec<(tondo::Rect, f32)> {
    let runtime = &harness.runtime;
    runtime
        .bounds_of::<Button<Entry>>(MAIN_WINDOW)
        .into_iter()
        .zip(runtime.opacities_of::<Button<Entry>>(MAIN_WINDOW))
        .collect()
}

#[test]
fn the_button_slides_in_with_the_edge_bounces_and_the_field_gives_way() {
    let mut harness = entry("", "");
    harness.settle();
    assert!(buttons(&harness).is_empty(), "没改过：不在树里");
    let wide = field_width(&harness);
    assert_eq!(wide, 240);
    harness.change(|app| app.draft = "x".into());
    // 应用改了值以后那一帧排版时才知道，下一帧起动。每一帧：框多宽、按钮在哪、多浓。
    let mut frames = Vec::new();
    while harness.wants_frame() {
        harness.frame();
        if let [(button, shown)] = buttons(&harness)[..] {
            if field_width(&harness) < wide {
                frames.push((field_width(&harness), button.x, shown));
            }
        }
    }
    let [(button, shown)] = buttons(&harness)[..] else {
        panic!("出来了一个按钮");
    };
    let narrow = wide - button.width - 6;
    assert_eq!((field_width(&harness), shown), (narrow, 1.0));
    assert_eq!(button.right(), 12 + 240, "贴着这一排的尾巴");
    let (first_width, first_x, first_shown) = frames[0];
    assert!(
        first_width < wide && first_width > narrow && first_x > button.x,
        "框一点点让开，按钮跟着那道边从后面滑进来：{frames:?}"
    );
    assert!(first_shown > 0.0 && first_shown < 1.0, "淡入着：{frames:?}");
    let narrowest = frames.iter().map(|frame| frame.0).min().expect("动了几帧");
    let farthest = frames.iter().map(|frame| frame.1).min().expect("动了几帧");
    assert!(
        narrowest < narrow && narrow - narrowest <= (button.width + 6) / 5 && farthest < button.x,
        "冲过头一点再弹回：{frames:?}"
    );
}

#[test]
fn once_tucked_away_the_button_leaves_the_tree() {
    // 打开时就改过没交：直接开着，不从零撑开。
    let mut harness = entry("53318", "53317");
    harness.frame();
    let [(button, shown)] = buttons(&harness)[..] else {
        panic!("开着");
    };
    assert_eq!(shown, 1.0);
    assert_eq!(field_width(&harness), 240 - button.width - 6);
    harness.settle();
    // 交了：缩回去、淡掉，收好以后从树里拿掉（Tab、读屏软件不会落到它上面），框回到原来的宽。
    harness.click(f64::from(button.x) + 8.0, f64::from(button.y) + 8.0);
    harness.frames(2);
    let [(leaving, _)] = buttons(&harness)[..] else {
        panic!("正在收");
    };
    assert!(
        leaving.x > button.x && field_width(&harness) > 240 - button.width - 6,
        "平平地滑出去，框跟着长回来"
    );
    harness.settle();
    assert!(buttons(&harness).is_empty());
    assert_eq!(field_width(&harness), 240);
}

#[test]
fn with_reduced_motion_the_button_appears_at_once() {
    let mut harness = entry("", "");
    harness.runtime.system_settings(tondo::SystemSettings {
        reduced_motion: true,
        ..tondo::SystemSettings::default()
    });
    harness.settle();
    harness.change(|app| app.draft = "x".into());
    harness.frames(2);
    let [(button, shown)] = buttons(&harness)[..] else {
        panic!("出来了一个按钮");
    };
    assert_eq!(
        (field_width(&harness), shown),
        (240 - button.width - 6, 1.0)
    );
    assert!(!harness.wants_frame());
    tondo::set_reduced_motion(false);
}

/// 几千行都在一个代码块里、行行都有匹配：一帧只算露着的那几行（每处都从头数一遍行的话，这一条要跑好几分钟）。
#[test]
fn a_block_of_thousands_of_matches_marks_the_rows_in_sight() {
    const MARKED: tondo::Color = tondo::Color::hex(0x00ff00);
    const ROW: &str = "a needle\n\n";
    struct Searched {
        document: Arc<Document>,
        current: usize,
    }
    impl App for Searched {
        fn view(&self, _window: WindowId) -> Element<Self> {
            let mark = |row| {
                let start = row * ROW.len() + 2;
                Mark {
                    unit: 1,
                    range: start..start + 6,
                }
            };
            let marks = Marks {
                all: (0..4000).map(mark).collect(),
                current: Some(self.current),
                tint: |_, _| MARKED,
            };
            scroll(marked_markdown(self.document.clone(), marks)).into()
        }
    }
    let source = format!("top\n\n```\n{}```\n\nend", ROW.repeat(4000));
    let app = Searched {
        document: Arc::new(Document::parse(&source)),
        current: 0,
    };
    let mut harness = Harness::new(app, 300, 200);
    for current in [0, 2000, 3999] {
        harness.change(|app| app.current = current);
        harness.settle();
        let marked = harness.on_window(MARKED);
        let rows = (0..200).filter(|y| (0..300).any(|x| harness.pixel(x, *y) == marked));
        assert!(rows.count() > 40, "第 {current} 处和上下几处都垫着底");
    }
}

/// 打开时就停在远处的匹配、或者换到远处的匹配，外面的滚动区滚到看得见它；看得见时不动。
#[test]
fn a_marked_markdown_scrolls_to_its_current_match() {
    struct Found {
        document: Arc<Document>,
        current: usize,
    }
    impl App for Found {
        fn view(&self, _window: WindowId) -> Element<Self> {
            let marks = Marks {
                all: [1, 2, 80].map(|unit| Mark { unit, range: 0..1 }).into(),
                current: Some(self.current),
                tint: |palette, _| palette.selection,
            };
            scroll(column![
                button("top"),
                marked_markdown(self.document.clone(), marks)
            ])
            .into()
        }
    }
    let source: String = (0..100).map(|line| format!("line {line}\n\n")).collect();
    let app = Found {
        document: Arc::new(Document::parse(&source)),
        current: 2,
    };
    let mut harness = Harness::new(app, 300, 100);
    let top =
        |harness: &Harness<Found>| harness.runtime.bounds_of::<Button<Found>>(MAIN_WINDOW)[0].y;
    harness.settle();
    let far = top(&harness);
    assert!(far < -1000, "第 80 段远在下面：{far}");
    harness.change(|app| app.current = 0);
    harness.settle();
    let near = top(&harness);
    assert!(near > far + 1000, "换回开头的匹配：{near}");
    harness.change(|app| app.current = 1);
    harness.settle();
    assert_eq!(top(&harness), near, "下一处本来就看得见");
}

/// 一页里的多行框，下面还有一个按钮。
struct Page {
    words: String,
}

impl App for Page {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let words =
            text_area(self.words.as_str()).on_change(|page: &mut Page, words| page.words = words);
        scroll(column![words, button("send")]).into()
    }
}

/// 名单有几千行时框不再长高，在框里滚；窗口比框还矮时页面也跟着滚。贴、打字、挪光标以后光标都看得见，自己滚开了，
/// 输入法激活时不拉回来。
#[test]
fn a_text_area_stops_growing_and_keeps_its_caret_in_sight() {
    for height in [100, 600] {
        let page = Page {
            words: String::new(),
        };
        let mut harness = Harness::new(page, 400, height);
        harness.settle();
        harness.click(100.0, 30.0);
        harness.settle();
        let field =
            |harness: &Harness<Page>| harness.runtime.bounds_of::<TextInput<Page>>(MAIN_WINDOW)[0];
        let shown = |harness: &mut Harness<Page>| {
            harness.settle();
            let caret = harness.runtime.text_cursor(MAIN_WINDOW).expect("在打字");
            let window = Rect::new(0, 0, 400, height as i32);
            window.intersect(field(harness)).contains_rect(caret)
        };
        let key = |harness: &mut Harness<Page>, key, ctrl| {
            harness.send(InputEvent::Key(KeyInput {
                key,
                text: None,
                modifiers: Modifiers {
                    ctrl,
                    ..Modifiers::default()
                },
            }));
        };
        let lines: String = (1..=3000).map(|line| format!("{line}\n")).collect();
        harness.send(InputEvent::Pasted(Transfer::Text(lines)));
        assert!(shown(&mut harness), "贴完停在最后一行");
        assert!(field(&harness).height < 200, "{:?}", field(&harness));
        key(&mut harness, Key::Home, true);
        assert!(shown(&mut harness), "Ctrl+Home 回到开头");
        harness.wheel(100.0, 60.0, 20.0);
        assert!(!shown(&mut harness), "滚开了");
        harness.send(InputEvent::Ime(ImeInput::Preedit(None)));
        assert!(!shown(&mut harness), "没拼字就不拉回来");
        key(&mut harness, Key::Enter, false);
        assert!(shown(&mut harness), "打了字就回来");
    }
}

/// 翻页键一次挪一屏，留一行接得上；到头了停在头尾。
#[test]
fn page_keys_turn_a_text_area_by_what_it_shows() {
    let words: String = (1..=300).map(|line| format!("{line}\n")).collect();
    let mut harness = Harness::new(Page { words }, 400, 600);
    harness.settle();
    harness.click(100.0, 30.0);
    let press = |harness: &mut Harness<Page>, key, ctrl| {
        harness.send(InputEvent::Key(KeyInput {
            key,
            text: None,
            modifiers: Modifiers {
                ctrl,
                ..Modifiers::default()
            },
        }));
        harness.settle();
    };
    press(&mut harness, Key::Home, true);
    let top = harness.runtime.text_cursor(MAIN_WINDOW).expect("在打字");
    press(&mut harness, Key::PageDown, false);
    let lower = harness.runtime.text_cursor(MAIN_WINDOW).expect("在打字");
    assert!(lower.y > top.y, "露着的那一屏里往下走：{top:?} {lower:?}");
    harness.send(InputEvent::Pasted(Transfer::Text("*".to_owned())));
    let marked = |harness: &Harness<Page>| {
        let words = &harness.runtime.app().words;
        words.lines().position(|line| line.contains('*')).unwrap() + 1
    };
    assert_eq!(marked(&harness), 8, "露着 8 行，挪 7 行");
    press(&mut harness, Key::PageUp, false);
    press(&mut harness, Key::PageUp, false);
    harness.send(InputEvent::Pasted(Transfer::Text("*".to_owned())));
    assert_eq!(marked(&harness), 1);
}

/// 点在滚到一半的框里，光标落在指针底下的那一行，框不自己滚。
#[test]
fn clicking_in_a_scrolled_text_area_puts_the_caret_under_the_pointer() {
    let words: String = (1..=300).map(|line| format!("{line}\n")).collect();
    let mut harness = Harness::new(Page { words }, 400, 600);
    harness.settle();
    harness.wheel(100.0, 60.0, 5.0);
    harness.settle();
    let at = (100.0, 60.0);
    harness.click(at.0, at.1);
    harness.settle();
    let caret = harness.runtime.text_cursor(MAIN_WINDOW).expect("在打字");
    assert!(
        f64::from(caret.y) <= at.1 && at.1 <= f64::from(caret.bottom()),
        "{caret:?}"
    );
}
