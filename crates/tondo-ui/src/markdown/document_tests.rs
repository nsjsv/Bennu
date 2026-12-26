use super::*;

fn text_blocks(rendered: &Document) -> Vec<(TextKind, Option<ListMarker>, &str)> {
    rendered
        .blocks()
        .iter()
        .filter_map(|block| match block {
            Block::Text {
                kind,
                marker,
                content,
            } => Some((*kind, *marker, content.inline.text.as_str())),
            _ => None,
        })
        .collect()
}

#[test]
fn headings_lists_and_quotes_keep_their_kind_and_markers() {
    let rendered = Document::parse("# Title\n\n- [x] done\n- next\n\n3. third\n\n> quoted\n");
    let item = |behind, text| (TextKind::ListItem { depth: 0, behind }, Some(behind), text);
    assert_eq!(
        text_blocks(&rendered),
        vec![
            (TextKind::Heading(1), None, "Title"),
            item(ListMarker::Task { done: true }, "done"),
            item(ListMarker::Bullet, "next"),
            item(ListMarker::Ordered(3), "third"),
            (TextKind::Quote { depth: 1 }, None, "quoted"),
        ]
    );
}

#[test]
fn every_paragraph_of_an_item_knows_the_marker_it_stands_behind() {
    let rendered = Document::parse("9. one\n\n   more\n\n   - [ ] task\n\n     more\n\n   last\n");
    let behind: Vec<_> = (text_blocks(&rendered).into_iter())
        .map(|(kind, marker, _)| match kind {
            TextKind::ListItem { depth, behind } => (depth, behind, marker.is_some()),
            other => panic!("{other:?}"),
        })
        .collect();
    let (nine, task) = (ListMarker::Ordered(9), ListMarker::Task { done: false });
    assert_eq!(
        behind,
        [
            (0, nine, true),
            (0, nine, false),
            (1, task, true),
            (1, task, false),
            (0, nine, false),
        ]
    );
}

#[test]
fn inline_formatting_is_kept_without_markup_characters() {
    let rendered = Document::parse("Plain **bold *both*** `code` ~~gone~~ [link](https://x.y)\n");
    let Block::Text { content, .. } = &rendered.blocks()[0] else {
        panic!("a paragraph");
    };
    assert_eq!(content.inline.text, "Plain bold both code gone link");
    let styles: Vec<(&str, InlineStyle)> = content
        .inline
        .styled_ranges()
        .map(|(range, style)| (&content.inline.text[range], style))
        .collect();
    let style_of = |needle: &str| {
        styles
            .iter()
            .find(|(text, _)| text.contains(needle))
            .map(|(_, style)| *style)
            .expect("styled")
    };
    assert!(style_of("bold").bold && !style_of("bold").italic);
    assert!(style_of("both").bold && style_of("both").italic);
    assert!(style_of("code").code);
    assert!(style_of("gone").strike);
    assert!(style_of("link").link);
    assert_eq!(style_of("Plain"), InlineStyle::default());
}

#[test]
fn tables_keep_alignment_header_and_cells_as_units() {
    let rendered = Document::parse("| Name | **Size** |\n| :- | -: |\n| a | 1 |\n| b `c` | 22 |\n");
    let Block::Table {
        alignments,
        header,
        rows,
    } = &rendered.blocks()[0]
    else {
        panic!("a table");
    };
    assert_eq!(alignments, &vec![Align::Start, Align::End]);
    let texts = |cells: &[Unit]| -> Vec<String> {
        cells.iter().map(|cell| cell.inline.text.clone()).collect()
    };
    assert_eq!(texts(header), ["Name", "Size"]);
    assert!(header[1].inline.runs.iter().all(|(_, style)| style.bold));
    assert_eq!(texts(&rows[0]), ["a", "1"]);
    assert_eq!(texts(&rows[1]), ["b c", "22"]);
    // 每个单元格是一个能搜的单元，都在这张表这一块里。
    let units: Vec<usize> = rendered.units().map(|unit| unit.unit).collect();
    assert_eq!(units, (0..6).collect::<Vec<_>>());
    assert!((0..6).all(|unit| rendered.block_of_unit(unit) == Some(0)));
}

