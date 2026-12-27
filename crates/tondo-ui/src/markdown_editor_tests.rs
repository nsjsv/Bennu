//! Markdown 编辑器：光标所在那块显示原文、别的块渲染好；打字、回车、退格、上下左右、加粗、撤销、复制、输入法都改在
//! 原文上，存回去的原文只动了改到的地方；逐帧核对（见 [`super::harness`]）照样过。

#[path = "markdown_editor_marker_tests.rs"]
mod marker_tests;
#[path = "markdown_editor_page_tests.rs"]
mod page_tests;
#[path = "markdown_editor_random_tests.rs"]
mod random_tests;

use tondo::accesskit::Role;
use tondo::{Application, ImeInput, InputEvent, Key, KeyInput, Modifiers, Preedit, Transfer};

use super::harness::Harness;
use crate::markdown::{markdown_editor, Draft, MarkdownEditor};
use crate::{column, container, scroll, App, Element, Tone, WindowId, MAIN_WINDOW};

struct Writer {
    draft: Draft,
    edits: usize,
}

impl App for Writer {
    fn view(&self, _window: WindowId) -> Element<Self> {
        container(scroll(
            markdown_editor(&self.draft)
                .on_edit(|app: &mut Writer| app.edits += 1)
                .margins(16),
        ))
        .background(Tone::Card)
        .into()
    }
}

fn writer(source: &str) -> Harness<Writer> {
    let mut harness = Harness::new(
        Writer {
            draft: Draft::new(source),
            edits: 0,
        },
        420,
        300,
    );
    harness.settle();
    harness
}

/// 点一下编辑器（拿焦点），光标放到整篇开头。
fn focus(harness: &mut Harness<Writer>) {
    let bounds = harness
        .runtime
        .bounds_of::<MarkdownEditor<Writer>>(MAIN_WINDOW)[0];
    let (x, y) = (f64::from(bounds.x + 4), f64::from(bounds.y + 4));
    harness.click(x, y);
    ctrl_key(harness, Key::Home);
    harness.settle();
}

fn send_key(harness: &mut Harness<Writer>, key: Key, modifiers: Modifiers, text: Option<&str>) {
    harness.send(InputEvent::Key(KeyInput {
        key,
        text: text.map(Into::into),
        modifiers,
    }));
    harness.settle();
}

fn key(harness: &mut Harness<Writer>, key: Key) {
    send_key(harness, key, Modifiers::default(), None);
}

fn shift_key(harness: &mut Harness<Writer>, key: Key) {
    let modifiers = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    send_key(harness, key, modifiers, None);
}

fn ctrl_key(harness: &mut Harness<Writer>, key: Key) {
    let modifiers = Modifiers {
        ctrl: true,
        ..Modifiers::default()
    };
    send_key(harness, key, modifiers, None);
}

fn ctrl(harness: &mut Harness<Writer>, letter: &str) {
    let modifiers = Modifiers {
        ctrl: true,
        ..Modifiers::default()
    };
    send_key(harness, Key::Other, modifiers, Some(letter));
}

fn typed(harness: &mut Harness<Writer>, text: &str) {
    send_key(harness, Key::Other, Modifiers::default(), Some(text));
}

fn source(harness: &Harness<Writer>) -> String {
    harness.runtime.app().draft.text()
}

fn caret(harness: &Harness<Writer>) -> usize {
    harness.runtime.app().draft.state().edit.cursor()
}

/// 编辑器从上到下每一块显示的字（读屏软件看到的）。
fn shown(harness: &mut Harness<Writer>) -> Vec<String> {
    harness
        .runtime
        .accessibility_tree(MAIN_WINDOW)
        .nodes
        .iter()
        .filter(|(_, node)| {
            matches!(
                node.role(),
                Role::Heading | Role::Paragraph | Role::Code | Role::Table | Role::Splitter
            )
        })
        .map(|(_, node)| node.label().unwrap_or_default().to_owned())
        .collect()
}

#[test]
fn only_the_markup_the_caret_touches_shows() {
    let mut harness = writer("# Title\n\nSome **bold** text.\n\nEnd.");
    focus(&mut harness);
    assert_eq!(
        shown(&mut harness),
        ["# Title", "Some bold text.", "End."],
        "光标在标题那行：露出 #"
    );
    key(&mut harness, Key::Down);
    key(&mut harness, Key::Home);
    assert_eq!(
        shown(&mut harness),
        ["Title", "Some bold text.", "End."],
        "光标在段落里、不在粗体上：一个符号都不露"
    );
    for _ in 0..5 {
        key(&mut harness, Key::Right);
    }
    assert_eq!(caret(&harness), 14);
    assert_eq!(
        shown(&mut harness),
        ["Title", "Some **bold** text.", "End."],
        "挨着粗体：只露出它的星号"
    );
    key(&mut harness, Key::End);
    assert_eq!(shown(&mut harness), ["Title", "Some bold text.", "End."]);
    ctrl_key(&mut harness, Key::End);
    assert_eq!(shown(&mut harness), ["Title", "Some bold text.", "End."]);
}

