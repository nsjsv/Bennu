//! 多行文字和选字：拖着选、双击选词、三击选一行、Ctrl+A；多行输入框换行、上下挪、选中后打字换掉；
//! 一行字分段上色。每一帧照样核对两条不变量（见 [`super::harness`]）。

use std::time::Duration;

use tondo::{
    Application, InputEvent, Key, KeyInput, Modifiers, PointerButton, Size, Transfer, TransferKinds,
};

use super::harness::Harness;
use crate::{
    column, folded_input, paragraph, text_area, text_input, App, Element, Length, TextBlock,
    TextInput, WindowId, MAIN_WINDOW,
};

const WIDTH: u32 = 360;
const HEIGHT: u32 = 260;
const TEXT: &str = "Tondo draws every pixel itself.\nSecond line here";

#[derive(Default)]
struct Notes {
    note: String,
    title: String,
}

impl App for Notes {
    fn view(&self, _window: WindowId) -> Element<Self> {
        column![
            paragraph(TEXT),
            text_input(self.title.as_str()).on_change(|app: &mut Notes, text| app.title = text),
            text_area(self.note.as_str()).on_change(|app: &mut Notes, text| app.note = text),
        ]
        .gap(10.0)
        .padding(12)
        .into()
    }
}

fn press(harness: &mut Harness<Notes>, x: f64, y: f64) {
    harness.send(InputEvent::PointerMoved { x, y });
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
}

fn key(harness: &mut Harness<Notes>, key: Key, shift: bool) {
    let modifiers = Modifiers {
        shift,
        ..Modifiers::default()
    };
    harness.send(InputEvent::Key(KeyInput {
        key,
        text: None,
        modifiers,
    }));
}

fn typed(harness: &mut Harness<Notes>, text: &str) {
    harness.send(InputEvent::Key(KeyInput {
        key: Key::Other,
        text: Some(text.into()),
        modifiers: Modifiers::default(),
    }));
}

/// 段落控件里选中的字。
fn paragraph_selection(harness: &Harness<Notes>) -> String {
    let tree = &harness.tree();
    let id = tree.collect(|widget| widget.as_any().is::<TextBlock>())[0];
    let block = tree
        .widget(id)
        .as_any()
        .downcast_ref::<TextBlock>()
        .expect("段落");
    block.selected_text().to_owned()
}

#[test]
fn a_paragraph_selects_by_dragging_and_by_double_and_triple_clicks() {
    let mut harness = Harness::new(Notes::default(), WIDTH, HEIGHT);
    harness.settle();
    let block = harness.runtime.bounds_of::<TextBlock>(MAIN_WINDOW)[0];
    let (left, top) = (f64::from(block.x), f64::from(block.y) + 8.0);
    // 从第一个字拖到第五个字后面附近。
    harness.send(InputEvent::PointerMoved {
        x: left + 1.0,
        y: top,
    });
    harness.send(InputEvent::PointerPressed {
        x: left + 1.0,
        y: top,
        button: PointerButton::Primary,
    });
    harness.frames(2);
    harness.send(InputEvent::PointerMoved {
        x: left + 40.0,
        y: top,
    });
    harness.send(InputEvent::PointerReleased {
        x: left + 40.0,
        y: top,
        button: PointerButton::Primary,
    });
    harness.settle();
    assert!(
        paragraph_selection(&harness).starts_with("Ton"),
        "{:?}",
        paragraph_selection(&harness)
    );
    // 双击选词，三击选一行。
    harness.now += Duration::from_secs(1);
    press(&mut harness, left + 60.0, top);
    press(&mut harness, left + 60.0, top);
    harness.settle();
    assert_eq!(paragraph_selection(&harness), "draws");
    press(&mut harness, left + 60.0, top);
    harness.settle();
    assert_eq!(
        paragraph_selection(&harness),
        "Tondo draws every pixel itself."
    );
    harness.send(InputEvent::Key(KeyInput {
        key: Key::Other,
        text: Some("a".into()),
        modifiers: Modifiers {
            ctrl: true,
            ..Modifiers::default()
        },
    }));
    harness.settle();
    assert_eq!(paragraph_selection(&harness), TEXT);
}

