//! 文章里的 HTML：居中的画在中间；折叠点标题展开、收起，里面的从标题底下露出来，下面的跟着让开，收着的选不到、
//! 念不到，搜索到了自己展开；编辑器里光标进了一段 HTML 才照原文显示。逐帧核对（见 [`super::harness`]）照样过。

use std::sync::Arc;

use tondo::accesskit::Role;
use tondo::{Application, InputEvent, Key, KeyInput, Modifiers, PointerButton, PointerShape};

use super::harness::Harness;
use crate::markdown::{
    markdown_editor, marked_markdown, selected_text, Document, Draft, Mark, MarkdownEditor, Marks,
};
use crate::{container, scroll, App, Element, Tone, WindowId, MAIN_WINDOW};

enum Page {
    Read(Arc<Document>, Marks),
    Written(Draft),
}

struct Article(Page);

impl App for Article {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let page: Element<Self> = match &self.0 {
            Page::Read(document, marks) => {
                marked_markdown(Arc::clone(document), marks.clone()).into()
            }
            Page::Written(draft) => markdown_editor(draft).into(),
        };
        container(scroll(page)).background(Tone::Card).into()
    }
}

fn article(page: Page) -> Harness<Article> {
    let mut harness = Harness::new(Article(page), 400, 300);
    harness.settle();
    harness
}

fn reading(source: &str) -> Harness<Article> {
    let marks = Marks {
        all: Arc::from([]),
        current: None,
        tint: |palette, _| palette.accent,
    };
    article(Page::Read(Arc::new(Document::parse(source)), marks))
}

/// 念得到的每一块：字、开没开（折叠的标题）、左边、上沿。
fn parts(harness: &mut Harness<Article>) -> Vec<(String, Option<bool>, i32, i32)> {
    let tree = harness.runtime.accessibility_tree(MAIN_WINDOW);
    let blocks = tree.nodes.iter().filter(|(_, node)| {
        matches!(
            node.role(),
            Role::Heading | Role::Paragraph | Role::Code | Role::Table | Role::Splitter
        )
    });
    blocks
        .map(|(_, node)| {
            let bounds = node.bounds().expect("每块都有位置");
            let text = node.label().unwrap_or_default().to_owned();
            (text, node.is_expanded(), bounds.x0 as i32, bounds.y0 as i32)
        })
        .collect()
}

fn texts(harness: &mut Harness<Article>) -> Vec<String> {
    let parts = parts(harness).into_iter();
    parts.map(|(text, ..)| text).collect()
}

fn top_of(harness: &mut Harness<Article>, text: &str) -> i32 {
    let parts = parts(harness);
    let part = parts.iter().find(|(shown, ..)| shown == text);
    part.unwrap_or_else(|| panic!("没有 {text}：{parts:?}")).3
}

fn point_at(harness: &mut Harness<Article>, text: &str) -> (f64, f64) {
    (60.0, f64::from(top_of(harness, text)) + 8.0)
}

/// 哪几行里有字（和底色不一样的像素），`x` 从哪到哪。
fn inked(harness: &Harness<Article>, xs: std::ops::Range<i32>, ys: std::ops::Range<i32>) -> usize {
    let blank = harness.pixel(399, 299);
    ys.filter(|y| xs.clone().any(|x| harness.pixel(x, *y) != blank))
        .count()
}

const FOLDED: &str = "<details>\n<summary>More</summary>\n\nInside one\n\n```\ncode\n```\n\n<details><summary>Deeper</summary>\n\nBottom\n\n</details>\n</details>\n\nAfter\n";

#[test]
fn a_click_on_a_fold_opens_it_and_another_closes_it() {
    let mut harness = reading(FOLDED);
    assert_eq!(texts(&mut harness), ["More", "After"]);
    let after = top_of(&mut harness, "After");
    let (x, y) = point_at(&mut harness, "More");
    harness.click(x, y);
    harness.settle();
    // 里面的那处还收着。
    assert_eq!(
        texts(&mut harness),
        ["More", "Inside one", "code", "Deeper", "After"]
    );
    assert!(top_of(&mut harness, "After") > after + 60);
    let open = |harness: &mut Harness<Article>| parts(harness)[0].1;
    assert_eq!(open(&mut harness), Some(true));
    let (x, y) = point_at(&mut harness, "Deeper");
    harness.click(x, y);
    harness.settle();
    assert!(texts(&mut harness).contains(&"Bottom".to_owned()));
    // 外面的收起来再展开，里面的还开着。
    let (x, y) = point_at(&mut harness, "More");
    harness.click(x, y);
    harness.settle();
    assert_eq!(texts(&mut harness), ["More", "After"]);
    assert_eq!(top_of(&mut harness, "After"), after);
    assert_eq!(open(&mut harness), Some(false));
    harness.click(x, y);
    harness.settle();
    assert_eq!(texts(&mut harness).len(), 6);
}