#[test]
fn list_markers_show_only_at_the_caret_and_quote_marks_on_the_caret_line() {
    let mut harness = writer("- item one\n- item two\n\n> quoted");
    focus(&mut harness);
    assert_eq!(
        shown(&mut harness),
        ["- item one", "item two", "quoted"],
        "光标挨着列表符号：露出 -，别处画成圆点"
    );
    key(&mut harness, Key::End);
    assert_eq!(shown(&mut harness), ["item one", "item two", "quoted"]);
    ctrl_key(&mut harness, Key::End);
    assert_eq!(shown(&mut harness), ["item one", "item two", "> quoted"]);
}

#[test]
fn a_click_on_plain_text_reveals_nothing_and_moves_nothing() {
    let mut harness = writer("Intro\n\nSome **bold** text and more plain words here.");
    let (x, y) = point_in(&mut harness, 1, 300.0);
    harness.click(x, y);
    harness.frames(1);
    assert_eq!(
        shown(&mut harness)[1],
        "Some bold text and more plain words here."
    );
    let probe = motion(&harness);
    assert!(
        probe.arrivals.iter().all(|(_, moving, ..)| *moving == 0),
        "{probe:?}"
    );
    harness.settle();
}

#[test]
fn typing_changes_only_the_typed_bytes() {
    let original = "# Title\n\nSome **bold** text.\n\nEnd.\n";
    let mut harness = writer(original);
    focus(&mut harness);
    key(&mut harness, Key::End);
    typed(&mut harness, "s");
    typed(&mut harness, "!");
    assert_eq!(source(&harness), original.replacen("Title", "Titles!", 1));
    assert_eq!(harness.runtime.app().edits, 2, "每改一次告诉应用一次");
    assert_eq!(shown(&mut harness)[0], "# Titles!");
}

#[test]
fn enter_after_a_paragraph_opens_an_empty_one_and_typing_fills_it() {
    let mut harness = writer("One\n\nTwo");
    focus(&mut harness);
    key(&mut harness, Key::End);
    key(&mut harness, Key::Enter);
    assert_eq!(source(&harness), "One\n\n\n\nTwo");
    assert_eq!(caret(&harness), 5);
    assert_eq!(shown(&mut harness), ["One", "", "Two"]);
    typed(&mut harness, "x");
    assert_eq!(source(&harness), "One\n\nx\n\nTwo");
    assert_eq!(shown(&mut harness), ["One", "x", "Two"]);
}

#[test]
fn backspace_at_the_start_of_a_block_removes_the_gap_before_it() {
    let mut harness = writer("One\n\nTwo");
    focus(&mut harness);
    key(&mut harness, Key::End);
    key(&mut harness, Key::Enter);
    key(&mut harness, Key::Backspace);
    assert_eq!(source(&harness), "One\n\nTwo", "空段落一下删掉");
    assert_eq!(caret(&harness), 3);
    key(&mut harness, Key::Delete);
    assert_eq!(source(&harness), "OneTwo", "Delete 把下一段并上来");
}

#[test]
fn enter_continues_a_list_and_an_empty_item_ends_it() {
    let mut harness = writer("- a");
    focus(&mut harness);
    key(&mut harness, Key::End);
    key(&mut harness, Key::Enter);
    typed(&mut harness, "b");
    assert_eq!(source(&harness), "- a\n- b");
    key(&mut harness, Key::Enter);
    key(&mut harness, Key::Enter);
    assert_eq!(source(&harness), "- a\n- b\n");
    typed(&mut harness, "after");
    assert_eq!(source(&harness), "- a\n- b\nafter");
}

#[test]
fn left_and_right_step_over_the_gap_between_blocks() {
    let mut harness = writer("One\n\nTwo");
    focus(&mut harness);
    key(&mut harness, Key::End);
    key(&mut harness, Key::Right);
    assert_eq!(caret(&harness), 5, "一下到下一段开头");
    key(&mut harness, Key::Left);
    assert_eq!(caret(&harness), 3, "一下回到上一段末尾");
}