#[test]
fn a_text_area_breaks_lines_moves_vertically_and_replaces_selections() {
    let mut harness = Harness::new(Notes::default(), WIDTH, HEIGHT);
    harness.settle();
    let area = harness.runtime.bounds_of::<TextInput<Notes>>(MAIN_WINDOW)[1];
    press(&mut harness, f64::from(area.x + 20), f64::from(area.y + 20));
    harness.settle();
    for text in ["one", "\n", "two", "\n", "three"] {
        if text == "\n" {
            key(&mut harness, Key::Enter, false);
        } else {
            typed(&mut harness, text);
        }
        harness.frame();
    }
    assert_eq!(harness.runtime.app().note, "one\ntwo\nthree");
    let grown = harness.runtime.bounds_of::<TextInput<Notes>>(MAIN_WINDOW)[1];
    assert!(grown.height >= area.height, "至少三行高，内容多了跟着长");
    // 光标在 three 末尾：往上一行停在 two 末尾附近，按住 Shift 再往上选到 one 那一行。
    key(&mut harness, Key::Up, false);
    typed(&mut harness, "!");
    harness.frame();
    assert_eq!(harness.runtime.app().note, "one\ntwo!\nthree");
    key(&mut harness, Key::Up, true);
    typed(&mut harness, "X");
    harness.settle();
    assert_eq!(
        harness.runtime.app().note,
        "oneX\nthree",
        "选中的一段被打的字换掉"
    );
    key(&mut harness, Key::Home, false);
    typed(&mut harness, ">");
    harness.settle();
    assert_eq!(harness.runtime.app().note, ">oneX\nthree");
}

#[test]
fn a_single_line_input_selects_by_dragging_and_double_click() {
    let mut harness = Harness::new(
        Notes {
            title: "hello world".into(),
            ..Notes::default()
        },
        WIDTH,
        HEIGHT,
    );
    harness.settle();
    let input = harness.runtime.bounds_of::<TextInput<Notes>>(MAIN_WINDOW)[0];
    let y = f64::from(input.y + input.height / 2);
    press(&mut harness, f64::from(input.x + 70), y);
    press(&mut harness, f64::from(input.x + 70), y);
    harness.settle();
    typed(&mut harness, "there");
    harness.settle();
    assert_eq!(harness.runtime.app().title, "hello there");
}

/// 打字、删字以后到下一帧之前，输入法问光标在哪都答得上，位置跟着字走：答「没有」平台就当没有输入框、关了
/// 输入法，输入法关的时候替按住的键补一个松开，长按删除只删一个字（2026-12-15 在 niri + fcitx5 上抓到的）。
#[test]
fn the_input_method_finds_the_caret_after_every_key_before_any_frame() {
    let mut harness = Harness::new(Notes::default(), WIDTH, HEIGHT);
    harness.settle();
    let input = harness.runtime.bounds_of::<TextInput<Notes>>(MAIN_WINDOW)[0];
    press(
        &mut harness,
        f64::from(input.x + 20),
        f64::from(input.y + input.height / 2),
    );
    harness.settle();
    let caret = |harness: &Harness<Notes>| {
        harness
            .runtime
            .text_cursor(MAIN_WINDOW)
            .expect("有焦点的输入框一直有光标")
    };
    let mut last = caret(&harness);
    for _ in 0..3 {
        typed(&mut harness, "w");
        let now = caret(&harness);
        assert!(now.x > last.x, "打了字光标往右：{last:?} → {now:?}");
        last = now;
    }
    for _ in 0..3 {
        key(&mut harness, Key::Backspace, false);
        let now = caret(&harness);
        assert!(now.x < last.x, "删了字光标往左：{last:?} → {now:?}");
        last = now;
    }
    harness.settle();
    assert_eq!(harness.runtime.app().title, "");
}