/// 连着点两下是开了又收，不等第一下走完；中间每一帧里面的只露到下面那块为止。
#[test]
fn what_a_fold_holds_slides_out_from_under_its_title() {
    let mut harness = reading(FOLDED);
    let (x, y) = point_at(&mut harness, "More");
    let after = top_of(&mut harness, "After");
    harness.click(x, y);
    harness.frames(1);
    // 末一块已经排在那里，下面那块还没让到它底下：一点都没露出来。
    let deeper = top_of(&mut harness, "Deeper");
    assert!(top_of(&mut harness, "After") > deeper);
    let shown = |harness: &Harness<Article>| inked(harness, 45..70, deeper + 2..deeper + 16);
    assert_eq!(shown(&harness), 0, "还没露到那里");
    harness.settle();
    assert!(shown(&harness) > 0);
    harness.click(x, y);
    harness.frames(1);
    assert!(
        shown(&harness) > 0,
        "收起来的跟着合上来的边没，不是一下子没的"
    );
    harness.settle();
    assert_eq!(shown(&harness), 0);
    // 没走完又点。
    harness.click(x, y);
    harness.frames(2);
    harness.click(x, y);
    harness.frames(1);
    assert_eq!(texts(&mut harness), ["More", "After"]);
    harness.settle();
    assert_eq!(top_of(&mut harness, "After"), after);
}

#[test]
fn a_fold_at_the_end_of_the_page_opens_and_closes_too() {
    let mut harness = reading("<details><summary>Last</summary>\n\nHeld\n\n- one\n- two\n");
    let (x, y) = point_at(&mut harness, "Last");
    for expected in [4, 1, 4] {
        harness.click(x, y);
        harness.frames(3);
        harness.settle();
        assert_eq!(texts(&mut harness).len(), expected);
    }
}

fn selection(harness: &Harness<Article>) -> String {
    let tree = harness.tree();
    let id = tree.collect(|widget| selected_text(widget).is_some())[0];
    selected_text(tree.widget(id)).expect("刚按类型找到")
}

#[test]
fn what_is_folded_away_is_not_selected() {
    let mut harness = reading(FOLDED);
    let (x, y) = point_at(&mut harness, "After");
    harness.click(x, y);
    harness.send(InputEvent::Key(KeyInput {
        key: Key::Other,
        text: Some("a".into()),
        modifiers: Modifiers {
            ctrl: true,
            ..Modifiers::default()
        },
    }));
    harness.settle();
    assert_eq!(selection(&harness), "More\nAfter");
    // 从标题上拖着选字不算点它。
    let y = f64::from(top_of(&mut harness, "More")) + 8.0;
    let button = PointerButton::Primary;
    harness.send(InputEvent::PointerPressed { x: 22.0, y, button });
    harness.send(InputEvent::PointerMoved { x: 45.0, y });
    harness.send(InputEvent::PointerReleased { x: 45.0, y, button });
    harness.settle();
    assert!(!selection(&harness).is_empty());
    assert_eq!(texts(&mut harness), ["More", "After"]);
}

#[test]
fn the_pointer_is_a_hand_over_a_fold_title() {
    let mut harness = reading(FOLDED);
    let (x, y) = point_at(&mut harness, "More");
    harness.send(InputEvent::PointerMoved { x, y });
    assert_eq!(
        harness.runtime.pointer_shape(MAIN_WINDOW),
        PointerShape::Pointer
    );
    let (x, y) = point_at(&mut harness, "After");
    harness.send(InputEvent::PointerMoved { x, y });
    assert_eq!(
        harness.runtime.pointer_shape(MAIN_WINDOW),
        PointerShape::Text
    );
}

/// 搜索跳到收着的字：外面几层都展开；用户自己再收起来就收着，不跟他抢。
#[test]
fn a_match_that_is_folded_away_opens_its_folds() {
    let mut harness = reading(FOLDED);
    harness.change(|app| {
        let Page::Read(document, marks) = &mut app.0 else {
            unreachable!("在看");
        };
        let unit = document.units().find(|unit| unit.inline.text == "Bottom");
        marks.all = Arc::from([Mark {
            unit: unit.expect("有这一段").unit,
            range: 0..6,
        }]);
        marks.current = Some(0);
    });
    harness.settle();
    assert!(texts(&mut harness).contains(&"Bottom".to_owned()));
    let (x, y) = point_at(&mut harness, "More");
    harness.click(x, y);
    harness.settle();
    assert_eq!(texts(&mut harness), ["More", "After"]);
}