#[test]
fn up_and_down_move_between_blocks_by_where_the_caret_is_drawn() {
    let mut harness = writer("First line\n\nSecond line\n\n- third");
    focus(&mut harness);
    key(&mut harness, Key::Right);
    key(&mut harness, Key::Down);
    assert!(
        (12..=24).contains(&caret(&harness)),
        "到了第二段：{}",
        caret(&harness)
    );
    key(&mut harness, Key::Down);
    assert!(caret(&harness) >= 25, "到了列表：{}", caret(&harness));
    key(&mut harness, Key::Down);
    assert_eq!(
        caret(&harness),
        source(&harness).len(),
        "最下面一排再往下到末尾"
    );
    key(&mut harness, Key::Up);
    key(&mut harness, Key::Up);
    assert!(caret(&harness) <= 10, "回到第一段：{}", caret(&harness));
}

#[test]
fn ctrl_b_and_ctrl_i_wrap_the_selection_and_unwrap_it() {
    let mut harness = writer("make bold");
    focus(&mut harness);
    key(&mut harness, Key::End);
    let modifiers = Modifiers {
        ctrl: true,
        shift: true,
        ..Modifiers::default()
    };
    send_key(&mut harness, Key::Left, modifiers, None);
    ctrl(&mut harness, "b");
    assert_eq!(source(&harness), "make **bold**");
    ctrl(&mut harness, "i");
    assert_eq!(source(&harness), "make ***bold***");
    ctrl(&mut harness, "b");
    ctrl(&mut harness, "i");
    assert_eq!(source(&harness), "make bold");
}

#[test]
fn undo_and_redo_walk_the_source_back_and_forth() {
    let mut harness = writer("Start");
    focus(&mut harness);
    key(&mut harness, Key::End);
    typed(&mut harness, " word");
    key(&mut harness, Key::Enter);
    assert_eq!(source(&harness), "Start word\n\n");
    ctrl(&mut harness, "z");
    assert_eq!(source(&harness), "Start word");
    ctrl(&mut harness, "z");
    assert_eq!(source(&harness), "Start");
    ctrl(&mut harness, "y");
    assert_eq!(source(&harness), "Start word");
}

#[test]
fn copy_gives_the_markdown_source_and_paste_puts_text_in_place() {
    let original = "# Title\n\nSome **bold** text.";
    let mut harness = writer(original);
    focus(&mut harness);
    ctrl(&mut harness, "a");
    let requests = harness.request(InputEvent::Key(KeyInput {
        key: Key::Other,
        text: Some("c".into()),
        modifiers: Modifiers {
            ctrl: true,
            ..Modifiers::default()
        },
    }));
    assert_eq!(requests.copy, Some(Transfer::Text(original.into())));
    ctrl_key(&mut harness, Key::End);
    harness.send(InputEvent::Pasted(Transfer::Text("\r\n\r\nMore.".into())));
    harness.settle();
    assert_eq!(source(&harness), format!("{original}\n\nMore."));
}

#[test]
fn a_click_on_rendered_text_lands_on_the_same_letters_in_the_source() {
    let mut harness = writer("Intro\n\nSome **bold** text.");
    focus(&mut harness);
    let bounds = harness
        .runtime
        .bounds_of::<MarkdownEditor<Writer>>(MAIN_WINDOW)[0];
    let line = shown(&mut harness);
    assert_eq!(line[1], "Some bold text.");
    // 第二段渲染好的字里 “bold” 大约在第 6 个字附近：点上去光标落在原文的 “bold” 里。
    let parts = harness.runtime.accessibility_tree(MAIN_WINDOW);
    let second = parts
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::Paragraph)
        .nth(1)
        .and_then(|(_, node)| node.bounds())
        .expect("第二段有位置");
    let (x, y) = (second.x0 + 50.0, (second.y0 + second.y1) / 2.0);
    assert!(f64::from(bounds.x) < x);
    harness.click(x, y);
    harness.settle();
    let at = caret(&harness);
    assert!((7..=19).contains(&at), "落在第二段的字里：{at}");
    assert_eq!(shown(&mut harness)[1], "Some **bold** text.");
}

#[test]
fn composing_text_shows_inside_the_block_and_commits_into_the_source() {
    let mut harness = writer("Hi");
    focus(&mut harness);
    key(&mut harness, Key::End);
    harness.send(InputEvent::Ime(ImeInput::Preedit(Some(Preedit {
        text: "ni".into(),
        cursor: None,
    }))));
    harness.settle();
    assert_eq!(shown(&mut harness), ["Hini"]);
    assert_eq!(source(&harness), "Hi", "拼着的字不进原文");
    harness.send(InputEvent::Ime(ImeInput::Preedit(None)));
    harness.send(InputEvent::Ime(ImeInput::Commit("你".into())));
    harness.settle();
    assert_eq!(source(&harness), "Hi你");
    assert_eq!(shown(&mut harness), ["Hi你"]);
}