/// 双击以后不松手接着拖：按词扩，按下时那个词一直选着；往前拖时它的末尾不动。按着 Shift 单击：从原来选中的
/// 那头扩到点的地方。段落和输入框一样。
#[test]
fn a_double_click_drag_grows_by_words_and_shift_click_extends() {
    let mut harness = Harness::new(Notes::default(), WIDTH, HEIGHT);
    harness.settle();
    let block = harness.runtime.bounds_of::<TextBlock>(MAIN_WINDOW)[0];
    let (left, top) = (f64::from(block.x), f64::from(block.y) + 8.0);
    // 在「draws」上双击，第二下不松手往右拖到「pixel」里。
    press(&mut harness, left + 60.0, top);
    harness.send(InputEvent::PointerPressed {
        x: left + 60.0,
        y: top,
        button: PointerButton::Primary,
    });
    harness.frames(2);
    harness.send(InputEvent::PointerMoved {
        x: left + 140.0,
        y: top,
    });
    harness.frames(2);
    assert_eq!(paragraph_selection(&harness), "draws every pixel");
    // 往回拖过按下的那个词：从「Tondo」的开头到「draws」的末尾。
    harness.send(InputEvent::PointerMoved {
        x: left + 2.0,
        y: top,
    });
    harness.send(InputEvent::PointerReleased {
        x: left + 2.0,
        y: top,
        button: PointerButton::Primary,
    });
    harness.settle();
    assert_eq!(paragraph_selection(&harness), "Tondo draws");
    // 输入框：光标放在开头，按着 Shift 点在中间，选中前半截。
    harness.now += Duration::from_secs(1);
    let input = harness.runtime.bounds_of::<TextInput<Notes>>(MAIN_WINDOW)[0];
    let y = f64::from(input.y + input.height / 2);
    press(&mut harness, f64::from(input.x + 12), y);
    harness.settle();
    typed(&mut harness, "hello world");
    key(&mut harness, Key::Home, false);
    harness.settle();
    harness.send(InputEvent::Modifiers(Modifiers {
        shift: true,
        ..Modifiers::default()
    }));
    harness.now += Duration::from_secs(1);
    press(&mut harness, f64::from(input.x + 70), y);
    harness.send(InputEvent::Modifiers(Modifiers::default()));
    harness.settle();
    typed(&mut harness, "X");
    harness.settle();
    let title = harness.runtime.app().title.clone();
    assert!(
        title.starts_with('X')
            && "hello world".ends_with(&title[1..])
            && title.len() < "Xhello world".len(),
        "从开头到点的地方被换掉：{title:?}"
    );
}

/// 输入框里 Ctrl+Z 撤销、Ctrl+Shift+Z 重做，改回去的交给应用；多行的 Ctrl+End 到全文末尾（不是这一行的末尾）。
#[test]
fn undo_in_an_input_reaches_the_app_and_ctrl_end_goes_to_the_very_end() {
    let mut harness = Harness::new(Notes::default(), WIDTH, HEIGHT);
    harness.settle();
    let area = harness.runtime.bounds_of::<TextInput<Notes>>(MAIN_WINDOW)[1];
    press(&mut harness, f64::from(area.x + 20), f64::from(area.y + 20));
    harness.settle();
    typed(&mut harness, "one");
    key(&mut harness, Key::Enter, false);
    typed(&mut harness, "two");
    harness.settle();
    let ctrl = |shift| Modifiers {
        ctrl: true,
        shift,
        ..Modifiers::default()
    };
    harness.send(InputEvent::Key(KeyInput {
        key: Key::Other,
        text: Some("z".into()),
        modifiers: ctrl(false),
    }));
    harness.settle();
    assert_eq!(harness.runtime.app().note, "one\n");
    harness.send(InputEvent::Key(KeyInput {
        key: Key::Other,
        text: Some("Z".into()),
        modifiers: ctrl(true),
    }));
    harness.settle();
    assert_eq!(harness.runtime.app().note, "one\ntwo");
    key(&mut harness, Key::Up, false);
    harness.send(InputEvent::Key(KeyInput {
        key: Key::End,
        text: None,
        modifiers: ctrl(false),
    }));
    typed(&mut harness, "!");
    harness.settle();
    assert_eq!(harness.runtime.app().note, "one\ntwo!");
}

