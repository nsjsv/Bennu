//! 长文章只排露出来的那些块：没排的按估的高占着地方，排出来不一样高时看着的不跳；跳到末尾、远处的匹配、换了宽都停得准；
//! 滚过整篇排好的也只有一屏多；选了、复制了、念的都是整篇；编辑器里光标到哪那里都排好了。

use std::sync::Arc;

use tondo::accesskit::Role;
use tondo::{
    Application, InputEvent, Key, KeyInput, Modifiers, PointerButton, Rect, Size, Transfer,
};

use super::harness::Harness;
use crate::markdown::{
    laid_blocks, markdown_editor, selected_text, Document, Draft, Mark, Marks, ParsedSource,
    ReadingPlace,
};
use crate::{
    container, markdown, marked_markdown, scroll, App, Element, Tone, WindowId, MAIN_WINDOW,
};

const WIDTH: u32 = 420;
const HEIGHT: u32 = 300;
const PADDING: i32 = 16;

/// 各种块，字数估出来的高和真的差得远的都有：窄字母、宽字母、汉字、长代码、折行的表格。每块的字都不一样。
fn article(sections: usize) -> String {
    (0..sections)
        .map(|section| {
            let narrow = "ill ".repeat(section % 7 * 12);
            let wide = "WWWM ".repeat(section % 5 * 9);
            let cells = "cell ".repeat(section % 4 * 6 + 1);
            format!(
                "## Section {section}\n\nnarrow {section} {narrow}\n\nwide {section} {wide}\n\n\
                 第 {section} 段汉字，{}\n\n- item {section}\n\n```\n{}```\n\n\
                 | a{section} | b |\n| - | - |\n| {cells} | {cells} |\n\n",
                "长短不一的一段。".repeat(section % 6 * 3),
                format!("code {section} {narrow}\n").repeat(section % 5 + 1),
            )
        })
        .collect()
}

struct Reader {
    document: Arc<Document>,
    draft: Option<Draft>,
    found: Option<usize>,
    place: ReadingPlace,
}

impl App for Reader {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let marks = |current| Marks {
            all: self
                .document
                .units()
                .map(|unit| Mark {
                    unit: unit.unit,
                    range: 0..1,
                })
                .collect(),
            current: Some(current),
            tint: |palette, _| palette.selection,
        };
        let page: Element<Self> = match (&self.draft, self.found) {
            (Some(draft), _) => markdown_editor(draft)
                .place(&self.place)
                .keep_focus()
                .into(),
            (None, Some(current)) => {
                marked_markdown(Arc::clone(&self.document), marks(current)).into()
            }
            (None, None) => markdown(Arc::clone(&self.document))
                .place(&self.place)
                .into(),
        };
        // 换成编辑器时外面的滚动区也是新的。
        let page = scroll(container(page).padding(PADDING as f32));
        container(crate::Element::from(page).key(self.draft.is_some()))
            .background(Tone::Card)
            .into()
    }
}

fn reader(source: &str) -> Harness<Reader> {
    open(Reader {
        document: Arc::new(Document::parse(source)),
        draft: None,
        found: None,
        place: ReadingPlace::default(),
    })
}

fn writer(source: &str) -> Harness<Reader> {
    open(Reader {
        document: Arc::default(),
        draft: Some(Draft::new(source)),
        found: None,
        place: ReadingPlace::default(),
    })
}

fn open(app: Reader) -> Harness<Reader> {
    let mut harness = Harness::new(app, WIDTH, HEIGHT);
    harness.settle();
    harness
}

/// 每一块的字和在窗口里的范围。
fn blocks(harness: &mut Harness<Reader>) -> Vec<(String, Rect)> {
    let tree = harness.runtime.accessibility_tree(MAIN_WINDOW);
    let parts = tree.nodes.iter().filter(|(_, node)| {
        matches!(
            node.role(),
            Role::Heading | Role::Paragraph | Role::Code | Role::Table
        )
    });
    parts
        .map(|(_, node)| {
            let bounds = node.bounds().expect("每块都有位置");
            let rect = Rect::from_edges(
                bounds.x0 as i32,
                bounds.y0 as i32,
                bounds.x1 as i32,
                bounds.y1 as i32,
            );
            (node.label().unwrap_or_default().to_owned(), rect)
        })
        .collect()
}

