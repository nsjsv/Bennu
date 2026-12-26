//! 文章里的链接：只读的点了就打开，编辑器里光标在它里面时点它是放光标；`#标题` 滚过去；拖着选字不打开。拖进编辑器的
//! 文件写成应用说的样子。

use std::sync::Arc;

use tondo::accesskit::Role;
use tondo::{
    Application, DragOrigin, InputEvent, Modifiers, PointerButton, PointerShape, Transfer,
};

use super::harness::Harness;
use crate::markdown::{markdown_editor, Document, Draft};
use crate::{container, markdown, scroll, App, Element, Tone, WindowId, MAIN_WINDOW};

enum Page {
    Read(Arc<Document>),
    Written(Draft),
}

struct Article {
    page: Page,
    opened: Vec<String>,
}

impl App for Article {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let open = |app: &mut Self, to: &str| app.opened.push(to.to_owned());
        let page: Element<Self> = match &self.page {
            Page::Read(document) => markdown(Arc::clone(document)).on_link(open).into(),
            Page::Written(draft) => markdown_editor(draft)
                .on_link(open)
                .write_files(|files| {
                    let written: Vec<_> = files.iter().map(|file| format!("[{file}]")).collect();
                    written.join("\n")
                })
                .into(),
        };
        container(scroll(page)).background(Tone::Card).into()
    }
}

fn article(page: Page) -> Harness<Article> {
    let app = Article {
        page,
        opened: Vec::new(),
    };
    let mut harness = Harness::new(app, 400, 300);
    harness.settle();
    harness
}

fn reading(source: &str) -> Harness<Article> {
    article(Page::Read(Arc::new(Document::parse(source))))
}

fn writing(source: &str) -> Harness<Article> {
    article(Page::Written(Draft::new(source)))
}

/// 念得到的、写着 `label` 的那一块头一行开头几个字上面。
fn start_of(harness: &mut Harness<Article>, label: &str) -> (f64, f64) {
    let tree = harness.runtime.accessibility_tree(MAIN_WINDOW);
    let block = (tree.nodes.iter()).find(|(_, node)| {
        matches!(node.role(), Role::Heading | Role::Paragraph | Role::Code)
            && node.label().is_some_and(|text| text.starts_with(label))
    });
    let (_, node) = block.unwrap_or_else(|| panic!("没有 {label}"));
    let bounds = node.bounds().expect("每块都有位置");
    (bounds.x0 + 8.0, bounds.y0 + 10.0)
}

fn shape_at(harness: &mut Harness<Article>, (x, y): (f64, f64)) -> PointerShape {
    harness.send(InputEvent::PointerMoved { x, y });
    harness.settle();
    harness.runtime.pointer_shape(MAIN_WINDOW)
}

fn click(harness: &mut Harness<Article>, at: (f64, f64)) {
    harness.click(at.0, at.1);
    harness.settle();
}

fn drag(harness: &mut Harness<Article>, (x, y): (f64, f64), to: f64) {
    let button = PointerButton::Primary;
    harness.send(InputEvent::PointerPressed { x, y, button });
    harness.send(InputEvent::PointerMoved { x: to, y });
    harness.send(InputEvent::PointerReleased { x: to, y, button });
    harness.settle();
}

fn opened(harness: &Harness<Article>) -> &[String] {
    &harness.runtime.app().opened
}

fn draft(harness: &Harness<Article>) -> &Draft {
    match &harness.runtime.app().page {
        Page::Written(draft) => draft,
        Page::Read(_) => panic!("只读的没有草稿"),
    }
}

const LINKED: &str = "First\n\n[Link words](to.md) and others\n\nLast";

#[test]
fn a_click_on_a_link_opens_it_and_a_drag_over_it_selects() {
    for mut harness in [reading(LINKED), writing(LINKED)] {
        let on = start_of(&mut harness, "Link");
        let beside = (on.0 + 100.0, on.1);
        assert_eq!(shape_at(&mut harness, beside), PointerShape::Text);
        assert_eq!(shape_at(&mut harness, on), PointerShape::Pointer);
        click(&mut harness, beside);
        assert!(opened(&harness).is_empty());
        drag(&mut harness, on, on.0 + 40.0);
        assert!(opened(&harness).is_empty());
        // 点别处放下选中的，再点它。
        let last = start_of(&mut harness, "Last");
        click(&mut harness, last);
        click(&mut harness, on);
        assert_eq!(opened(&harness), ["to.md"]);
    }
}