fn control(harness: &mut Harness<Notes>, letter: &str) -> tondo::WindowRequests {
    let modifiers = Modifiers {
        ctrl: true,
        ..Modifiers::default()
    };
    harness.request(InputEvent::Key(KeyInput {
        key: Key::Other,
        text: Some(letter.into()),
        modifiers,
    }))
}

#[test]
fn copy_cut_and_paste_go_through_the_clipboard() {
    let mut harness = Harness::new(
        Notes {
            title: "hello world".into(),
            ..Notes::default()
        },
        WIDTH,
        HEIGHT,
    );
    harness.settle();
    let input = harness.runtime.bounds_of::<TextInput<Notes>>(MAIN_WINDOW)[0];
    let y = f64::from(input.y + input.height / 2);
    press(&mut harness, f64::from(input.x + 70), y);
    press(&mut harness, f64::from(input.x + 70), y);
    harness.settle();
    assert_eq!(
        control(&mut harness, "c").copy,
        Some(Transfer::Text("world".into()))
    );
    assert_eq!(
        control(&mut harness, "x").copy,
        Some(Transfer::Text("world".into()))
    );
    harness.settle();
    assert_eq!(harness.runtime.app().title, "hello ");
    // 输入框要文字（复制的文件按路径），不要图片。
    let wanted = control(&mut harness, "v").paste.expect("要粘贴");
    assert!(wanted.text && !wanted.image);
    harness.send(InputEvent::Pasted(Transfer::Text("big\nworld".into())));
    harness.settle();
    assert_eq!(
        harness.runtime.app().title,
        "hello big world",
        "单行里换行换成空格"
    );
    // 段落里全选、复制。
    let block = harness.runtime.bounds_of::<TextBlock>(MAIN_WINDOW)[0];
    press(&mut harness, f64::from(block.x + 4), f64::from(block.y + 8));
    control(&mut harness, "a");
    assert_eq!(
        control(&mut harness, "c").copy,
        Some(Transfer::Text(TEXT.into()))
    );
}

/// 剪贴板里是整个日志文件：地址栏、搜索框里只收开头一截，不然之后每打一个字都要卡几秒；多行的框照收。
#[test]
fn a_huge_paste_into_one_line_is_cut_and_into_many_lines_is_not() {
    let mut harness = Harness::new(Notes::default(), WIDTH, HEIGHT);
    harness.settle();
    let log = "one log line\n".repeat(3_000);
    for input in harness.runtime.bounds_of::<TextInput<Notes>>(MAIN_WINDOW) {
        press(
            &mut harness,
            f64::from(input.x + 70),
            f64::from(input.y + 20),
        );
        harness.send(InputEvent::Pasted(Transfer::Text(log.clone())));
        harness.settle();
    }
    let Notes { title, note } = harness.runtime.app();
    assert_eq!(title.chars().count(), 32_767);
    assert!(title.starts_with("one log line one log line "));
    assert_eq!(*note, log);
}

