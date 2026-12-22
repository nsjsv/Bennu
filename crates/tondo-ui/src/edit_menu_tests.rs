//! 能选的字、输入框自带的右键菜单：复制选中的、全选；输入框还能剪切、粘贴。按内容宽的一段字只有字那么宽。
//! 选好的字进主选区，输入框里中键粘贴它。

use tondo::{Application, InputEvent, Key, KeyInput, Modifiers, PointerButton, Popup, Transfer};

use super::harness::Harness;
use crate::{
    column, paragraph, text_input, App, Element, Length, TextBlock, TextInput, WindowId,
    MAIN_WINDOW,
};

struct Notes {
    value: String,
}

impl App for Notes {
    fn view(&self, _window: WindowId) -> Element<Self> {
        column![
            paragraph("hello world").width(Length::Hug),
            paragraph("hello world"),
            text_input(self.value.as_str()).on_change(|app: &mut Notes, text| app.value = text),
        ]
        .gap(20.0)
        .into()
    }
}

fn harness() -> Harness<Notes> {
    let mut harness = Harness::new(
        Notes {
            value: "abc def".into(),
        },
        400,
        300,
    );
    harness.settle();
    harness
}

fn press(harness: &mut Harness<Notes>, x: f64, y: f64, button: PointerButton) {
    harness.send(InputEvent::PointerPressed { x, y, button });
    harness.send(InputEvent::PointerReleased { x, y, button });
}

fn double_click(harness: &mut Harness<Notes>, x: f64, y: f64) {
    harness.point_at(None, x, y);
    press(harness, x, y, PointerButton::Primary);
    press(harness, x, y, PointerButton::Primary);
    harness.settle();
}

fn open_menu(harness: &mut Harness<Notes>, x: f64, y: f64) -> Popup {
    harness.point_at(None, x, y);
    press(harness, x, y, PointerButton::Secondary);
    harness.settle();
    let popups = harness.runtime.popups(MAIN_WINDOW);
    let [menu] = popups.as_slice() else {
        panic!("开着一块菜单：{popups:?}");
    };
    menu.clone()
}

/// 点菜单的第 `row` 行（行高 34），返回这一下要窗口做的事。
fn choose(harness: &mut Harness<Notes>, menu: &Popup, row: usize) -> tondo::WindowRequests {
    let (x, y) = (
        f64::from(menu.body.x) + 40.0,
        f64::from(menu.body.y) + 6.0 + 34.0 * (row as f64 + 0.5),
    );
    harness.point_at(Some(menu.id), x, y);
    let pressed = harness.request(InputEvent::PointerPressed {
        x,
        y,
        button: PointerButton::Primary,
    });
    let released = harness.request(InputEvent::PointerReleased {
        x,
        y,
        button: PointerButton::Primary,
    });
    harness.settle();
    let mut requests = released;
    requests.copy = requests.copy.or(pressed.copy);
    requests.paste = requests.paste.or(pressed.paste);
    requests
}

fn copied(requests: &tondo::WindowRequests) -> Option<&str> {
    match &requests.copy {
        Some(Transfer::Text(text)) => Some(text),
        _ => None,
    }
}

#[test]
fn the_read_only_text_menu_copies_the_selection_and_selects_all() {
    let mut harness = harness();
    let line = harness.runtime.bounds_of::<TextBlock>(MAIN_WINDOW)[0];
    let (x, y) = (f64::from(line.x) + 8.0, f64::from(line.y + line.height / 2));
    double_click(&mut harness, x, y);
    let menu = open_menu(&mut harness, x, y);
    assert_eq!(copied(&choose(&mut harness, &menu, 0)), Some("hello"));
    assert!(harness.runtime.popups(MAIN_WINDOW).is_empty(), "点了就收起");
    let menu = open_menu(&mut harness, x, y);
    choose(&mut harness, &menu, 1);
    let copy = harness.request(InputEvent::Key(KeyInput {
        key: Key::Other,
        text: Some("c".into()),
        modifiers: Modifiers {
            ctrl: true,
            ..Modifiers::default()
        },
    }));
    assert_eq!(copied(&copy), Some("hello world"), "全选了");
}

