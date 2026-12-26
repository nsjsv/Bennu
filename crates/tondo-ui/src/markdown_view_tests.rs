//! Markdown 的画法和表格：一整篇滚动、变窄时逐帧核对（见 [`super::harness`]）；每种块都在、标题有级别；换一篇时
//! 跟着换；跨块选字、复制；太宽的表格折行。表格控件（`table`）每列一样宽、按列对齐，太宽时横着滚，竖着的滚轮照样
//! 滚外面的页。

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use tondo::accesskit::Role;
use tondo::{
    Application, Axis, InputEvent, Key, KeyInput, Modifiers, PointerButton, Rect, ScrollDelta, Size,
};

use super::harness::Harness;
use crate::markdown::{Document, MarkdownView};
use crate::{
    column, container, markdown, paragraph, scroll, space, table, Align, App, Element, Length,
    TextBlock, Tone, WindowId, MAIN_WINDOW,
};

const SAMPLE: &str = "# Title\n\n\
Some **bold**, *italic*, `code`, ~~gone~~ and [a link](https://x.y). 中文*斜体*也有。\n\n\
## Lists\n\n- one\n  - nested\n- [x] done\n- [ ] todo\n\n1. first\n2. second\n\n\
> quoted text\n> > nested quote\n\n\
```rust\nfn main() {\n    println!(\"hi\"); // greet\n}\n```\n\n\
| Name | Size | Kind |\n| :- | -: | :-: |\n| a.txt | 1 KB | text |\n| photo-with-a-long-name.jpg | 2 MB | image |\n\n\
---\n\nThe end.\n";

struct Reader {
    document: Arc<Document>,
}

impl App for Reader {
    fn view(&self, _window: WindowId) -> Element<Self> {
        container(scroll(
            column![markdown(Arc::clone(&self.document))].padding(16),
        ))
        .background(Tone::Card)
        .into()
    }
}

fn reader(source: &str, width: u32, height: u32) -> Harness<Reader> {
    let mut harness = Harness::new(
        Reader {
            document: Arc::new(Document::parse(source)),
        },
        width,
        height,
    );
    harness.settle();
    harness
}

fn resize<A: App>(harness: &mut Harness<A>, width: u32, height: u32) {
    harness
        .runtime
        .configure(MAIN_WINDOW, Size { width, height }, 1.0);
    harness.resize(width, height);
    harness.settle();
}

/// 读屏软件看到的 Markdown 那几块：（角色、字、标题的级别、范围）。
fn parts<A: App>(harness: &mut Harness<A>) -> Vec<(Role, String, Option<usize>, Rect)> {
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
        .map(|(_, node)| {
            let bounds = node.bounds().expect("每块都有位置");
            let rect = Rect::from_edges(
                bounds.x0 as i32,
                bounds.y0 as i32,
                bounds.x1 as i32,
                bounds.y1 as i32,
            );
            (
                node.role(),
                node.label().unwrap_or_default().to_owned(),
                node.level(),
                rect,
            )
        })
        .collect()
}

fn texts<A: App>(harness: &mut Harness<A>) -> Vec<String> {
    parts(harness)
        .into_iter()
        .map(|(_, text, _, _)| text)
        .collect()
}

/// 树上能选的段落（表格控件的格子），按出现的先后：（字，范围）。
fn blocks<A: App>(harness: &Harness<A>) -> Vec<(String, Rect)> {
    let tree = harness.tree();
    tree.collect(|widget| widget.as_any().is::<TextBlock>())
        .into_iter()
        .map(|id| {
            let block = tree
                .widget(id)
                .as_any()
                .downcast_ref::<TextBlock>()
                .expect("刚按类型找到");
            (block.content().to_owned(), tree.bounds(id))
        })
        .collect()
}

/// Markdown 那个控件选中的字。
fn selection<A: App>(harness: &Harness<A>) -> String {
    let tree = harness.tree();
    let id = tree.collect(|widget| crate::markdown::selected_text(widget).is_some())[0];
    crate::markdown::selected_text(tree.widget(id)).expect("刚按类型找到")
}

#[test]
fn a_whole_document_repaints_cleanly_while_scrolling_and_narrowing() {
    let mut harness = reader(SAMPLE, 420, 300);
    for _ in 0..8 {
        harness.wheel(200.0, 150.0, 1.0);
        harness.settle();
    }
    resize(&mut harness, 240, 300);
    for _ in 0..8 {
        harness.wheel(120.0, 150.0, -1.0);
        harness.settle();
    }
}