#[test]
fn text_dragged_in_drops_where_the_pointer_is() {
    let mut harness = Harness::new(
        Notes {
            title: "ab".into(),
            ..Notes::default()
        },
        WIDTH,
        HEIGHT,
    );
    harness.settle();
    let block = harness.runtime.bounds_of::<TextBlock>(MAIN_WINDOW)[0];
    let offered = TransferKinds {
        text: true,
        ..TransferKinds::default()
    };
    let over_block = harness.request(InputEvent::DragEntered {
        x: f64::from(block.x + 10),
        y: f64::from(block.y + 8),
        offered,
        origin: tondo::DragOrigin::OtherApp,
    });
    assert!(over_block.accept_drop.is_none(), "段落不收拖进来的字");
    let input = harness.runtime.bounds_of::<TextInput<Notes>>(MAIN_WINDOW)[0];
    let (x, y) = (
        f64::from(input.right() - 5),
        f64::from(input.y + input.height / 2),
    );
    let wanted = harness.request(InputEvent::DragMoved { x, y }).accept_drop;
    assert!(wanted.is_some_and(|wanted| wanted.text && !wanted.image));
    harness.send(InputEvent::Dropped {
        x,
        y,
        transfer: Ok(Transfer::Text("c".into())),
        origin: tondo::DragOrigin::OtherApp,
    });
    harness.settle();
    assert_eq!(harness.runtime.app().title, "abc", "放在最右边：接在后面");
}

struct Shelf {
    picked: usize,
}

impl App for Shelf {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let rows = (0..3).map(|index| {
            crate::item(crate::text(format!("文件 {index}")).width(crate::fill()))
                .on_press(move |app: &mut Shelf| app.picked = index)
                .drag(move |_: &mut Shelf| {
                    Transfer::Files(vec![format!("file:///tmp/{index}.txt")].into())
                })
                .into()
        });
        column(rows.collect()).padding(10).into()
    }
}

#[test]
fn an_item_that_can_be_dragged_is_clicked_on_release_and_dragged_once_the_pointer_moves_away() {
    let mut harness = Harness::new(Shelf { picked: 0 }, WIDTH, HEIGHT);
    harness.settle();
    let row = harness.runtime.bounds_of::<crate::Item<Shelf>>(MAIN_WINDOW)[1];
    let (x, y) = (f64::from(row.x + 20), f64::from(row.y + row.height / 2));
    harness.send(InputEvent::PointerMoved { x, y });
    let button = PointerButton::Primary;
    harness.send(InputEvent::PointerPressed { x, y, button });
    assert_eq!(harness.runtime.app().picked, 0, "还不知道是点还是拖");
    harness.send(InputEvent::PointerReleased { x, y, button });
    assert_eq!(harness.runtime.app().picked, 1, "没挪开就松手是点");
    harness.change(|app| app.picked = 0);
    harness.send(InputEvent::PointerPressed { x, y, button });
    assert!(
        harness
            .request(InputEvent::PointerMoved { x: x + 2.0, y })
            .drag
            .is_none(),
        "手抖不算"
    );
    let dragged = harness
        .request(InputEvent::PointerMoved { x: x + 30.0, y })
        .drag
        .expect("拖出去了");
    assert_eq!(harness.runtime.app().picked, 0, "拖走的不算点");
    assert_eq!(
        dragged.transfer,
        Transfer::Files(vec!["file:///tmp/1.txt".into()].into())
    );
    // 跟着指针走的图：那一行放在带影子的卡片上，拖起来的那一点对着指针，字在卡片上。
    let image = dragged.image.expect("有图");
    let canvas = &image.canvas;
    let margin = (canvas.height() as i32 - row.height) / 2;
    assert!(margin > 0);
    assert_eq!(canvas.width() as i32, row.width.min(320) + 2 * margin);
    assert_eq!(image.grip, (margin + 50, margin + row.height / 2));
    let alpha = |px: i32, py: i32| {
        canvas.pixels()[(py as usize * canvas.width() as usize + px as usize) * 4 + 3]
    };
    assert_eq!(alpha(image.grip.0, image.grip.1), 255);
    assert!(alpha(0, 0) < 8, "四角只有一点影子");
    // 右边没有字的地方是卡片底色，左边写着「文件 1」。
    let middle = margin + row.height / 2;
    let background = canvas.region(tondo::Rect::new(
        margin + row.width.min(320) - 12,
        middle,
        1,
        1,
    ));
    let text = canvas.region(tondo::Rect::new(margin, middle - 8, 80, 16));
    assert!(
        text.chunks(4).any(|pixel| pixel != background.as_slice()),
        "卡片上画着那一行的字"
    );
    // 拖出去以后指针归拖放管：再挪不会再拖一次，也不再是按住的。
    assert!(harness
        .request(InputEvent::PointerMoved { x: x + 60.0, y })
        .drag
        .is_none());
    harness.settle();
}

