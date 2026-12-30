//! 应用在编辑器里标出几处、跳到一处（查找）。

use std::ops::Range;
use std::sync::Arc;

use tondo::Color;

use super::harness::Harness;
use crate::markdown::{markdown_editor, Draft, MarkdownEditor, Marked};
use crate::{column, scroll, App, Element, WindowId, MAIN_WINDOW};

/// 底色用不透明的，画出来是什么颜色一看就知道。
const MARKED: Color = Color::hex(0x00ff00);
const CURRENT: Color = Color::hex(0x0000ff);

struct Searched {
    draft: Draft,
    all: Arc<[Range<usize>]>,
    current: Option<usize>,
}

impl App for Searched {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let marked = Marked {
            all: Arc::clone(&self.all),
            current: self.current,
            tint: |_, current| if current { CURRENT } else { MARKED },
        };
        scroll(column![markdown_editor(&self.draft).marked(marked)]).into()
    }
}

fn searched(source: &str, words: &str) -> Harness<Searched> {
    let all = source.match_indices(words);
    let app = Searched {
        draft: Draft::new(source),
        all: all.map(|(at, _)| at..at + words.len()).collect(),
        current: None,
    };
    let mut harness = Harness::new(app, 420, 300);
    harness.settle();
    harness
}

fn jump(harness: &mut Harness<Searched>, index: usize) {
    harness.change(|app| {
        app.current = Some(index);
        app.draft.select(app.all[index].clone());
    });
    harness.settle();
}

/// 画成 `color` 的那一片从上到下、从左到右占哪里；没有就是 `None`。
fn painted(harness: &Harness<Searched>, color: Color) -> Option<(Range<i32>, Range<i32>)> {
    let wanted = harness.on_window(color);
    let points = (0..300).flat_map(|y| (0..420).map(move |x| (x, y)));
    let points: Vec<_> = points
        .filter(|(x, y)| harness.pixel(*x, *y) == wanted)
        .collect();
    let across = points.iter().map(|(x, _)| *x);
    let down = points.iter().map(|(_, y)| *y);
    Some((
        across.clone().min()?..across.max()? + 1,
        down.clone().min()?..down.max()? + 1,
    ))
}

#[test]
fn marks_sit_behind_the_words_they_stand_for() {
    // 渲染好的块里 `**` 不占地方：标的是看得见的那几个字，不是往右偏四个字节。
    let plain = searched("top\n\nsome bold needle here", "needle");
    let marked = searched("top\n\nsome **bold** needle here", "needle");
    let (plain, _) = painted(&plain, MARKED).unwrap();
    let (marked, _) = painted(&marked, MARKED).unwrap();
    assert!((marked.len() as i32 - plain.len() as i32).abs() <= 2);
    // 粗体比平常的宽一点。
    let wider = marked.start - plain.start;
    assert!((0..8).contains(&wider), "{marked:?} {plain:?}");
}

#[test]
fn jumping_to_a_match_scrolls_it_into_sight() {
    let source = format!("start needle\n\n{}needle end", "words\n\n".repeat(200));
    let mut harness = searched(&source, "needle");
    assert!(painted(&harness, MARKED).is_some(), "头一处就在眼前");
    assert!(painted(&harness, CURRENT).is_none());
    jump(&mut harness, 1);
    let top = harness
        .runtime
        .bounds_of::<MarkdownEditor<Searched>>(MAIN_WINDOW)[0]
        .y;
    assert!(top < -1000, "滚过去了：{top}");
    assert_eq!(
        harness.runtime.app().draft.selection(),
        source.len() - 10..source.len() - 4
    );
    jump(&mut harness, 0);
    let top = harness
        .runtime
        .bounds_of::<MarkdownEditor<Searched>>(MAIN_WINDOW)[0]
        .y;
    assert!(top >= -20, "又滚回来：{top}");
}

/// 几万行都在一块里、行行都有匹配：每一帧只算露着的那几行（从头算过来，这一条要跑好几分钟）。
#[test]
fn a_block_of_thousands_of_matches_marks_the_rows_in_sight() {
    let table = "| needle | b |\n| - | - |\n".to_owned() + &"| needle | c |\n".repeat(300);
    let code = format!("```\n{}```", "a needle\n\nneedle\n".repeat(2000));
    for source in [code, table] {
        let mut harness = searched(&format!("top\n\n{source}\n\nend"), "needle");
        for part in [0, 2, 4] {
            let last = harness.runtime.app().all.len() - 1;
            jump(&mut harness, last * part / 4);
            assert!(shows_current(&harness), "第 {part}/4 处");
            let (_, down) = painted(&harness, MARKED).unwrap();
            assert!(down.len() > 150, "上下别的几处也垫着：{down:?}");
        }
    }
}

#[test]
fn a_match_in_hidden_markup_shows_once_jumped_to() {
    let source = "top\n\na [link](https://needle.org) there\n\n<div align=\"needle\">\nin\n</div>";
    let mut harness = searched(source, "needle");
    assert!(painted(&harness, MARKED).is_none(), "藏着的画不出来");
    for index in 0..2 {
        jump(&mut harness, index);
        assert!(shows_current(&harness), "第 {index} 处跟着原文露出来");
    }
}

/// 跳到的那一块换成原文样子时从头淡入：淡得完，不停在看不见的那一帧。
#[test]
fn the_block_jumped_into_fades_in_to_the_end() {
    let source = "| name | about |\n| - | - |\n| pear | needle |\n\nend";
    let mut harness = searched(source, "needle");
    harness.change(|app| app.draft.select(source.len()..source.len()));
    harness.settle();
    jump(&mut harness, 0);
    let tree = harness.tree();
    let id = tree.collect(|widget| widget.as_any().is::<MarkdownEditor<Searched>>())[0];
    let editor = tree.widget(id).as_any();
    let editor = editor.downcast_ref::<MarkdownEditor<Searched>>();
    assert_eq!(editor.expect("刚按类型找到").probe().progress, 1.0);
}

/// 当前那处的底色在，上面还盖着选中的颜色，所以比的是「偏蓝」。
fn shows_current(harness: &Harness<Searched>) -> bool {
    (0..300).any(|y| {
        (0..420).any(|x| {
            let [red, green, blue, _] = harness.pixel(x, y);
            i32::from(blue) - i32::from(red.max(green)) > 60
        })
    })
}