#[test]
fn the_input_menu_cuts_and_pastes() {
    let mut harness = harness();
    let input = harness.runtime.bounds_of::<TextInput<Notes>>(MAIN_WINDOW)[0];
    let (x, y) = (
        f64::from(input.x) + 16.0,
        f64::from(input.y + input.height / 2),
    );
    double_click(&mut harness, x, y);
    let menu = open_menu(&mut harness, x, y);
    assert_eq!(
        copied(&choose(&mut harness, &menu, 0)),
        Some("abc"),
        "剪切先复制"
    );
    assert_eq!(harness.runtime.app().value, " def");
    let menu = open_menu(&mut harness, x, y);
    let paste = choose(&mut harness, &menu, 2);
    assert!(paste.paste.is_some(), "粘贴要读剪贴板");
    harness.send(InputEvent::Pasted(Transfer::Text("xyz".into())));
    harness.settle();
    assert_eq!(harness.runtime.app().value, "xyz def");
}

#[test]
fn a_hugging_paragraph_is_only_as_wide_as_its_text() {
    let harness = harness();
    let blocks = harness.runtime.bounds_of::<TextBlock>(MAIN_WINDOW);
    assert!(blocks[0].width < 150, "按内容宽：{:?}", blocks[0]);
    assert_eq!(blocks[1].width, 400, "默认占满");
}

fn pointer(harness: &mut Harness<Notes>, event: InputEvent) -> tondo::WindowRequests {
    let requests = harness.request(event);
    harness.settle();
    requests
}

fn shift_key(harness: &mut Harness<Notes>, key: Key) -> tondo::WindowRequests {
    harness.request(InputEvent::Key(KeyInput {
        key,
        text: None,
        modifiers: Modifiers {
            shift: true,
            ..Modifiers::default()
        },
    }))
}

#[test]
fn finished_selections_go_to_the_primary_selection_and_the_middle_button_pastes_it() {
    let mut harness = harness();
    let line = harness.runtime.bounds_of::<TextBlock>(MAIN_WINDOW)[0];
    let (x, y) = (f64::from(line.x) + 1.0, f64::from(line.y + line.height / 2));
    harness.point_at(None, x, y);
    let button = PointerButton::Primary;
    let pressed = pointer(&mut harness, InputEvent::PointerPressed { x, y, button });
    let moved = pointer(&mut harness, InputEvent::PointerMoved { x: x + 40.0, y });
    assert_eq!(pressed.primary.or(moved.primary), None, "拖的半路不放");
    let released = pointer(
        &mut harness,
        InputEvent::PointerReleased {
            x: x + 40.0,
            y,
            button,
        },
    );
    let selected = released.primary.expect("松开时放进主选区");
    assert!(!selected.is_empty() && "hello world".starts_with(&selected));

    // 点在输入框里字的后面：光标先挪过去，再读主选区，读到的插在那里。
    let input = harness.runtime.bounds_of::<TextInput<Notes>>(MAIN_WINDOW)[0];
    let (x, y) = (
        f64::from(input.x + input.width) - 10.0,
        f64::from(input.y + input.height / 2),
    );
    harness.point_at(None, x, y);
    let button = PointerButton::Middle;
    let middle = pointer(&mut harness, InputEvent::PointerPressed { x, y, button });
    assert!(middle.paste_primary.is_some() && middle.paste.is_none());
    pointer(&mut harness, InputEvent::PointerReleased { x, y, button });
    harness.send(InputEvent::Pasted(Transfer::Text("XY".into())));
    harness.settle();
    assert_eq!(harness.runtime.app().value, "abc defXY");

    let first = shift_key(&mut harness, Key::Left);
    assert_eq!(first.primary.as_deref(), Some("Y"), "按键选的每下都放");
    assert_eq!(
        shift_key(&mut harness, Key::Left).primary.as_deref(),
        Some("XY")
    );
}

