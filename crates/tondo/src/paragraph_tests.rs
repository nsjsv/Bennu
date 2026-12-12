//! 多行文字：折行、按位置找字和光标位置互逆、上下挪、选词选行。

use crate::{FontWeight, TextSystem};

const TEXT: &str = "第一行文字有点长，窄的时候会折成好几行。\nSecond line\n\n第四行";

#[test]
fn narrow_paragraphs_wrap_into_more_lines() {
    let mut text = TextSystem::new();
    let wide = text.paragraph(TEXT, 16.0, FontWeight::Regular, Some(2000.0));
    let narrow = text.paragraph(TEXT, 16.0, FontWeight::Regular, Some(120.0));
    // 四行原文（第三行是空行）。
    assert!(
        (wide.height() - 4.0 * wide.line_height()).abs() < 1.0,
        "{}",
        wide.height()
    );
    assert!(narrow.height() > wide.height() + wide.line_height());
    assert!(narrow.width() <= 120.0);
}

#[test]
fn the_caret_and_hit_testing_agree() {
    let mut text = TextSystem::new();
    let paragraph = text.paragraph(TEXT, 16.0, FontWeight::Regular, Some(120.0));
    for byte in [0, 3, 12, TEXT.find("Second").unwrap() + 3, TEXT.len()] {
        let caret = paragraph.caret(byte);
        assert_eq!(
            paragraph.hit(caret.x + 0.5, caret.top + caret.height / 2.0),
            byte,
            "第 {byte} 个字节"
        );
    }
}

#[test]
fn moving_up_and_down_keeps_close_to_the_column() {
    let mut text = TextSystem::new();
    let paragraph = text.paragraph(
        "abcdef\nabcdef\nab",
        16.0,
        FontWeight::Regular,
        Some(2000.0),
    );
    let x = paragraph.caret(3).x;
    assert_eq!(paragraph.vertical(3, 1, x), 7 + 3, "下一行同一列");
    assert_eq!(paragraph.vertical(10, 1, x), 16, "短的一行停在行尾");
    assert_eq!(paragraph.vertical(3, -1, x), 0, "第一行再往上到开头");
}

#[test]
fn words_and_lines_for_double_and_triple_clicks() {
    let mut text = TextSystem::new();
    let paragraph = text.paragraph(
        "hello brave world\nnext",
        16.0,
        FontWeight::Regular,
        Some(2000.0),
    );
    assert_eq!(paragraph.word_at(8), 6..11);
    assert_eq!(paragraph.line_at(8), 0..17);
    assert_eq!(paragraph.line_at(19), 18..22);
}

#[test]
fn a_selection_spans_each_line_it_touches() {
    let mut text = TextSystem::new();
    let paragraph = text.paragraph("abc\ndef\nghi", 16.0, FontWeight::Regular, None);
    let spans = paragraph.spans(1..9);
    assert_eq!(spans.len(), 3, "{spans:?}");
    assert!(spans[1].x == 0 && spans[1].width > 0);
}