/// 滚动时光标在屏幕上挪了，会告诉输入法，输入法回一个空的更新：这不是在打字，不能滚回光标那里。
#[test]
fn an_empty_answer_of_the_input_method_does_not_scroll_back_to_the_caret() {
    let mut harness = writer(&"A paragraph of text.\n\n".repeat(60));
    focus(&mut harness);
    let top = |harness: &Harness<Writer>| {
        harness
            .runtime
            .bounds_of::<MarkdownEditor<Writer>>(MAIN_WINDOW)[0]
            .y
    };
    let start = top(&harness);
    harness.wheel(200.0, 150.0, 5.0);
    harness.settle();
    let scrolled = top(&harness);
    assert!(scrolled < start - 200, "滚下去了：{start} -> {scrolled}");
    harness.send(InputEvent::Ime(ImeInput::Preedit(None)));
    harness.settle();
    assert_eq!(top(&harness), scrolled, "停在滚到的地方");
    harness.send(InputEvent::Ime(ImeInput::Preedit(Some(Preedit {
        text: "ni".into(),
        cursor: None,
    }))));
    harness.settle();
    assert!(top(&harness) > scrolled + 200, "真在拼字时露出光标");
}

#[test]
fn an_empty_draft_takes_typing_and_becomes_a_heading() {
    let mut harness = writer("");
    focus(&mut harness);
    assert_eq!(shown(&mut harness), [""]);
    for letter in ["#", " ", "H", "i"] {
        typed(&mut harness, letter);
    }
    key(&mut harness, Key::Enter);
    typed(&mut harness, "body");
    assert_eq!(source(&harness), "# Hi\n\nbody");
    assert_eq!(shown(&mut harness), ["Hi", "body"]);
}

#[test]
fn a_selection_across_blocks_deletes_just_those_bytes() {
    let original = "One\n\nTwo\n\nThree";
    let mut harness = writer(original);
    focus(&mut harness);
    key(&mut harness, Key::Right);
    for _ in 0..2 {
        shift_key(&mut harness, Key::Down);
    }
    let selected = harness
        .runtime
        .app()
        .draft
        .state()
        .edit
        .selection()
        .expect("选上了");
    assert!(
        selected.start == 1 && selected.end > 10,
        "从第一段选到第三段：{selected:?}"
    );
    key(&mut harness, Key::Backspace);
    let mut expected = original.to_owned();
    expected.replace_range(selected, "");
    assert_eq!(source(&harness), expected);
}

/// 编辑器里第 `index` 块（读屏软件看到的段落）的中间那一排，离左边 `x` 的一点。
fn point_in(harness: &mut Harness<Writer>, index: usize, x: f64) -> (f64, f64) {
    let parts = harness.runtime.accessibility_tree(MAIN_WINDOW);
    let bounds = parts
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::Paragraph)
        .nth(index)
        .and_then(|(_, node)| node.bounds())
        .expect("这一块有位置");
    (bounds.x0 + x, (bounds.y0 + bounds.y1) / 2.0)
}

fn selected(harness: &Harness<Writer>) -> String {
    harness
        .runtime
        .app()
        .draft
        .state()
        .edit
        .selected_text()
        .to_owned()
}

#[test]
fn double_and_triple_clicks_on_rendered_text_select_the_word_and_the_block_in_the_source() {
    let mut harness = writer("Intro\n\nSome **bold** text.");
    let (x, y) = point_in(&mut harness, 1, 50.0);
    // 连着点，中间不等动画走完（等久了就不算连着点了）。
    harness.click(x, y);
    harness.click(x, y);
    assert_eq!(
        selected(&harness),
        "bold",
        "第一下以后那块换成了原文，第二下还是选那个词"
    );
    harness.click(x, y);
    assert_eq!(selected(&harness), "Some **bold** text.");
    harness.settle();
}

#[test]
fn dragging_across_blocks_keeps_the_layout_still_until_release() {
    let mut harness = writer("First paragraph\n\nSecond paragraph\n\nThird paragraph");
    let (x, y) = point_in(&mut harness, 0, 20.0);
    let (_, below) = point_in(&mut harness, 2, 20.0);
    harness.send(InputEvent::PointerMoved { x, y });
    harness.send(InputEvent::PointerPressed {
        x,
        y,
        button: tondo::PointerButton::Primary,
    });
    harness.settle();
    harness.send(InputEvent::PointerMoved { x, y: below });
    harness.settle();
    assert_eq!(
        shown(&mut harness),
        ["First paragraph", "Second paragraph", "Third paragraph"],
        "拖着的时候按下的那块照原文、别的不变"
    );
    let dragged = selected(&harness);
    assert!(
        dragged.contains("paragraph\n\nSecond paragraph\n\nTh"),
        "{dragged:?}"
    );
    harness.send(InputEvent::PointerReleased {
        x,
        y: below,
        button: tondo::PointerButton::Primary,
    });
    harness.settle();
    assert_eq!(selected(&harness), dragged, "松开不改选中");
    assert!(caret(&harness) > 34, "光标在第三段：{}", caret(&harness));
}