/// 露着的（整块、一截都算）是第几块、在哪。
fn in_sight(harness: &mut Harness<Reader>) -> Vec<(usize, Rect)> {
    let blocks = blocks(harness).into_iter().map(|(_, rect)| rect);
    blocks
        .enumerate()
        .filter(|(_, rect)| rect.bottom() > 0 && rect.y < HEIGHT as i32)
        .collect()
}

fn press(harness: &mut Harness<Reader>, key: Key, modifiers: Modifiers, text: Option<&str>) {
    harness.send(InputEvent::Key(KeyInput {
        key,
        text: text.map(Into::into),
        modifiers,
    }));
}

const PLAIN: Modifiers = Modifiers {
    ctrl: false,
    alt: false,
    shift: false,
    logo: false,
};
const CTRL: Modifiers = Modifiers {
    ctrl: true,
    ..PLAIN
};

fn click(harness: &mut Harness<Reader>) {
    harness.click(f64::from(WIDTH) / 2.0, f64::from(HEIGHT) / 2.0);
    harness.settle();
}

fn laid(harness: &Harness<Reader>) -> usize {
    let tree = harness.tree();
    let id = tree.collect(|widget| laid_blocks(widget).is_some())[0];
    laid_blocks(tree.widget(id)).expect("刚按类型找到")
}

/// 一帧帧画到停：前后两帧都露着的块总是一起挪同样多，返回每一帧往下挪了多少。
fn steps_together(harness: &mut Harness<Reader>) -> Vec<i32> {
    let mut steps = Vec::new();
    let mut before = in_sight(harness);
    while harness.wants_frame() {
        harness.frame();
        let after = in_sight(harness);
        let moves: Vec<i32> = before
            .iter()
            .filter_map(|(block, was)| {
                let (_, now) = after.iter().find(|(index, _)| index == block)?;
                assert_eq!(was.height, now.height, "露着的第 {block} 块变了高");
                Some(now.y - was.y)
            })
            .collect();
        assert!(
            moves.windows(2).all(|pair| pair[0] == pair[1]),
            "露着的没有一起挪：{moves:?}"
        );
        steps.extend(moves.first());
        before = after;
    }
    steps
}

/// 跳到末尾再往上滚：上面的块一块块排出来，和估的不一样高，看着的只照滚轮挪，不跳；一路滚回顶上正好到头。
#[test]
fn what_is_in_sight_never_jumps_while_blocks_above_it_are_laid_out() {
    let mut harness = reader(&article(24));
    click(&mut harness);
    press(&mut harness, Key::End, PLAIN, None);
    harness.settle();
    for _ in 0..200 {
        harness.wheel(200.0, 150.0, -3.0);
        for step in steps_together(&mut harness) {
            assert!((0..=180).contains(&step), "一帧往下挪了 {step}");
        }
        if in_sight(&mut harness)[0].1.y == PADDING {
            return;
        }
    }
    panic!("没滚到顶");
}

#[test]
fn going_to_the_end_stops_with_the_last_block_at_the_bottom() {
    let mut harness = reader(&article(60));
    click(&mut harness);
    press(&mut harness, Key::End, PLAIN, None);
    harness.settle();
    let last = blocks(&mut harness).pop().expect("有末尾那块").1;
    assert_eq!(last.bottom(), HEIGHT as i32 - PADDING);
}

#[test]
fn a_new_width_keeps_the_block_being_read_where_it_was() {
    let mut harness = reader(&article(60));
    harness.wheel(200.0, 150.0, 90.0);
    harness.settle();
    let (block, was) = in_sight(&mut harness)[1];
    for width in [360, 300, 380] {
        let size = Size {
            width,
            height: HEIGHT,
        };
        harness.runtime.configure(MAIN_WINDOW, size, 1.0);
        harness.resize(width, HEIGHT);
        harness.frame();
        let seen = in_sight(&mut harness);
        let (_, now) = seen
            .iter()
            .find(|(index, _)| *index == block)
            .expect("还露着");
        let first = seen[0].0;
        // 停住的是露着的头一块：第二块离它多远跟着头一块的新高变。
        assert!(first + 1 >= block && first <= block, "{first} {block}");
        assert!((now.y - was.y).abs() < 200, "{was:?} → {now:?}");
        harness.settle();
    }
}