/// 一处折叠收着一整本书：点开当场只排前面几十块，照样停在标题那里。
#[test]
fn opening_a_fold_that_holds_a_book_lays_only_what_shows() {
    let book = "words\n\n".repeat(3000);
    let source = format!("top\n\n<details><summary>Book</summary>\n\n{book}</details>\n\nAfter\n");
    let mut harness = reading(&source);
    let (x, y) = point_at(&mut harness, "Book");
    harness.click(x, y);
    harness.frames(1);
    let tree = harness.tree();
    let id = tree.collect(|widget| crate::markdown::laid_blocks(widget).is_some())[0];
    let laid = crate::markdown::laid_blocks(tree.widget(id)).expect("刚按类型找到");
    assert!(laid < 60, "{laid}");
    harness.settle();
    assert_eq!(point_at(&mut harness, "Book"), (x, y));
    harness.click(x, y);
    harness.settle();
    assert_eq!(texts(&mut harness), ["top", "Book", "After"]);
}

#[test]
fn centered_words_are_drawn_in_the_middle() {
    let harness = reading("<p align=\"center\">mid</p>\n\n<p align=\"right\">end</p>\n");
    let rows = 0..300;
    assert!(inked(&harness, 185..215, rows.clone()) > 5);
    assert!(inked(&harness, 370..400, rows.clone()) > 5);
    assert_eq!(inked(&harness, 0..170, rows), 0);
}

fn writing(source: &str) -> Harness<Article> {
    article(Page::Written(Draft::new(source)))
}

fn draft(harness: &Harness<Article>) -> &Draft {
    match &harness.runtime.app().0 {
        Page::Written(draft) => draft,
        Page::Read(..) => unreachable!("在写"),
    }
}

fn press(harness: &mut Harness<Article>, key: Key, text: Option<&str>) {
    harness.send(InputEvent::Key(KeyInput {
        key,
        text: text.map(Into::into),
        modifiers: Modifiers::default(),
    }));
    harness.settle();
}

/// 光标进了一段 HTML，它排出来的几块合成一段原文；出去了又是排好的样子。
#[test]
fn html_shows_its_source_only_while_the_caret_is_in_it() {
    let html = "<div align=\"center\">\n  <h1>Tool</h1>\n  <p>Small <b>and</b> quick</p>\n</div>";
    let source = format!("Before\n\n{html}\n\nAfter\n");
    let mut harness = writing(&source);
    let rendered = ["Before", "Tool", "Small and quick", "After"];
    assert_eq!(texts(&mut harness), rendered);
    let bounds = harness
        .runtime
        .bounds_of::<MarkdownEditor<Article>>(MAIN_WINDOW)[0];
    harness.click(f64::from(bounds.x + 3), f64::from(bounds.y + 6));
    harness.settle();
    assert_eq!(texts(&mut harness), rendered);
    press(&mut harness, Key::Down, None);
    assert_eq!(texts(&mut harness), ["Before", html, "After"]);
    // 里面回车就是换行：插一个空行会把这段 HTML 断开。
    press(&mut harness, Key::End, None);
    press(&mut harness, Key::Enter, None);
    press(&mut harness, Key::Other, Some("<hr>"));
    let changed = html.replace("</h1>\n", "</h1>\n<hr>\n");
    assert_eq!(draft(&harness).text(), source.replace(html, &changed));
    assert_eq!(texts(&mut harness), ["Before", &changed, "After"]);
    for _ in 0..5 {
        press(&mut harness, Key::Down, None);
    }
    assert_eq!(
        texts(&mut harness),
        ["Before", "Tool", "", "Small and quick", "After"]
    );
}

/// 点在排好的字上，光标落在原文里同样的字那里。
#[test]
fn a_click_on_rendered_html_lands_on_the_same_letters_in_its_source() {
    let source = "First\n\n<h2>Title here</h2>\n<p>some words</p>\n";
    let mut harness = writing(source);
    let y = f64::from(top_of(&mut harness, "some words")) + 8.0;
    harness.click(1.0, y);
    harness.settle();
    let caret = draft(&harness).state().edit.cursor();
    assert_eq!(caret, source.find("some words").expect("有"));
}

/// 一点「编辑」，看着的居中标题不翻成标签：光标落在它后面头一段平常的字上。
#[test]
fn editing_starts_after_the_html_on_top() {
    let source = "<h1 align=\"center\">Tool</h1>\n\n<!-- note -->\n\nPlain words\n";
    let started = Draft::new(source).starting_at(&crate::markdown::ReadingPlace::default());
    let at = started.state().edit.cursor();
    assert_eq!(at, source.find("Plain").expect("有"));
}