#[test]
fn every_block_kind_shows_its_text() {
    let mut harness = reader(SAMPLE, 420, 300);
    let parts = parts(&mut harness);
    let heading = |text: &str| {
        parts
            .iter()
            .find(|(_, shown, _, _)| shown == text)
            .map(|(role, _, level, _)| (*role, *level))
    };
    assert_eq!(heading("Title"), Some((Role::Heading, Some(1))));
    assert_eq!(heading("Lists"), Some((Role::Heading, Some(2))));
    let texts: Vec<&str> = parts.iter().map(|(_, text, _, _)| text.as_str()).collect();
    for wanted in ["nested", "todo", "second", "nested quote", "The end."] {
        assert!(texts.contains(&wanted), "缺了「{wanted}」：{texts:?}");
    }
    assert!(
        texts.iter().any(|text| text.starts_with("fn main()")),
        "代码块"
    );
    assert!(
        texts
            .iter()
            .any(|text| text.contains("photo-with-a-long-name.jpg\t2 MB")),
        "表格的格子按行连起来：{texts:?}"
    );
    // 一块在一块下面，不叠着。
    let rects: Vec<Rect> = parts.iter().map(|(_, _, _, rect)| *rect).collect();
    assert!(rects.windows(2).all(|pair| pair[0].bottom() <= pair[1].y));
}

#[test]
fn a_new_document_replaces_the_old_one() {
    let mut harness = reader("# First\n", 300, 200);
    harness.change(|app| app.document = Arc::new(Document::parse("# Second\n")));
    harness.settle();
    assert_eq!(texts(&mut harness), ["Second"]);
}

/// 从第一段按住拖到第三段：选中跨了三块，复制出来块和块之间一个换行；Ctrl+A 全选整篇。
#[test]
fn a_selection_runs_across_blocks_and_copies_as_plain_text() {
    let mut harness = reader("One **two**\n\n# Three\n\n- four `five`\n", 360, 240);
    let parts = parts(&mut harness);
    let (first, last) = (parts[0].3, parts[2].3);
    let (x, y) = (f64::from(first.x + 1), f64::from(first.y + 4));
    harness.send(InputEvent::PointerMoved { x, y });
    harness.send(InputEvent::PointerPressed {
        x,
        y,
        button: PointerButton::Primary,
    });
    harness.send(InputEvent::PointerMoved {
        x: f64::from(last.right() + 40),
        y: f64::from(last.y + 4),
    });
    harness.send(InputEvent::PointerReleased {
        x: f64::from(last.right() + 40),
        y: f64::from(last.y + 4),
        button: PointerButton::Primary,
    });
    harness.settle();
    assert_eq!(selection(&harness), "One two\nThree\nfour five");
    harness.send(InputEvent::Key(KeyInput {
        key: Key::Other,
        text: Some("a".into()),
        modifiers: Modifiers {
            ctrl: true,
            ..Modifiers::default()
        },
    }));
    harness.settle();
    assert_eq!(selection(&harness), "One two\nThree\nfour five");
}

/// 表格比给的地方宽：每列至少留几个字宽，格子里的字折行，表格不出界。
#[test]
fn a_wide_table_wraps_its_cells_instead_of_running_off_the_page() {
    let source = "| a | b | c |\n| - | - | - |\n| one two three four five six | seven eight nine ten eleven | twelve thirteen fourteen |\n";
    let mut harness = reader(source, 260, 300);
    let table = parts(&mut harness)
        .into_iter()
        .find(|(role, ..)| *role == Role::Table)
        .expect("有表格")
        .3;
    assert!(table.right() <= 260 - 16, "表格没出界：{table:?}");
    let narrow_line = 13.5 * 1.35 * 2.0;
    assert!(
        table.height as f32 > narrow_line * 2.0,
        "格子折了行：{table:?}"
    );
}

/// 一张两列的表放在比它窄的页里，下面垫一块高的，页能竖着滚。
struct Sheet;

impl App for Sheet {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let cell = |text: &str| -> Element<Self> { paragraph(text).width(Length::Hug).into() };
        let rows = vec![
            vec![cell("a"), cell("1")],
            vec![cell("a-much-longer-name.txt"), cell("22")],
        ];
        scroll(column![
            table(vec![cell("Name"), cell("Size")], rows).align(vec![Align::Start, Align::End]),
            space(0.0, 600.0),
        ])
        .into()
    }
}

#[test]
fn table_columns_line_up_and_a_wide_table_scrolls_sideways() {
    let mut harness = Harness::new(Sheet, 160, 200);
    harness.settle();
    let at = |harness: &Harness<Sheet>, wanted: &str| {
        blocks(harness)
            .into_iter()
            .find(|(text, _)| text == wanted)
            .map(|(_, rect)| rect)
            .expect("有这一格")
    };
    let (name, short, long) = (
        at(&harness, "Name"),
        at(&harness, "a"),
        at(&harness, "a-much-longer-name.txt"),
    );
    assert!(name.x == short.x && short.x == long.x, "第一列靠左对齐");
    let (size, one, two) = (at(&harness, "Size"), at(&harness, "1"), at(&harness, "22"));
    assert!(
        size.right() == one.right() && one.right() == two.right(),
        "第二列靠右对齐"
    );
    assert!(size.x > long.right(), "第二列从第一列最宽的那格右边开始");

    // 横着滚：表格里的格子一起往左挪，页不动。
    harness.send(InputEvent::Scroll {
        x: 40.0,
        y: f64::from(name.y + 4),
        axis: Axis::Horizontal,
        delta: ScrollDelta::Steps(1.0),
    });
    harness.settle();
    let moved = at(&harness, "Name");
    assert!(
        moved.x < name.x && moved.y == name.y,
        "表格横着滚了：{name:?} → {moved:?}"
    );

    // 竖着滚轮在表格上照样滚外面的页。
    harness.wheel(40.0, f64::from(name.y + 4), 1.0);
    harness.settle();
    assert!(at(&harness, "Name").y < name.y, "页往上滚了");
}