/// 一行分两段的字：按任意键换后一段的颜色。
struct Marked {
    accent: bool,
}

impl App for Marked {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let tone = if self.accent {
            crate::Tone::Accent
        } else {
            crate::Tone::Text
        };
        crate::rich_text([
            crate::span("Hello "),
            crate::span("world")
                .tone(tone)
                .weight(tondo::FontWeight::Bold),
        ])
        .into()
    }

    fn shortcut(&mut self, _window: WindowId, _key: &KeyInput) -> bool {
        self.accent = !self.accent;
        true
    }
}

#[test]
fn a_span_changes_its_own_color_only_and_only_repaints_the_line() {
    let (width, height) = (200, 40);
    let mut harness = Harness::new(Marked { accent: false }, width, height);
    harness.settle();
    let snapshot = |harness: &Harness<Marked>| {
        (0..height as i32)
            .flat_map(|y| (0..width as i32).map(move |x| (x, y)))
            .map(|(x, y)| harness.pixel(x, y))
            .collect::<Vec<_>>()
    };
    let before = snapshot(&harness);
    harness.send(InputEvent::Key(KeyInput {
        key: Key::Other,
        text: Some("a".into()),
        modifiers: Modifiers::default(),
    }));
    harness.frame();
    let line = harness.bounds_at(2.0, 8.0);
    assert!(
        harness
            .repainted()
            .rects()
            .iter()
            .all(|rect| line.contains_rect(*rect)),
        "只换颜色：只重画这一行"
    );
    harness.settle();
    let after = snapshot(&harness);
    let changed: Vec<i32> = (0..before.len())
        .filter(|&at| before[at] != after[at])
        .map(|at| at as i32 % width as i32)
        .collect();
    let first = *changed.iter().min().expect("后一段换了颜色");
    assert!(first > 20, "前一段「Hello」没变，变的从第 {first} 列起");
}

/// 能选的段落里双击选词：选中底色从按下的地方往两边展开，几帧以后两头停在词的两头；再三击选一行，两头从词滑到行。
#[test]
fn a_paragraph_selection_spreads_from_the_press_and_its_ends_slide() {
    let mut harness = Harness::new(Notes::default(), WIDTH, HEIGHT);
    harness.settle();
    let block = harness.runtime.bounds_of::<TextBlock>(MAIN_WINDOW)[0];
    let (left, top) = (f64::from(block.x), f64::from(block.y) + 8.0);
    let edges = |harness: &Harness<Notes>| {
        let tree = harness.tree();
        let id = tree.collect(|widget| widget.as_any().is::<TextBlock>())[0];
        tree.widget(id)
            .as_any()
            .downcast_ref::<TextBlock>()
            .expect("段落")
            .selection_edges()
    };
    press(&mut harness, left + 60.0, top);
    press(&mut harness, left + 60.0, top);
    harness.frames(1);
    let [(start, start_target), (end, end_target)] = edges(&harness).expect("选上了");
    let pressed = 60.0 - 0.5;
    assert!(
        start > start_target && end < end_target,
        "还在展开：{start}→{start_target}，{end}→{end_target}"
    );
    assert!(
        start <= pressed + 1.0 && end >= pressed - 1.0,
        "从按下的地方出发"
    );
    harness.settle();
    let [(start, start_target), (end, end_target)] = edges(&harness).expect("选上了");
    assert_eq!((start, end), (start_target, end_target), "停在词的两头");
    press(&mut harness, left + 60.0, top);
    harness.frames(1);
    let [(start, start_target), _] = edges(&harness).expect("选上了");
    assert!(
        start > start_target,
        "开头那道边往行首滑：{start}→{start_target}"
    );
    harness.settle();
}