#[test]
fn typing_down_a_long_page_keeps_the_caret_in_view_and_repaints_cleanly() {
    let mut harness = writer("Start");
    focus(&mut harness);
    key(&mut harness, Key::End);
    for line in 0..20 {
        key(&mut harness, Key::Enter);
        typed(&mut harness, &format!("Line {line}"));
    }
    let tree = harness.tree();
    let id = tree.collect(|widget| widget.as_any().is::<MarkdownEditor<Writer>>())[0];
    let caret = tree
        .widget(id)
        .text_cursor(tree.bounds(id))
        .expect("有光标");
    assert!(
        caret.y >= 0 && caret.bottom() <= 300,
        "光标滚到看得见：{caret:?}"
    );
}

/// 编辑器的过渡这一帧到哪了。
fn motion(harness: &Harness<Writer>) -> crate::markdown::MotionProbe {
    let tree = harness.tree();
    let id = tree.collect(|widget| widget.as_any().is::<MarkdownEditor<Writer>>())[0];
    tree.widget(id)
        .as_any()
        .downcast_ref::<MarkdownEditor<Writer>>()
        .expect("刚按类型找到")
        .probe()
}

/// 按一个键，不等动画走完，推一帧。
fn key_then_frame(harness: &mut Harness<Writer>, key: Key, text: Option<&str>) {
    harness.send(InputEvent::Key(KeyInput {
        key,
        text: text.map(Into::into),
        modifiers: Modifiers::default(),
    }));
    harness.frames(1);
}

#[test]
fn the_caret_slides_to_where_it_goes() {
    let mut harness = writer("One line\n\nTwo");
    focus(&mut harness);
    key_then_frame(&mut harness, Key::End, None);
    let [(x, target), _] = motion(&harness).caret;
    assert!(x < target, "光标滑着过去：画在 {x}，要到 {target}");
    harness.settle();
    let [(x, target), _] = motion(&harness).caret;
    assert_eq!(x, target);
}

#[test]
fn moving_into_bold_text_fades_its_stars_in_and_slides_the_letters_after_them() {
    let mut harness = writer("# Title\n\nSome **bold** text.\n\nEnd.");
    focus(&mut harness);
    key_then_frame(&mut harness, Key::Down, None);
    let probe = motion(&harness);
    assert!(probe.ghosts.1 > 0, "离开标题那行，# 原地淡出：{probe:?}");
    assert_eq!(probe.ghosts.0, 0, "没删字，不往下掉");
    harness.settle();
    key(&mut harness, Key::Home);
    for _ in 0..4 {
        key(&mut harness, Key::Right);
    }
    key_then_frame(&mut harness, Key::Right, None);
    let probe = motion(&harness);
    assert!(probe.progress < 1.0, "{probe:?}");
    let opened = probe
        .arrivals
        .iter()
        .find(|(piece, ..)| *piece == 1)
        .expect("第二段重排了");
    assert!(opened.2 >= 4, "四个星号淡入：{probe:?}");
    assert!(opened.3 > 0, "后面的字让开：{probe:?}");
    harness.settle();
    let probe = motion(&harness);
    assert!(probe.arrivals.is_empty() && probe.ghosts == (0, 0) && probe.drift == 0.0);
}

#[test]
fn a_typed_letter_fades_in_and_a_deleted_one_falls() {
    let mut harness = writer("Hello\n\nNext");
    focus(&mut harness);
    key(&mut harness, Key::Right);
    key_then_frame(&mut harness, Key::Other, Some("x"));
    let probe = motion(&harness);
    let typed = probe.arrivals.first().expect("打字的那块重排了");
    assert_eq!(typed.2, 1, "打的那个字淡入：{probe:?}");
    assert!(typed.3 >= 4, "后面的字让开：{probe:?}");
    harness.settle();
    key_then_frame(&mut harness, Key::Backspace, None);
    assert_eq!(motion(&harness).ghosts.0, 1, "删掉的字往下掉");
    harness.settle();
}

#[test]
fn enter_sends_the_rest_of_the_line_down_into_the_new_paragraph_and_pushes_the_next_down() {
    let mut harness = writer("abcdef\n\nNext paragraph");
    focus(&mut harness);
    for _ in 0..3 {
        key(&mut harness, Key::Right);
    }
    key_then_frame(&mut harness, Key::Enter, None);
    assert_eq!(source(&harness), "abc\n\ndef\n\nNext paragraph");
    let probe = motion(&harness);
    let moved = probe
        .arrivals
        .iter()
        .find(|(_, count, _, sliding)| *count == 3 && *sliding == 3);
    assert!(moved.is_some(), "def 三个字从上一行滑下来：{probe:?}");
    assert!(probe.drift > 0.0, "下面那段跟着往下挪：{probe:?}");
    harness.settle();
}