/// 输入框、能选的字拿着焦点时在窗口别处按一下，焦点交出去（再打字不进框里）；按在自己身上、按自己的右键菜单不交。
#[test]
fn pressing_elsewhere_takes_focus_away_from_text_but_not_its_own_menu() {
    let mut harness = harness();
    let input = harness.runtime.bounds_of::<TextInput<Notes>>(MAIN_WINDOW)[0];
    let (x, y) = (
        f64::from(input.x) + 16.0,
        f64::from(input.y + input.height / 2),
    );
    let focused = |harness: &Harness<Notes>| harness.runtime.text_cursor(MAIN_WINDOW).is_some();
    harness.point_at(None, x, y);
    press(&mut harness, x, y, PointerButton::Primary);
    harness.settle();
    assert!(focused(&harness));
    press(&mut harness, x + 20.0, y, PointerButton::Primary);
    assert!(focused(&harness), "按在自己身上不交");
    let menu = open_menu(&mut harness, x, y);
    choose(&mut harness, &menu, 3);
    assert!(focused(&harness), "点自己的右键菜单不交");
    // 窗口最下面的空白。
    harness.point_at(None, 200.0, 290.0);
    press(&mut harness, 200.0, 290.0, PointerButton::Primary);
    harness.settle();
    assert!(!focused(&harness), "按在别处交出去");
    harness.send(InputEvent::Key(KeyInput {
        key: Key::Other,
        text: Some("z".into()),
        modifiers: Modifiers::default(),
    }));
    assert_eq!(harness.runtime.app().value, "abc def", "再打字不进框里");

    // 能选的字：双击选上一个词，按在别处以后 Ctrl+C 不再复制它。
    let line = harness.runtime.bounds_of::<TextBlock>(MAIN_WINDOW)[0];
    let (x, y) = (f64::from(line.x) + 8.0, f64::from(line.y + line.height / 2));
    double_click(&mut harness, x, y);
    harness.point_at(None, 200.0, 290.0);
    press(&mut harness, 200.0, 290.0, PointerButton::Primary);
    harness.settle();
    let copy = harness.request(InputEvent::Key(KeyInput {
        key: Key::Other,
        text: Some("c".into()),
        modifiers: Modifiers {
            ctrl: true,
            ..Modifiers::default()
        },
    }));
    assert_eq!(copied(&copy), None, "焦点交出去了");
}

struct Long {
    value: String,
}

impl App for Long {
    fn view(&self, _window: WindowId) -> Element<Self> {
        crate::scroll(column![
            crate::text_area(self.value.as_str())
                .on_change(|app: &mut Long, text| app.value = text),
            crate::space(0, 1000),
        ])
        .into()
    }
}

/// 拖滚动条看一眼别处不算按在别处：回来接着打字。
#[test]
fn dragging_the_scroll_bar_keeps_the_focus_in_the_input() {
    let mut harness = Harness::new(
        Long {
            value: String::new(),
        },
        400,
        300,
    );
    harness.settle();
    let input = harness.runtime.bounds_of::<TextInput<Long>>(MAIN_WINDOW)[0];
    let (x, y) = (f64::from(input.x) + 16.0, f64::from(input.y) + 10.0);
    harness.point_at(None, x, y);
    harness.send(InputEvent::PointerPressed {
        x,
        y,
        button: PointerButton::Primary,
    });
    harness.send(InputEvent::PointerReleased {
        x,
        y,
        button: PointerButton::Primary,
    });
    let bar = (395.0, 150.0);
    harness.point_at(None, bar.0, bar.1);
    for event in [
        InputEvent::PointerPressed {
            x: bar.0,
            y: bar.1,
            button: PointerButton::Primary,
        },
        InputEvent::PointerReleased {
            x: bar.0,
            y: bar.1,
            button: PointerButton::Primary,
        },
    ] {
        harness.send(event);
        harness.settle();
    }
    harness.send(InputEvent::Key(KeyInput {
        key: Key::Other,
        text: Some("z".into()),
        modifiers: Modifiers::default(),
    }));
    assert_eq!(harness.runtime.app().value, "z");
}