/// 居中的一段：每行在段落的宽度里居中，折行以后的短行也居中；还能照常拖着选。
struct Centered;

impl App for Centered {
    fn view(&self, _window: WindowId) -> Element<Self> {
        column![paragraph("Hi\nA much longer second line").align(crate::Align::Center)]
            .padding(12)
            .into()
    }
}

/// 第 `row` 行像素里和底色不一样的最左、最右一列。
fn ink_columns<A: App>(harness: &Harness<A>, rows: std::ops::Range<i32>) -> Option<(i32, i32)> {
    let background = harness.pixel(1, 1);
    let mut ink = None::<(i32, i32)>;
    for y in rows {
        for x in 0..WIDTH as i32 {
            if harness.pixel(x, y) != background {
                ink = Some(ink.map_or((x, x), |(left, right)| (left.min(x), right.max(x))));
            }
        }
    }
    ink
}

#[test]
fn a_centered_paragraph_centers_each_line_in_its_width() {
    let mut harness = Harness::new(Centered, WIDTH, HEIGHT);
    harness.settle();
    let block = harness.runtime.bounds_of::<TextBlock>(MAIN_WINDOW)[0];
    let line = block.height / 2;
    let middle = block.x + block.width / 2;
    let (left, right) = ink_columns(&harness, block.y..block.y + line).expect("第一行有字");
    assert!(
        ((left + right) / 2 - middle).abs() <= 2,
        "短的一行在中间：{left}..{right}，中线 {middle}"
    );
    let (left, right) = ink_columns(&harness, block.y + line..block.bottom()).expect("第二行有字");
    assert!(((left + right) / 2 - middle).abs() <= 2, "长的一行也在中间");
}

/// 从右往左写的字放进按内容宽的框里：框贴着字，字不靠到外面那块地方的右边去。
struct Hebrew;

impl App for Hebrew {
    fn view(&self, _window: WindowId) -> Element<Self> {
        column![
            paragraph("שלום").width(Length::Hug),
            folded_input("שלום", 200.0).focused(true),
        ]
        .gap(10.0)
        .padding(12)
        .into()
    }
}

#[test]
fn text_written_from_right_to_left_stays_inside_a_box_as_wide_as_it() {
    let mut harness = Harness::new(Hebrew, WIDTH, HEIGHT);
    harness.settle();
    let block = harness.runtime.bounds_of::<TextBlock>(MAIN_WINDOW)[0];
    assert!(block.width < 100, "只有字那么宽：{block:?}");
    let (left, right) = ink_columns(&harness, block.y..block.bottom()).expect("有字");
    assert!(left >= block.x && right < block.right(), "{left}..{right}");
    let input = harness.runtime.bounds_of::<TextInput<Hebrew>>(MAIN_WINDOW)[0];
    let rows = input.y..input.bottom();
    let (left, right) = ink_columns(&harness, rows).expect("有框有字");
    assert!(
        left >= input.x - 4 && right < input.right() + 4,
        "{left}..{right}"
    );
    harness.send(InputEvent::PointerPressed {
        x: f64::from(input.right()) - 5.0,
        y: f64::from(input.y + input.height / 2),
        button: PointerButton::Primary,
    });
    harness.settle();
    let caret = harness.runtime.text_cursor(MAIN_WINDOW);
    let caret = caret.expect("点进去了");
    assert!(caret.x >= input.x + block.width, "开头在右边：{caret:?}");
}

/// 一段普通的、一段居中的、一段按内容宽的，中文、英文、从右往左写的都有。
struct Wrapping;

impl App for Wrapping {
    fn view(&self, _window: WindowId) -> Element<Self> {
        const WORDS: &str = "a line long enough to wrap 一段折成好几行的中文 שלום עולם and a tail";
        column![
            paragraph(WORDS),
            paragraph(WORDS).align(crate::Align::Center),
            paragraph(WORDS).width(Length::Hug),
        ]
        .gap(10.0)
        .padding(12)
        .into()
    }
}