/// 正好滚到两块之间：刚滚出去的那块变窄了长高，看着的不动。
#[test]
fn a_block_just_scrolled_out_does_not_push_what_is_being_read() {
    let mut harness = reader(&article(12));
    // 第三段的汉字。
    let gone = 24;
    // 头一下路上的块排出来，和估的不一样高；第二下就准了。
    for _ in 0..2 {
        let bottom = blocks(&mut harness)[gone].1.bottom();
        harness.wheel(200.0, 150.0, f64::from(bottom) / 60.0);
        harness.settle();
    }
    let before = blocks(&mut harness);
    assert_eq!(before[gone].1.bottom(), 0, "正好贴着上沿");
    let narrow = Size {
        width: 300,
        height: HEIGHT,
    };
    harness.runtime.configure(MAIN_WINDOW, narrow, 1.0);
    harness.resize(narrow.width, HEIGHT);
    harness.settle();
    let after = blocks(&mut harness);
    assert!(
        after[gone].1.height > before[gone].1.height,
        "长高了才试得出"
    );
    assert_eq!(after[gone + 1].1.y, before[gone + 1].1.y);
}

/// 看到一半改成编辑：停在同一处，光标在露全了的头一块上，不回到开头。
#[test]
fn turning_a_page_into_an_editor_stays_at_the_block_being_read() {
    /// 换成编辑器时上面少了多高的一条。
    const LOWERED: i32 = 60;
    let source = article(60);
    let mut harness = reader(&source);
    harness.wheel(200.0, 150.0, 90.0);
    harness.settle();
    let (first, was) = in_sight(&mut harness)[0];
    // 用键盘换的：焦点要显出来，也不滚走。
    press(&mut harness, Key::Other, PLAIN, Some("e"));
    harness.change(|app| {
        app.draft = Some(Draft::new(source).starting_at(&app.place));
        app.place = app.place.lowered(LOWERED as f32);
    });
    for _ in 0..3 {
        harness.frame();
        assert_eq!(blocks(&mut harness)[first].1.y, was.y + LOWERED);
    }
    harness.settle();
    assert_eq!(blocks(&mut harness)[first].1.y, was.y + LOWERED);
    let whole = first + usize::from(was.y < 0);
    let app = harness.runtime.app();
    let state = app.draft.as_ref().expect("在编辑").state();
    assert_eq!(state.edit.cursor(), app.document.lines(whole).start);
}

/// 换到远处的匹配：滑过去停下时它整个露着，路上露着的一起挪。
#[test]
fn a_far_match_comes_into_sight_whole() {
    let mut harness = reader(&article(60));
    let units = harness.runtime.app().document.units().count();
    for found in [units / 2, 3, units - 2, units / 3] {
        harness.change(|app| app.found = Some(found));
        steps_together(&mut harness);
        let document = Arc::clone(&harness.runtime.app().document);
        let block = document.block_of_unit(found).expect("有这一处");
        let seen = in_sight(&mut harness);
        assert!(
            seen.iter().any(|(index, _)| *index == block),
            "第 {block} 块没露出来：{seen:?}"
        );
    }
}

#[test]
fn only_the_blocks_around_the_ones_in_sight_stay_laid_out() {
    for mut harness in [reader(&article(100)), writer(&article(100))] {
        assert!(laid(&harness) < 40, "刚打开排了 {} 块", laid(&harness));
        for _ in 0..50 {
            harness.wheel(200.0, 150.0, 20.0);
            harness.settle();
        }
        let count = blocks(&mut harness).len();
        assert!(count > 650, "{count}");
        assert!(laid(&harness) < 330, "滚过以后留着 {} 块", laid(&harness));
    }
}

#[test]
fn selecting_and_copying_covers_blocks_that_were_never_shown() {
    let mut harness = reader(&article(60));
    click(&mut harness);
    press(&mut harness, Key::Other, CTRL, Some("a"));
    harness.settle();
    let tree = harness.tree();
    let id = tree.collect(|widget| selected_text(widget).is_some())[0];
    let copied = selected_text(tree.widget(id)).expect("刚按类型找到");
    let whole: Vec<String> = blocks(&mut harness)
        .into_iter()
        .map(|(text, _)| text)
        .collect();
    assert_eq!(copied, whole.join("\n"));
    // 选中的那头滚出来以后底色也铺着。
    press(&mut harness, Key::End, PLAIN, None);
    harness.settle();
}

/// 光标整个露着。
fn assert_caret_in_sight(harness: &Harness<Reader>, what: &str) {
    let caret = harness.runtime.text_cursor(MAIN_WINDOW).expect("有光标");
    assert!(
        caret.height > 0 && caret.y >= 0 && caret.bottom() <= HEIGHT as i32,
        "{what}：光标在 {caret:?}"
    );
}

