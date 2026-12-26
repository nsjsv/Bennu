//! 解析好的块怎么切成分截的字：行内格式、代码记号、标题的字号；光标所在那块照原文排时符号淡、别的照格式。

use super::super::document::Document;
use super::*;

/// `text` 里 `needle` 开头那个字所在的截。
fn style_at(text: &str, styles: &[SpanStyle], needle: &str) -> SpanStyle {
    let at = text.find(needle).expect("有这几个字");
    *styles
        .iter()
        .find(|style| style.end > at)
        .expect("截盖住整段字")
}

fn first_inline(document: &Document) -> &Inline {
    match &document.blocks()[0] {
        Block::Text { content, .. } => &content.inline,
        _ => panic!("一段字"),
    }
}

#[test]
fn inline_formats_become_span_styles() {
    let document = Document::parse("Plain **bold** *it* `code` ~~gone~~ [link](https://x.y)\n");
    let inline = first_inline(&document);
    let (text, styles) = (&inline.text, inline_styles(inline, None));
    assert_eq!(styles.last().map(|style| style.end), Some(text.len()));
    let plain = style_at(text, &styles, "Plain");
    assert_eq!(
        plain,
        SpanStyle {
            end: plain.end,
            ..SpanStyle::default()
        }
    );
    assert_eq!(
        style_at(text, &styles, "bold").weight,
        Some(FontWeight::Bold)
    );
    assert!(style_at(text, &styles, "it").italic);
    let code = style_at(text, &styles, "code");
    assert!(code.monospace && code.background == Some(Tone::High));
    assert!(style_at(text, &styles, "gone").strike);
    assert_eq!(
        style_at(text, &styles, "link").tone,
        Some(Tone::Syntax(TokenKind::Link))
    );
}

#[test]
fn headings_and_header_cells_are_heavier_and_bold_stays_bolder() {
    let document = Document::parse("## Some **strong** words\n");
    let Block::Text {
        kind: TextKind::Heading(level),
        content,
        ..
    } = &document.blocks()[0]
    else {
        panic!("一个标题");
    };
    assert_eq!(heading_size(*level), TextSize::Headline);
    let text = &content.inline.text;
    let styles = inline_styles(&content.inline, Some(FontWeight::Semibold));
    assert_eq!(
        style_at(text, &styles, "Some").weight,
        Some(FontWeight::Semibold)
    );
    assert_eq!(
        style_at(text, &styles, "strong").weight,
        Some(FontWeight::Bold)
    );
}

#[test]
fn code_blocks_are_monospace_end_to_end_and_tokens_take_their_colors() {
    let document = Document::parse("```rust\nfn main() {}\n// done\n```\n");
    let Block::Code { content, lines, .. } = &document.blocks()[0] else {
        panic!("一个代码块");
    };
    let text = &content.inline.text;
    let styles = code_styles(text, lines);
    assert_eq!(
        styles.last().map(|style| style.end),
        Some(text.len()),
        "记号之间、行和行之间一个字不少"
    );
    assert!(styles.iter().all(|style| style.monospace));
    assert_eq!(
        style_at(text, &styles, "fn").tone,
        Some(Tone::Syntax(TokenKind::Keyword))
    );
    assert_eq!(
        style_at(text, &styles, "// done").tone,
        Some(Tone::Syntax(TokenKind::Comment))
    );
}

#[test]
fn code_and_tables_shown_as_source_are_monospace_with_faint_fences_and_pipes() {
    let source = "```rust\nfn x() {}\n```";
    let document = Document::parse(source);
    let look = source_look(Some(&document.blocks()[0]), source, None);
    assert!(look.panel && look.styles.iter().all(|style| style.monospace));
    assert_eq!(
        style_at(source, &look.styles, "```rust").tone,
        Some(Tone::Faint)
    );
    assert_eq!(
        style_at(source, &look.styles, "fn").tone,
        Some(Tone::Syntax(TokenKind::Keyword))
    );

    let source = "| a | b |\n|---|---|\n| 1 | 2 |";
    let document = Document::parse(source);
    let look = source_look(Some(&document.blocks()[0]), source, None);
    assert!(look.styles.iter().all(|style| style.monospace));
    assert_eq!(
        style_at(source, &look.styles, "| a").tone,
        Some(Tone::Faint)
    );
    assert_eq!(
        style_at(source, &look.styles, "a |").weight,
        Some(FontWeight::Semibold)
    );
    assert_eq!(
        style_at(source, &look.styles, "|---").tone,
        Some(Tone::Faint)
    );
    assert_eq!(style_at(source, &look.styles, "1").tone, None);
}

/// 第一块（一段字）藏了符号的样子：光标在原文第 `caret` 个字节（`None` 是不在这一块）。
fn live(source: &str, caret: Option<usize>) -> LiveLook {
    let document = Document::parse(source);
    let Block::Text { kind, content, .. } = &document.blocks()[0] else {
        panic!("一段字");
    };
    live_look(*kind, &content.inline, source, caret, None)
}