/// 换了窗口的宽，段落接着用排好的字形重新折行：画出来和一开始就开成这么宽的一样。
#[test]
fn paragraphs_in_a_resized_window_look_as_if_it_had_opened_that_wide() {
    let mut resized = Harness::new(Wrapping, 500, HEIGHT);
    resized.settle();
    for width in [180, 620, 260, 500] {
        let size = Size {
            width,
            height: HEIGHT,
        };
        resized.runtime.configure(MAIN_WINDOW, size, 1.0);
        resized.resize(width, HEIGHT);
        resized.settle();
        let mut opened = Harness::new(Wrapping, width, HEIGHT);
        opened.settle();
        for y in 0..HEIGHT as i32 {
            for x in 0..width as i32 {
                assert_eq!(
                    resized.pixel(x, y),
                    opened.pixel(x, y),
                    "宽 {width}：({x}, {y})"
                );
            }
        }
    }
}

/// 两个开头一样、结尾不一样的长名字放进窄格子：末尾省略的两行画出来一样（结尾都省掉了），中间省略的两行结尾
/// 照样看得出不一样，也都不画出格子。
struct Names {
    middle: bool,
}

const NAME_WIDTH: f32 = 140.0;
const LONG_HEAD: &str = "holiday-photos-from-the-long-summer-trip-";

impl App for Names {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let name = |tail: &str| {
            let line = crate::text(format!("{LONG_HEAD}{tail}"));
            let line = match self.middle {
                true => line.elide_middle(),
                false => line,
            };
            crate::container(line).width(NAME_WIDTH)
        };
        column![name("first.png"), name("other.jpg")]
            .gap(8.0)
            .padding(12)
            .into()
    }
}

fn name_rows(harness: &Harness<Names>) -> Vec<Vec<[u8; 4]>> {
    harness
        .runtime
        .bounds_of::<crate::Text>(MAIN_WINDOW)
        .iter()
        .map(|bounds| {
            (bounds.y..bounds.bottom())
                .flat_map(|y| (bounds.x..bounds.x + bounds.width).map(move |x| (x, y)))
                .map(|(x, y)| harness.pixel(x, y))
                .collect()
        })
        .collect()
}

#[test]
fn a_middle_elided_name_keeps_its_ending_in_view() {
    let mut harness = Harness::new(Names { middle: false }, WIDTH, HEIGHT);
    harness.settle();
    let rows = name_rows(&harness);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0], rows[1], "末尾省略：结尾不一样也看不出来");

    let mut harness = Harness::new(Names { middle: true }, WIDTH, HEIGHT);
    harness.settle();
    let rows = name_rows(&harness);
    assert_ne!(rows[0], rows[1], "中间省略：结尾看得见");
    let background = harness.pixel(1, 1);
    let right = 12 + NAME_WIDTH as i32;
    for y in 0..HEIGHT as i32 {
        for x in right + 1..WIDTH as i32 {
            assert_eq!(harness.pixel(x, y), background, "({x}, {y}) 画出了格子");
        }
    }
}

/// 点了要做别的事的一段字（歌词一句）：不能选，按下交给外面那层。
#[derive(Default)]
struct Lyric {
    pressed: usize,
}

impl App for Lyric {
    fn view(&self, _window: WindowId) -> Element<Self> {
        column![crate::gestures(paragraph(TEXT).selectable(false))
            .on_press(|lyric: &mut Lyric, _, _| lyric.pressed += 1)]
        .into()
    }
}

#[test]
fn a_paragraph_that_cannot_be_selected_passes_a_press_to_its_parent() {
    let mut harness = Harness::new(Lyric::default(), WIDTH, HEIGHT);
    harness.settle();
    harness.click(20.0, 8.0);
    assert_eq!(harness.runtime.app().pressed, 1, "按下交给外面");
    assert_eq!(
        harness.runtime.pointer_shape(MAIN_WINDOW),
        tondo::PointerShape::Default,
        "光标不是 I 形"
    );
}