/// 光标放在原文第 `at` 个字节时画在哪（窗口坐标，那一道竖线的中间）。
fn caret_point(harness: &mut Harness<Writer>, at: usize) -> (f64, f64) {
    ctrl_key(harness, Key::Home);
    for _ in 0..at {
        key(harness, Key::Right);
    }
    let tree = harness.tree();
    let id = tree.collect(|widget| widget.as_any().is::<MarkdownEditor<Writer>>())[0];
    let caret = tree
        .widget(id)
        .text_cursor(tree.bounds(id))
        .expect("有光标");
    (f64::from(caret.x), f64::from(caret.y + caret.height / 2))
}

fn pointer(harness: &mut Harness<Writer>, event: fn(f64, f64) -> InputEvent, at: (f64, f64)) {
    harness.send(event(at.0, at.1));
    harness.frame();
}

fn pressed(x: f64, y: f64) -> InputEvent {
    InputEvent::PointerPressed {
        x,
        y,
        button: tondo::PointerButton::Primary,
    }
}

fn released(x: f64, y: f64) -> InputEvent {
    InputEvent::PointerReleased {
        x,
        y,
        button: tondo::PointerButton::Primary,
    }
}

fn moved(x: f64, y: f64) -> InputEvent {
    InputEvent::PointerMoved { x, y }
}

#[test]
fn dragging_selected_text_moves_it_in_one_undo_step_and_the_letters_fly_there() {
    let mut harness = writer("one two three");
    focus(&mut harness);
    let end = caret_point(&mut harness, 13);
    let inside = caret_point(&mut harness, 6);
    ctrl_key(&mut harness, Key::Home);
    for _ in 0..4 {
        key(&mut harness, Key::Right);
    }
    for _ in 0..3 {
        shift_key(&mut harness, Key::Right);
    }
    assert_eq!(selected(&harness), "two");
    pointer(&mut harness, moved, inside);
    pointer(&mut harness, pressed, inside);
    pointer(&mut harness, moved, (inside.0 + 12.0, inside.1));
    pointer(&mut harness, moved, (end.0 + 2.0, end.1));
    assert_eq!(source(&harness), "one two three", "放下之前不改原文");
    harness.send(released(end.0 + 2.0, end.1));
    harness.frame();
    assert_eq!(source(&harness), "one  threetwo");
    assert_eq!(selected(&harness), "two", "挪过去的还选着");
    let probe = motion(&harness);
    let flying = probe
        .arrivals
        .iter()
        .map(|(_, _, _, sliding)| sliding)
        .sum::<usize>();
    assert!(flying >= 3, "挪的字从原来的地方飞过去：{probe:?}");
    assert_eq!(probe.ghosts.0, 0, "挪不是删：没有往下掉的字");
    harness.settle();
    ctrl(&mut harness, "z");
    assert_eq!(source(&harness), "one two three", "一步撤销回去");
}

#[test]
fn a_click_on_the_selection_without_dragging_places_the_caret_there() {
    let mut harness = writer("one two three");
    focus(&mut harness);
    let inside = caret_point(&mut harness, 5);
    ctrl(&mut harness, "a");
    pointer(&mut harness, moved, inside);
    pointer(&mut harness, pressed, inside);
    pointer(&mut harness, released, inside);
    assert_eq!(selected(&harness), "");
    assert_eq!(caret(&harness), 5);
}

#[test]
fn dragging_a_selection_to_the_bottom_edge_scrolls_the_page_and_keeps_selecting() {
    let source_text: String = (0..40)
        .map(|line| format!("Paragraph {line}\n\n"))
        .collect();
    let mut harness = writer(&source_text);
    focus(&mut harness);
    let top = harness
        .runtime
        .bounds_of::<MarkdownEditor<Writer>>(MAIN_WINDOW)[0]
        .y;
    let start = caret_point(&mut harness, 2);
    pointer(&mut harness, moved, start);
    pointer(&mut harness, pressed, start);
    pointer(&mut harness, moved, (start.0, 296.0));
    let reached = selected(&harness).len();
    harness.frames(30);
    let scrolled = harness
        .runtime
        .bounds_of::<MarkdownEditor<Writer>>(MAIN_WINDOW)[0]
        .y;
    assert!(scrolled < top - 50, "滚下去了：{top} → {scrolled}");
    assert!(selected(&harness).len() > reached, "选中跟着往下长");
    harness.send(released(start.0, 296.0));
    harness.settle();
    let after = harness
        .runtime
        .bounds_of::<MarkdownEditor<Writer>>(MAIN_WINDOW)[0]
        .y;
    harness.frames(5);
    assert_eq!(
        harness
            .runtime
            .bounds_of::<MarkdownEditor<Writer>>(MAIN_WINDOW)[0]
            .y,
        after,
        "松开就停"
    );
}