#[test]
fn a_link_being_edited_takes_the_caret_unless_ctrl_is_held() {
    let mut harness = writing(LINKED);
    let on = start_of(&mut harness, "Link");
    click(&mut harness, (on.0 + 130.0, on.1));
    let inside = LINKED.find("words").expect("有这个词");
    draft(&harness).state_mut().edit.place_cursor(inside);
    // 按一下方向键让编辑器知道光标到了链接里。
    harness.send(InputEvent::Key(tondo::KeyInput {
        key: tondo::Key::Right,
        text: None,
        modifiers: Modifiers::default(),
    }));
    harness.settle();
    let on = start_of(&mut harness, "[Link");
    assert_eq!(shape_at(&mut harness, on), PointerShape::Text);
    click(&mut harness, on);
    assert!(opened(&harness).is_empty());
    assert!(draft(&harness).state().edit.cursor() < inside);
    harness.send(InputEvent::Modifiers(Modifiers {
        ctrl: true,
        ..Modifiers::default()
    }));
    // 离得远一点，不和上一下连成双击。
    click(&mut harness, (on.0 + 40.0, on.1));
    assert_eq!(opened(&harness), ["to.md"]);
}

#[test]
fn a_link_to_a_heading_scrolls_it_to_the_top() {
    let filler = "words\n\n".repeat(60);
    let source = format!("First\n\n[Go](#far-away)\n\n{filler}## Far away\n\n{filler}");
    for mut harness in [reading(&source), writing(&source)] {
        let on = start_of(&mut harness, "Go");
        click(&mut harness, on);
        assert!(opened(&harness).is_empty());
        let heading = if matches!(harness.runtime.app().page, Page::Written(_)) {
            // 光标到了标题那行，`#` 露出来了。
            let caret = draft(&harness).state().edit.cursor();
            assert_eq!(caret, source.find("## Far").expect("有这个标题"));
            "## Far"
        } else {
            "Far"
        };
        let (_, top) = start_of(&mut harness, heading);
        assert!((0.0..60.0).contains(&top), "{top}");
    }
}

#[test]
fn a_link_to_a_folded_heading_opens_the_fold() {
    let mut harness = reading(
        "[Go](#inside)\n\n<details><summary>More</summary>\n\n## Inside\n\ntext\n\n</details>",
    );
    let on = start_of(&mut harness, "Go");
    click(&mut harness, on);
    start_of(&mut harness, "Inside");
}

#[test]
fn dropped_files_are_written_as_the_app_says_except_in_code() {
    let source = "Words\n\n```\ncode\n```\n\n| a |\n| - |\n| b |";
    let dropped = |label: Option<&str>| {
        let mut harness = writing(source);
        let (x, y) = match label {
            Some(label) => start_of(&mut harness, label),
            // 表格里的字念成单独的格子，从下面往上数。
            None => {
                let tree = harness.runtime.accessibility_tree(MAIN_WINDOW);
                let table = (tree.nodes.iter()).find(|(_, node)| node.role() == Role::Table);
                let bounds = (table.expect("有表格").1.bounds()).expect("有位置");
                (bounds.x0 + 16.0, bounds.y1 - 12.0)
            }
        };
        harness.send(InputEvent::Dropped {
            x: x - 8.0,
            y,
            transfer: Ok(Transfer::Files(
                vec!["one".to_owned(), "two".to_owned()].into(),
            )),
            origin: DragOrigin::OtherApp,
        });
        harness.settle();
        draft(&harness).text()
    };
    assert_eq!(dropped(Some("Words")), format!("[one]\n[two]{source}"));
    let code = source.replace("code", "one\ntwocode");
    assert_eq!(dropped(Some("code")), code);
    assert_eq!(dropped(None), source.replace("| b", "| [one] [two]b"));
}

#[test]
fn the_line_under_a_link_fades_in_and_out() {
    for mut harness in [reading(LINKED), writing(LINKED)] {
        let on = start_of(&mut harness, "Link");
        let column = |harness: &Harness<Article>| -> Vec<[u8; 4]> {
            let (x, top) = (on.0 as i32, on.1 as i32 - 10);
            (top..top + 30).map(|y| harness.pixel(x, y)).collect()
        };
        let bare = column(&harness);
        harness.send(InputEvent::PointerMoved { x: on.0, y: on.1 });
        harness.frames(3);
        let coming = column(&harness);
        harness.settle();
        let there = column(&harness);
        let line = (0..bare.len()).find(|y| bare[*y] != there[*y]);
        let line = line.expect("画了一道线");
        let between = |shown: [u8; 4]| shown != bare[line] && shown != there[line];
        assert!(between(coming[line]), "{coming:?}");
        harness.send(InputEvent::PointerMoved { x: 390.0, y: on.1 });
        harness.frames(3);
        assert!(between(column(&harness)[line]));
        harness.settle();
        assert_eq!(column(&harness), bare);
    }
}