#[test]
fn only_the_inline_markup_around_the_caret_shows() {
    let source = "Some **bold**, `code` and [a link](https://x.y) here";
    assert_eq!(live(source, None).text, "Some bold, code and a link here");
    assert_eq!(
        live(source, Some(0)).text,
        "Some bold, code and a link here",
        "光标在普通字上"
    );
    assert_eq!(
        live(source, Some(7)).text,
        "Some **bold**, code and a link here",
        "光标在粗体里"
    );
    assert_eq!(
        live(source, Some(5)).text,
        "Some **bold**, code and a link here",
        "挨着粗体开头也露"
    );
    assert_eq!(
        live(source, Some(16)).text,
        "Some bold, `code` and a link here"
    );
    assert_eq!(
        live(source, Some(28)).text,
        "Some bold, code and [a link](https://x.y) here"
    );
    let look = live(source, Some(7));
    assert_eq!(
        style_at(&look.text, &look.styles, "**b").tone,
        Some(Tone::Faint)
    );
    assert_eq!(
        style_at(&look.text, &look.styles, "bold").weight,
        Some(FontWeight::Bold)
    );
}

#[test]
fn nested_formats_show_only_the_marks_of_those_the_caret_is_in() {
    let source = "**a *b* c**";
    assert_eq!(live(source, Some(3)).text, "**a b c**", "在粗体里、斜体外");
    assert_eq!(live(source, Some(5)).text, "**a *b* c**", "两个都在");
}

#[test]
fn heading_and_quote_marks_show_on_the_caret_line_and_an_underline_folds_away() {
    assert_eq!(live("## Title ##", None).text, "Title");
    assert_eq!(live("## Title ##", Some(5)).text, "## Title ##");
    assert_eq!(
        live("Title\n=====", None).text,
        "Title",
        "setext 的下划线连换行一起藏"
    );
    assert_eq!(live("Title\n=====", Some(8)).text, "Title\n=====");
    assert_eq!(live("> one\n> two", None).text, "one\ntwo");
    assert_eq!(
        live("> one\n> two", Some(8)).text,
        "one\n> two",
        "只露光标那一行的 >"
    );
}

#[test]
fn a_list_marker_shows_only_when_the_caret_is_in_it() {
    let shown = |source, caret| {
        let look = live(source, caret);
        (look.text, look.raw_marker)
    };
    let drawn = |text: &str| (text.to_owned(), None);
    let written = |text: &str, marker| (text.to_owned(), Some(marker));
    assert_eq!(shown("- [ ] task", None), drawn("task"));
    assert_eq!(shown("- [ ] task", Some(8)), drawn("task"), "光标在字中间");
    assert_eq!(shown("- [ ] task", Some(6)), drawn("task"), "在字前面");
    assert_eq!(shown("- [ ] task", Some(5)), written("- [ ] task", 6));
    assert_eq!(shown("- [ ] ", Some(6)), drawn(""), "空的一项");
    assert_eq!(shown("- [ ]", Some(5)), written("- [ ]", 5), "还没打完");
    assert_eq!(shown("1.", Some(2)), written("1.", 2));
}

#[test]
fn a_click_on_an_empty_item_lands_behind_its_marker() {
    let look = live("- ", None);
    assert_eq!((look.map.source(0), look.map.shown(2)), (2, 0));
}

#[test]
fn the_live_map_turns_shown_bytes_back_into_the_source_and_back() {
    let source = "a **bold** b";
    let look = live(source, None);
    assert_eq!(look.text, "a bold b");
    // 两截交界处算后一截的开头：藏着的符号后面。
    for (shown, at) in [(0, 0), (2, 4), (5, 7), (6, 10), (7, 11), (8, 12)] {
        assert_eq!(look.map.source(shown), at, "显示的第 {shown} 个");
    }
    for (at, shown) in [
        (0, 0),
        (2, 2),
        (3, 2),
        (4, 2),
        (8, 6),
        (9, 6),
        (10, 6),
        (12, 8),
    ] {
        assert_eq!(look.map.shown(at), shown, "原文第 {at} 个");
    }
}

#[test]
fn text_being_composed_sits_at_the_caret_with_the_plain_look() {
    let source = "x **bold** y";
    let document = Document::parse(source);
    let Block::Text { kind, content, .. } = &document.blocks()[0] else {
        panic!("一段字");
    };
    let look = live_look(*kind, &content.inline, source, Some(6), Some("拼"));
    assert_eq!(look.text, "x **bo拼ld** y");
    let composing = style_at(&look.text, &look.styles, "拼");
    assert_eq!((composing.weight, composing.tone), (None, None));
    assert_eq!(
        style_at(&look.text, &look.styles, "ld").weight,
        Some(FontWeight::Bold)
    );
    let look = source_look(None, "", Some((0, "pin")));
    assert_eq!(look.text, "pin");
    assert_eq!(look.styles.len(), 1);
}