/// 应用自己要读剪贴板（终端菜单里的「粘贴」）：按下的那一下交给平台去读，读到的交给应用，不交给拿着焦点的
/// 输入框。
#[test]
fn an_app_reads_the_clipboard_for_itself() {
    #[derive(Default)]
    struct Terminal {
        wants: bool,
        typed: String,
        pasted: Vec<Option<String>>,
    }
    impl App for Terminal {
        fn view(&self, _window: WindowId) -> Element<Self> {
            column![
                crate::button("粘贴").on_press(|app: &mut Terminal| app.wants = true),
                text_input(self.typed.as_str())
                    .focused(true)
                    .on_change(|app: &mut Terminal, typed| app.typed = typed),
            ]
            .into()
        }

        fn clipboard_read(&mut self, _window: WindowId) -> Option<crate::ClipboardRead> {
            std::mem::take(&mut self.wants).then_some(crate::ClipboardRead::Clipboard)
        }

        fn pasted(&mut self, _window: WindowId, text: Option<String>) {
            self.pasted.push(text);
        }
    }
    let mut harness = Harness::new(Terminal::default(), 300, 200);
    harness.settle();
    let button = harness
        .runtime
        .bounds_of::<crate::Button<Terminal>>(MAIN_WINDOW)[0];
    let (x, y) = (
        f64::from(button.x + button.width / 2),
        f64::from(button.y + button.height / 2),
    );
    harness.send(InputEvent::PointerMoved { x, y });
    harness.send(InputEvent::PointerPressed {
        x,
        y,
        button: PointerButton::Primary,
    });
    let requests = harness.request(InputEvent::PointerReleased {
        x,
        y,
        button: PointerButton::Primary,
    });
    assert!(
        requests.paste.is_some_and(|kinds| kinds.text),
        "交给平台去读"
    );
    harness.send(InputEvent::Pasted(Transfer::Text("ls -l".to_owned())));
    harness.settle();
    let app = harness.runtime.app();
    assert_eq!(app.pasted, vec![Some("ls -l".to_owned())]);
    assert!(app.typed.is_empty(), "拿着焦点的输入框没收到");
}

/// 应用按格式名读剪贴板（文件管理器粘贴文件）：交给平台读，回来的格式名和字节原样交给应用。
#[test]
fn an_app_reads_clipboard_formats_by_name() {
    const WANTED: &[&str] = &["x-files", "image/png"];
    type Read = Result<Option<(String, Vec<u8>)>, String>;
    #[derive(Default)]
    struct Files {
        wants: bool,
        read: Vec<Read>,
    }
    impl App for Files {
        fn view(&self, _window: WindowId) -> Element<Self> {
            crate::button("粘贴")
                .on_press(|app: &mut Files| app.wants = true)
                .into()
        }

        fn clipboard_read(&mut self, _window: WindowId) -> Option<crate::ClipboardRead> {
            std::mem::take(&mut self.wants).then_some(crate::ClipboardRead::Format(WANTED))
        }

        fn pasted_format(&mut self, _window: WindowId, read: Read) {
            self.read.push(read);
        }
    }
    let mut harness = Harness::new(Files::default(), 300, 200);
    harness.settle();
    let button = harness
        .runtime
        .bounds_of::<crate::Button<Files>>(MAIN_WINDOW)[0];
    let (x, y) = (
        f64::from(button.x + button.width / 2),
        f64::from(button.y + button.height / 2),
    );
    harness.send(InputEvent::PointerMoved { x, y });
    harness.send(InputEvent::PointerPressed {
        x,
        y,
        button: PointerButton::Primary,
    });
    let requests = harness.request(InputEvent::PointerReleased {
        x,
        y,
        button: PointerButton::Primary,
    });
    assert_eq!(requests.paste_format, Some(WANTED));
    let read: Read = Ok(Some(("image/png".to_owned(), vec![1, 2])));
    harness.send(InputEvent::ClipboardFormat(read.clone()));
    harness.settle();
    assert_eq!(harness.runtime.app().read, vec![read]);
}