#[test]
fn a_formatted_paragraph_selects_and_copies_as_plain_text() {
    let mut harness = reader("Some **bold** and `code` here\n", 360, 120);
    let rect = parts(&mut harness)[0].3;
    harness.click(f64::from(rect.x + 4), f64::from(rect.y + 4));
    harness.send(InputEvent::Key(KeyInput {
        key: Key::Other,
        text: Some("a".into()),
        modifiers: Modifiers {
            ctrl: true,
            ..Modifiers::default()
        },
    }));
    harness.settle();
    assert_eq!(selection(&harness), "Some bold and code here");
}

/// Markdown 里双击选词：底色从按下的地方往两边展开再停稳；接着按住拖到下一块，结尾那道边跟着滑过去。
#[test]
fn a_markdown_selection_spreads_and_its_ends_slide() {
    let mut harness = reader(
        "Tondo draws every pixel\n\nSecond paragraph here\n",
        360,
        200,
    );
    let parts = parts(&mut harness);
    let (first, second) = (parts[0].3, parts[1].3);
    let edges = |harness: &Harness<Reader>| {
        let tree = harness.tree();
        let id = tree.collect(|widget| crate::markdown::selected_text(widget).is_some())[0];
        crate::markdown::selection_edges(tree.widget(id)).expect("是 Markdown")
    };
    let (x, y) = (f64::from(first.x + 60), f64::from(first.y + 6));
    harness.click(x, y);
    harness.click(x, y);
    harness.frames(1);
    let [(start, start_target), (end, end_target)] = edges(&harness).expect("选上了");
    assert!(start > start_target && end < end_target, "还在展开");
    harness.settle();
    let [(start, start_target), (end, end_target)] = edges(&harness).expect("选上了");
    assert_eq!((start, end), (start_target, end_target));
    assert_eq!(selection(&harness), "draws");
    // 重新按下、拖到第二块的末尾：结尾那道边滑过去。
    harness.now += std::time::Duration::from_secs(1);
    harness.send(InputEvent::PointerPressed {
        x,
        y,
        button: PointerButton::Primary,
    });
    harness.send(InputEvent::PointerMoved {
        x: f64::from(second.right() + 20),
        y: f64::from(second.y + 6),
    });
    harness.frames(1);
    let [_, (end, end_target)] = edges(&harness).expect("选上了");
    assert!(end != end_target, "结尾那道边还在滑：{end}→{end_target}");
    harness.send(InputEvent::PointerReleased {
        x: f64::from(second.right() + 20),
        y: f64::from(second.y + 6),
        button: PointerButton::Primary,
    });
    harness.settle();
    assert!(selection(&harness).ends_with("paragraph here"));
}

/// 键盘交给了文章：它比一屏高，已经占满了这一屏，不为了露出末尾滚到底。
#[test]
fn an_article_taller_than_the_page_is_not_scrolled_when_it_takes_the_keyboard() {
    struct Previewed(Arc<Document>, Rc<Cell<bool>>);
    impl App for Previewed {
        fn view(&self, _window: WindowId) -> Element<Self> {
            let article = Element::from(markdown(Arc::clone(&self.0)));
            scroll(column![article.keyboard_target()].padding(4)).into()
        }

        fn take_keyboard(&mut self, _window: WindowId) -> bool {
            self.1.take()
        }
    }
    let document = Arc::new(Document::parse(&"\n\nwords".repeat(12)));
    for scrolled in [0.0, 2.0] {
        let wants = Rc::new(Cell::new(false));
        let app = Previewed(Arc::clone(&document), Rc::clone(&wants));
        let mut harness = Harness::new(app, 400, 200);
        harness.settle();
        harness.wheel(200.0, 100.0, scrolled);
        harness.settle();
        let article = |harness: &Harness<Previewed>| {
            harness
                .runtime
                .bounds_of::<MarkdownView<Previewed>>(MAIN_WINDOW)[0]
        };
        let before = article(&harness);
        assert!(before.height > 300 && before.bottom() > 210, "{before:?}");
        harness.send(InputEvent::Key(KeyInput {
            key: Key::Function(5),
            text: None,
            modifiers: Modifiers::default(),
        }));
        wants.set(true);
        let mut requests = tondo::WindowRequests::default();
        harness.runtime.window_requests(MAIN_WINDOW, &mut requests);
        harness.frames(60);
        assert_eq!(article(&harness), before, "滚了 {scrolled} 格");
    }
}