#[test]
fn the_caret_can_go_anywhere_in_a_long_draft() {
    let source = article(60);
    let mut harness = writer(&source);
    click(&mut harness);
    press(&mut harness, Key::End, CTRL, None);
    steps_together(&mut harness);
    assert_caret_in_sight(&harness, "Ctrl+End");
    for (key, name) in [(Key::PageUp, "PageUp"), (Key::Up, "Up")] {
        for _ in 0..40 {
            press(&mut harness, key, PLAIN, None);
            harness.settle();
            assert_caret_in_sight(&harness, name);
        }
    }
    // 滚远了再打字：回到光标那里，只多了打的那几个字。
    harness.wheel(200.0, 150.0, -60.0);
    harness.settle();
    let at = harness
        .runtime
        .app()
        .draft
        .as_ref()
        .expect("在编辑")
        .state()
        .edit
        .cursor();
    press(&mut harness, Key::Other, PLAIN, Some("typed"));
    harness.settle();
    assert_caret_in_sight(&harness, "打字");
    let mut wanted = source;
    wanted.insert_str(at, "typed");
    assert_eq!(
        harness.runtime.app().draft.as_ref().expect("在编辑").text(),
        wanted
    );
    press(&mut harness, Key::Home, CTRL, None);
    harness.settle();
    assert_caret_in_sight(&harness, "Ctrl+Home");
    assert_eq!(in_sight(&mut harness)[0].0, 0);
}

/// 粘贴一大篇：只排光标附近的和露着的，光标在粘贴的末尾、露着。
#[test]
fn pasting_a_long_article_lays_out_only_what_is_in_sight() {
    let mut harness = writer("Before\n\nAfter\n");
    harness.click(20.0, 20.0);
    press(&mut harness, Key::Home, CTRL, None);
    let pasted = article(150);
    harness.send(InputEvent::Pasted(Transfer::Text(pasted)));
    harness.settle();
    let count = blocks(&mut harness).len();
    assert!(count > 1000, "{count}");
    assert!(laid(&harness) < 200, "排了 {} 块", laid(&harness));
    assert_caret_in_sight(&harness, "粘贴");
}

/// 按着选到下边外面：选到露着的末一排为止，不落在没排的块上。
#[test]
fn dragging_far_below_the_page_selects_what_is_in_sight() {
    let mut harness = reader(&article(60));
    let first = in_sight(&mut harness)[1].1;
    let (x, y) = (f64::from(first.x + 1), f64::from(first.y + 3));
    let button = PointerButton::Primary;
    harness.send(InputEvent::PointerMoved { x, y });
    harness.send(InputEvent::PointerPressed { x, y, button });
    harness.send(InputEvent::PointerMoved { x, y: 5000.0 });
    harness.send(InputEvent::PointerReleased {
        x,
        y: 5000.0,
        button,
    });
    harness.settle();
    let tree = harness.tree();
    let id = tree.collect(|widget| selected_text(widget).is_some())[0];
    let selected = selected_text(tree.widget(id))
        .expect("刚按类型找到")
        .lines()
        .count();
    let shown = in_sight(&mut harness).len();
    assert!(
        (1..=shown + 6).contains(&selected),
        "选了 {selected} 行，露着 {shown} 块"
    );
}

/// 盘上的被别处改了，重新读进编辑器：还停在看着的那一段，撤销能回到换之前的。
#[test]
fn rewriting_the_article_keeps_the_place_and_can_be_undone() {
    let source = article(60);
    let mut harness = writer(&source);
    harness.click(20.0, 20.0);
    for _ in 0..12 {
        press(&mut harness, Key::PageDown, PLAIN, None);
    }
    harness.settle();
    let before = in_sight(&mut harness)[1];
    let rewritten = format!("{source}\nAdded elsewhere.\n");
    let draft = harness.runtime.app().draft.clone().expect("在编辑");
    harness.change(|app| {
        app.draft
            .as_ref()
            .expect("在编辑")
            .rewrite(ParsedSource::new(rewritten.clone()))
    });
    harness.settle();
    assert_eq!(in_sight(&mut harness)[1], before);
    assert_eq!(draft.text(), rewritten);
    press(&mut harness, Key::Other, CTRL, Some("z"));
    assert_eq!(draft.text(), source);
}