#[test]
fn fenced_code_is_highlighted_only_when_the_language_is_known() {
    let rendered = Document::parse(
        "```rust\nfn main() {\n    // hi\n}\n```\n\n```\nplain text\n```\n\n```nonsense-lang\nx\n```\n",
    );
    let code: Vec<(&Option<String>, &Vec<CodeLine>, &str)> = rendered
        .blocks()
        .iter()
        .filter_map(|block| match block {
            Block::Code {
                language,
                content,
                lines,
            } => Some((language, lines, content.inline.text.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(code.len(), 3);
    let (language, lines, text) = code[0];
    assert_eq!(language.as_deref(), Some("rust"));
    assert_eq!(lines.len(), 3);
    assert_eq!(&text[lines[1].range.clone()], "    // hi");
    assert!(lines[0]
        .tokens
        .iter()
        .any(|token| token.kind == crate::highlight::TokenKind::Keyword));
    assert!(lines[1]
        .tokens
        .iter()
        .any(|token| token.kind == crate::highlight::TokenKind::Comment));
    assert!(code[1].1.iter().all(|line| line.tokens.is_empty()));
    assert!(code[2].1.iter().all(|line| line.tokens.is_empty()));
}

#[test]
fn units_follow_document_order() {
    let rendered = Document::parse("one\n\n---\n\n```\ntwo\n```\n\n- three\n");
    let texts: Vec<&str> = rendered
        .units()
        .map(|unit| unit.inline.text.as_str())
        .collect();
    assert_eq!(texts, ["one", "two", "three"]);
    assert_eq!(rendered.block_of_unit(1), Some(2));
}

/// 手动跑的测量：`... measure_markdown_parse -- --ignored --nocapture`。约 2 MB 的
/// Markdown（正文、列表、表格、Rust 代码块混排）解析加代码块高亮的耗时。
#[test]
#[ignore]
fn measure_markdown_parse() {
    let unit = "## Section\n\nSome **bold** text with `code` and a [link](https://example.com).\n\n- item one\n- item two\n\n| a | b |\n| - | - |\n| 1 | 2 |\n\n```rust\nfn main() {\n    let x = 42; // answer\n}\n```\n\n";
    let source = unit.repeat(2 * 1024 * 1024 / unit.len());
    let started = std::time::Instant::now();
    let rendered = Document::parse(&source);
    println!(
        "{} bytes, {} blocks: {:?}",
        source.len(),
        rendered.blocks().len(),
        started.elapsed()
    );
}

#[test]
fn shown_text_maps_back_to_the_source_around_the_markup() {
    let source = "Plain **bold** `code` &amp; x\n";
    let document = Document::parse(source);
    let Block::Text { content, .. } = &document.blocks()[0] else {
        panic!("一段正文");
    };
    let inline = &content.inline;
    assert_eq!(inline.text, "Plain bold code & x");
    let shown = |needle: &str| inline.text.find(needle).expect("有这几个字");
    let source_of = |needle: &str| source.find(needle).expect("原文里有");
    // 照原文显示的字一一对应，符号跳过。
    assert_eq!(inline.source_at(shown("bold")), source_of("bold"));
    assert_eq!(inline.source_at(shown("code")), source_of("code"));
    assert_eq!(inline.shown_at(source_of("bold") + 2), shown("bold") + 2);
    // 落在符号里的算到后面最近的字前面。
    assert_eq!(inline.shown_at(source_of("**bold")), shown("bold"));
    // 实体：渲染的一个字对应原文一整截，只认两头。
    assert_eq!(inline.source_at(shown("&")), source_of("&amp;"));
    assert_eq!(inline.source_at(shown("&") + 1), source_of("&amp;") + 5);
}

#[test]
fn every_block_knows_the_whole_lines_it_takes() {
    let source = "# Title\n\nOne\ntwo\n\n- a\n  - b\n- [ ] \n\n> q\n\n```rust\nfn x() {}\n```\n\n| a | b |\n| - | - |\n| 1 | 2 |\n\n---\n";
    let document = Document::parse(source);
    let lines: Vec<&str> = (0..document.blocks().len())
        .map(|block| &source[document.lines(block)])
        .collect();
    assert_eq!(
        lines,
        [
            "# Title",
            "One\ntwo",
            "- a",
            "  - b",
            "- [ ] ",
            "> q",
            "```rust\nfn x() {}\n```",
            "| a | b |\n| - | - |\n| 1 | 2 |",
            "---",
        ]
    );
}

/// 很小的伪随机数（不引依赖）：同一个种子每次一样。
struct Dice(u64);

impl Dice {
    fn next(&mut self, below: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % below as u64) as usize
    }
}

/// 改一处以后只重新解析一小段：随便改几百次，每次都和整篇重新解析的一样。改的字专挑会改结构的（换行、`#`、`-`、
/// 反引号、`>`、`|`、空格缩进、链接定义），也有中文。
#[test]
fn editing_reparses_a_little_and_matches_parsing_everything() {
    const PIECES: [&str; 21] = [
        "\n",
        "\n\n",
        "# ",
        "- ",
        "1. ",
        "> ",
        "```",
        "`",
        "**",
        "*",
        "|",
        " | ",
        "    ",
        "  ",
        "word ",
        "中文",
        "---",
        "- [ ] ",
        "[r]",
        "\n[r]: /u\n",
        "[^n]",
    ];
    let start = "# Title\n\nSome **bold** text\nand more.\n\n- one\n- two\n  - three\n\n> quote\n> more\n\n```rust\nfn main() {}\n```\n\n| a | b |\n| - | - |\n| 1 | 2 |\n\n---\n\nEnd.\n";
    for seed in 1..=12_u64 {
        let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let mut source = start.to_owned();
        let mut document = Document::parse(&source);
        for step in 0..120 {
            let boundaries: Vec<usize> = (0..=source.len())
                .filter(|at| source.is_char_boundary(*at))
                .collect();
            let from = boundaries[dice.next(boundaries.len())];
            let replaced = match dice.next(3) {
                0 => from..from,
                _ => {
                    let reach = boundaries
                        .iter()
                        .copied()
                        .filter(|at| *at >= from && *at <= from + 8)
                        .collect::<Vec<_>>();
                    from..reach[dice.next(reach.len())]
                }
            };
            let inserted = match dice.next(4) {
                0 => "",
                _ => PIECES[dice.next(PIECES.len())],
            };
            source.replace_range(replaced.clone(), inserted);
            document.edit(&source, replaced.clone(), inserted.len());
            assert_eq!(
                document,
                Document::parse(&source),
                "种子 {seed} 第 {step} 步：{replaced:?} 换成 {inserted:?}\n{source}"
            );
        }
    }
}

/// 改了一处，后面没受影响的块原样留着（只挪位置），换掉的只是改到的那一小段。
#[test]
fn an_edit_far_from_the_end_leaves_the_rest_alone() {
    let mut source = "# A\n\none\n\ntwo\n\nthree\n\nfour\n".to_owned();
    let mut document = Document::parse(&source);
    let at = source.find("two").expect("有") + 3;
    source.insert(at, '!');
    let splice = document.edit(&source, at..at, 1);
    assert!(splice.removed.len() <= 3 && splice.added <= 3, "{splice:?}");
    assert_eq!(document, Document::parse(&source));
}

/// 一项里写了几段：后面的另起一段、和头一段的字对齐，不粘在一起。
#[test]
fn an_item_keeps_its_paragraphs_apart() {
    let bullet = ListMarker::Bullet;
    let item = |behind| TextKind::ListItem { depth: 0, behind };
    assert_eq!(
        text_blocks(&Document::parse(
            "- a\n\n  b\n\n  ```\n  c\n  ```\n\n  d\n- e\n"
        )),
        [
            (item(bullet), Some(bullet), "a"),
            (item(bullet), None, "b"),
            (item(bullet), None, "d"),
            (item(bullet), Some(bullet), "e"),
        ]
    );
    let first = ListMarker::Ordered(1);
    assert_eq!(
        text_blocks(&Document::parse("> 1. a\n>\n>    b\n>\n>    > c\n>\n> d\n")),
        [
            (item(first), Some(first), "a"),
            (item(first), None, "b"),
            (TextKind::Quote { depth: 2 }, None, "c"),
            (TextKind::Quote { depth: 1 }, None, "d"),
        ]
    );
}