#[test]
fn dragging_selected_text_out_of_the_window_hands_its_source_to_drag_and_drop() {
    let mut harness = writer("one **two** three");
    focus(&mut harness);
    let inside = caret_point(&mut harness, 8);
    ctrl_key(&mut harness, Key::Home);
    for _ in 0..4 {
        key(&mut harness, Key::Right);
    }
    for _ in 0..7 {
        shift_key(&mut harness, Key::Right);
    }
    assert_eq!(selected(&harness), "**two**");
    pointer(&mut harness, moved, inside);
    pointer(&mut harness, pressed, inside);
    pointer(&mut harness, moved, (inside.0 + 12.0, inside.1));
    let requests = harness.request(moved(inside.0, -20.0));
    let drag = requests.drag.expect("交给了拖放");
    assert_eq!(drag.transfer, Transfer::Text("**two**".into()));
    assert!(drag.image.is_some(), "跟着指针的是那几个字");
    assert_eq!(source(&harness), "one **two** three", "拖出去不删原文");
    // 又拖回来放在开头：还是挪。
    let offered = tondo::TransferKinds {
        text: true,
        ..tondo::TransferKinds::default()
    };
    let back = harness.request(InputEvent::DragEntered {
        x: 17.0,
        y: inside.1,
        offered,
        origin: tondo::DragOrigin::OtherApp,
    });
    assert!(back.accept_drop.is_some_and(|wanted| wanted.text));
    harness.send(InputEvent::Dropped {
        x: 17.0,
        y: inside.1,
        transfer: Ok(Transfer::Text("**two**".into())),
        origin: tondo::DragOrigin::OtherApp,
    });
    harness.settle();
    assert_eq!(source(&harness), "**two**one  three");
}

#[test]
fn pasting_a_long_text_only_glides_the_letters_near_the_caret() {
    let mut harness = writer("Start");
    focus(&mut harness);
    key(&mut harness, Key::End);
    let long: String = (0..2000)
        .map(|line| format!("\n\nParagraph {line} with some words to fill the line up."))
        .collect();
    harness.send(InputEvent::Pasted(Transfer::Text(long.clone())));
    harness.frames(1);
    let probe = motion(&harness);
    let gliding: usize = probe.arrivals.iter().map(|(_, count, ..)| count).sum();
    assert!(
        gliding <= 9000,
        "只有光标附近一屏左右的字一个个动：{gliding}"
    );
    harness.settle();
    assert_eq!(source(&harness), format!("Start{long}"));
}

#[test]
fn text_selected_by_dragging_can_then_be_dragged_somewhere_else() {
    let original = "First paragraph here\n\nSecond paragraph here\n\nThird paragraph here\n\nFourth paragraph here\n\nFifth";
    let mut harness = writer(original);
    let (x, y) = point_in(&mut harness, 0, 20.0);
    let (_, second) = point_in(&mut harness, 1, 20.0);
    pointer(&mut harness, moved, (x, y));
    pointer(&mut harness, pressed, (x, y));
    pointer(&mut harness, moved, (x + 60.0, second));
    pointer(&mut harness, released, (x + 60.0, second));
    harness.settle();
    let chosen = selected(&harness);
    assert!(chosen.contains("paragraph here\n\nSec"), "{chosen:?}");
    let (_, fourth) = point_in(&mut harness, 3, 20.0);
    let (_, first_line) = point_in(&mut harness, 0, 60.0);
    pointer(&mut harness, moved, (x + 40.0, first_line));
    pointer(&mut harness, pressed, (x + 40.0, first_line));
    for step in 1..=10 {
        let y = first_line + (fourth - first_line) * f64::from(step) / 10.0;
        pointer(&mut harness, moved, (x + 40.0, y));
    }
    pointer(&mut harness, released, (x + 40.0, fourth));
    harness.settle();
    assert_ne!(source(&harness), original, "挪了");
    assert!(source(&harness).contains(&chosen), "挪的那段原样在新地方");
}

#[test]
fn pressing_near_the_top_of_an_editor_lower_down_the_page_does_not_scroll_it() {
    struct Page {
        draft: Draft,
    }
    impl App for Page {
        fn view(&self, _window: WindowId) -> Element<Self> {
            scroll(
                column![
                    crate::space(0, 400),
                    markdown_editor(&self.draft),
                    crate::space(0, 2000),
                ]
                .padding(16),
            )
            .into()
        }
    }
    let mut harness = Harness::new(
        Page {
            draft: Draft::new("First paragraph\n\nSecond paragraph"),
        },
        420,
        300,
    );
    harness.settle();
    // 先往下滚，让编辑器的上沿露在窗口中间：上面还能往回滚。
    while harness
        .runtime
        .bounds_of::<MarkdownEditor<Page>>(MAIN_WINDOW)[0]
        .y
        > 160
    {
        harness.wheel(200.0, 150.0, 1.0);
        harness.settle();
    }
    let editor = harness
        .runtime
        .bounds_of::<MarkdownEditor<Page>>(MAIN_WINDOW)[0];
    assert!(editor.y > 20, "上沿露着：{editor:?}");
    let (x, y) = (f64::from(editor.x + 30), f64::from(editor.y + 6));
    harness.send(moved(x, y));
    harness.send(pressed(x, y));
    harness.send(moved(x + 20.0, y + 2.0));
    harness.frames(20);
    let after = harness
        .runtime
        .bounds_of::<MarkdownEditor<Page>>(MAIN_WINDOW)[0];
    assert_eq!(after.y, editor.y, "编辑器上沿露着：挨着它按下拖不往上滚");
    harness.send(released(x + 20.0, y + 2.0));
    harness.settle();
}

#[test]
fn page_keys_word_moves_shift_click_and_cut_work_on_the_source() {
    let source_text: String = (0..30)
        .map(|line| format!("Line number {line}\n\n"))
        .collect();
    let mut harness = writer(&source_text);
    focus(&mut harness);
    key(&mut harness, Key::PageDown);
    let paged = caret(&harness);
    assert!(paged > 100, "翻了一页：{paged}");
    key(&mut harness, Key::PageUp);
    assert!(caret(&harness) < 20, "翻回来：{}", caret(&harness));
    ctrl_key(&mut harness, Key::Home);
    ctrl_key(&mut harness, Key::Right);
    assert_eq!(caret(&harness), 4, "按词往后到 Line 的末尾");
    ctrl_key(&mut harness, Key::Right);
    assert_eq!(caret(&harness), 11);
    ctrl_key(&mut harness, Key::Left);
    assert_eq!(caret(&harness), 5);
    // 按着 Shift 点：从光标扩到点的地方。
    let target = caret_point(&mut harness, 9);
    ctrl_key(&mut harness, Key::Home);
    harness.send(InputEvent::Modifiers(Modifiers {
        shift: true,
        ..Modifiers::default()
    }));
    harness.click(target.0, target.1);
    harness.send(InputEvent::Modifiers(Modifiers::default()));
    harness.settle();
    assert_eq!(selected(&harness), "Line numb");
    let requests = harness.request(InputEvent::Key(KeyInput {
        key: Key::Other,
        text: Some("x".into()),
        modifiers: Modifiers {
            ctrl: true,
            ..Modifiers::default()
        },
    }));
    harness.settle();
    assert_eq!(requests.copy, Some(Transfer::Text("Line numb".into())));
    assert!(
        source(&harness).starts_with("er 0\n\nLine number 1"),
        "剪掉了"
    );
}

#[test]
fn a_new_selection_spreads_from_the_caret_and_its_ends_slide() {
    let mut harness = writer("Some words in a line\n\nNext");
    focus(&mut harness);
    let (x, y) = caret_point(&mut harness, 7);
    harness.click(x, y);
    harness.click(x, y);
    harness.frames(1);
    let [(start, start_target), (end, end_target)] = motion(&harness).selection.expect("选上了");
    assert!(start > start_target && end < end_target, "从光标往两边展开");
    harness.settle();
    let [(start, start_target), (end, end_target)] = motion(&harness).selection.expect("选上了");
    assert_eq!((start, end), (start_target, end_target));
    assert_eq!(selected(&harness), "words");
}

#[test]
fn with_reduced_motion_the_editor_lands_in_one_frame() {
    let mut harness = writer("# Title\n\nSome **bold** text.");
    harness.runtime.system_settings(tondo::SystemSettings {
        reduced_motion: true,
        ..tondo::SystemSettings::default()
    });
    focus(&mut harness);
    key_then_frame(&mut harness, Key::Down, None);
    let probe = motion(&harness);
    assert!(
        probe.arrivals.is_empty() && probe.ghosts == (0, 0),
        "{probe:?}"
    );
    let [(x, x_target), (top, top_target)] = probe.caret;
    assert_eq!((x, top), (x_target, top_target), "光标直接到位");
    // 高变了的那一帧之后还要排一次版，不再动。
    harness.frames(1);
    assert!(!harness.wants_frame(), "不再要帧");
}
