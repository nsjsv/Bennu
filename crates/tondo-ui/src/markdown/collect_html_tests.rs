use super::super::super::document::{Block, Document, InlineStyle, ListMarker, Side, TextKind};
use crate::units::Align;

/// 一块的样子，好一眼对出来：居中的前面 `|`，靠右的 `>|`，在折叠里的缩进。
fn sketch(source: &str) -> Vec<String> {
    let document = Document::parse(source);
    let blocks = document.blocks().iter().enumerate();
    blocks
        .map(|(index, block)| {
            let what = match block {
                Block::Text {
                    kind,
                    marker,
                    align,
                    content,
                } => {
                    let marker = match marker {
                        Some(ListMarker::Bullet) => "- ".to_owned(),
                        Some(ListMarker::Ordered(number)) => format!("{number}. "),
                        Some(ListMarker::Task { done }) => format!("[{done}] "),
                        Some(ListMarker::Fold { open }) => match open {
                            true => "v ".to_owned(),
                            false => "> ".to_owned(),
                        },
                        None => String::new(),
                    };
                    let kind = match kind {
                        TextKind::Paragraph => String::new(),
                        TextKind::Heading(level) => format!("h{level} "),
                        TextKind::ListItem { depth, .. } => format!("li{depth} "),
                        TextKind::Quote { depth } => format!("q{depth} "),
                    };
                    let align = match align {
                        Align::Start => "",
                        Align::Center => "| ",
                        Align::End => ">| ",
                    };
                    let text = content
                        .inline
                        .text
                        .replace('\n', "/")
                        .replace('\u{fffc}', "#");
                    format!("{align}{kind}{marker}{text}")
                }
                Block::Code {
                    language, content, ..
                } => format!("code {language:?} {:?}", content.inline.text),
                Block::Table { header, rows, .. } => {
                    let row = |cells: &Vec<super::super::super::document::Unit>| {
                        let cells = cells.iter();
                        let cells = cells.map(|cell| cell.inline.text.replace('\n', "/"));
                        cells.collect::<Vec<_>>().join(",")
                    };
                    let rows: Vec<String> = rows.iter().map(row).collect();
                    format!("table [{}] {}", row(header), rows.join(" ; "))
                }
                Block::Rule => "---".to_owned(),
            };
            format!("{}{what}", "  ".repeat(document.folds(index)))
        })
        .collect()
}

/// 说明文件里最常见的开头：居中的标题、徽章、一行介绍。
#[test]
fn a_centered_top_of_a_readme_shows_its_words_and_pictures() {
    let source = "<div align=\"center\">\n  <h1>Tool</h1>\n  <a href=\"https://a.b\"><img src=\"logo.svg\" width=\"50%\" alt=\"Logo\"></a>\n  <img src=\"b.png\" height=\"20px\">\n\n**Small** and quick.\n\n</div>\n\nPlain.\n";
    assert_eq!(
        sketch(source),
        ["| h1 Tool", "| # #", "| Small and quick.", "Plain."]
    );
    let document = Document::parse(source);
    let Block::Text { content, .. } = &document.blocks()[1] else {
        panic!("一段两张图");
    };
    let [logo, badge] = &content.inline.pictures[..] else {
        panic!("两张图");
    };
    assert_eq!((&*logo.link, logo.alt.as_str()), ("logo.svg", "Logo"));
    assert_eq!((logo.width, logo.height), (Some(Side::Share(0.5)), None));
    assert_eq!(badge.height, Some(Side::Pixels(20.0)));
}

/// `<p align>` 管到它自己完，后面的不跟着居中；没写 `</div>` 的一直管到底。
#[test]
fn alignment_lasts_until_its_tag_is_closed() {
    assert_eq!(
        sketch("<p align=\"center\">One</p>\n<p>Two</p>\n\nThree\n"),
        ["| One", "Two", "Three"]
    );
    assert_eq!(
        sketch("<p align=center>\nOne\n\nTwo\n\n</p>\n"),
        ["| One", "Two"]
    );
    assert_eq!(
        sketch("<div style=\"color: red; text-align: right\">\n\nOne\n\n- item\n\n## Two\n"),
        [">| One", "li0 - item", ">| h2 Two"]
    );
    assert_eq!(
        sketch("<div align=\"center\">\n\n<div>\n\nIn\n\n</div>\n\nStill\n\n</div>\n\nOut\n"),
        ["| In", "| Still", "Out"]
    );
    // 写在列表的一项里的，那一项完了就完了。
    assert_eq!(
        sketch("- one\n\n  <div align=\"center\">\n\n  two\n\nthree\n"),
        ["li0 - one", "| li0 two", "three"]
    );
}

#[test]
fn tags_inside_a_paragraph_format_their_words() {
    let source = "Press <kbd>Ctrl</kbd>+<b>C <i>now</i></b>, H<sub>2</sub>O<sup>+</sup> <a href=\"x\">link</a> <span>as is</span><!-- no -->\n";
    let document = Document::parse(source);
    let Block::Text { content, .. } = &document.blocks()[0] else {
        panic!("一段正文");
    };
    let inline = &content.inline;
    assert_eq!(inline.text, "Press Ctrl+C now, H2O+ link as is");
    let style_of = |needle: &str| {
        let at = inline.text.find(needle).expect("有这几个字");
        let mut ranges = inline.styled_ranges();
        ranges
            .find(|(range, _)| range.contains(&at))
            .expect("有样式")
            .1
    };
    assert!(style_of("Ctrl").key);
    assert!(style_of("C now").bold && style_of("now").italic && style_of("now").bold);
    assert!(style_of("2").below && style_of("+ link").above && style_of("link").link);
    assert_eq!(style_of("as is"), InlineStyle::default());
    // 一对标签是一个格式：光标进了里面，两头的一起露出来。
    let elements: Vec<&str> = (inline.elements.iter())
        .map(|element| &source[element.clone()])
        .collect();
    assert!(elements.contains(&"<kbd>Ctrl</kbd>") && elements.contains(&"<b>C <i>now</i></b>"));
    assert!(elements.contains(&"<span>") && elements.contains(&"<!-- no -->"));
}

/// 没关上的标签管到这一段完，不管后面的；多出来的关不上谁。
#[test]
fn an_unclosed_tag_ends_with_its_paragraph() {
    let document = Document::parse("One <b>two\n\nthree</b> four\n\n| a <i>b | c |\n|---|---|\n");
    let bold: Vec<&str> = (document.units())
        .flat_map(|unit| {
            let ranges = unit.inline.styled_ranges();
            ranges
                .filter(|(_, style)| style.bold || style.italic)
                .map(|(range, _)| &unit.inline.text[range])
        })
        .collect();
    assert_eq!(bold, ["two", "b"]);
}

#[test]
fn a_line_break_tag_breaks_once() {
    assert_eq!(sketch("one<br>\ntwo<br/> three\n"), ["one/two/three"]);
    assert_eq!(sketch("<p>one<br>\n two</p>\n"), ["one/two"]);
    assert_eq!(sketch("one<br><br>two<br>\n"), ["one//two"]);
}

/// 一串空白是一个空格，段落两头的不要；实体是它代表的字，和原文的位置对得上。
#[test]
fn words_in_html_are_joined_like_a_browser_does() {
    let source = "<p>\n  Fish &amp;\n  chips &hellip; <b> 3 </b> &lt;b&gt; AT&T\n</p>\n";
    assert_eq!(sketch(source), ["Fish & chips … 3 <b> AT&T"]);
    let document = Document::parse(source);
    let Block::Text { content, .. } = &document.blocks()[0] else {
        panic!("一段正文");
    };
    let inline = &content.inline;
    for word in ["Fish", "chips", "3", "AT&T"] {
        let shown = inline.text.find(word).expect("有这个词");
        let written = source.find(word).expect("原文里有");
        assert_eq!(inline.source_at(shown), written, "{word}");
        assert_eq!(inline.shown_at(written), shown, "{word}");
    }
}

#[test]
fn lists_quotes_rules_and_code_look_like_the_markdown_ones() {
    assert_eq!(
        sketch("<ul>\n  <li>one\n  <li><p>two</p>\n    <ol start=\"3\"><li>deep</li><li></li></ol>\n  </li>\n</ul>\nafter\n"),
        ["li0 - one", "li0 - two", "li1 3. deep", "after"]
    );
    assert_eq!(
        sketch("<blockquote>said<p>twice</p></blockquote><hr>plain\n"),
        ["q1 said", "q1 twice", "---", "plain"]
    );
    assert_eq!(
        sketch(
            "<pre><code class=\"language-rust\">fn a() {\n  1 &lt; 2 <b>x</b>\n}\n</code></pre>\n"
        ),
        ["code Some(\"rust\") \"fn a() {\\n  1 < 2 x\\n}\""]
    );
    assert_eq!(
        sketch("<pre lang=\"sh\">\nls\n\npwd</pre>\n"),
        ["code Some(\"sh\") \"ls\\n\\npwd\""]
    );
}

/// 引用、列表里写的 HTML：每行前面 Markdown 自己的符号不是它的字，位置照样对得上。
#[test]
fn html_inside_quotes_and_items_leaves_their_markers_out() {
    let source = "> <p>one\n> two</p>\n\n- <p>three</p>\n- <!-- four -->\n- five\n";
    assert_eq!(
        sketch(source),
        ["q1 one two", "li0 - three", "li0 - ", "li0 - five"]
    );
    let document = Document::parse(source);
    let Block::Text { content, .. } = &document.blocks()[0] else {
        panic!("一段引用");
    };
    let shown = content.inline.text.find("two").expect("有");
    assert_eq!(
        content.inline.source_at(shown),
        source.find("two").expect("有")
    );
}

#[test]
fn a_table_keeps_its_rows_square() {
    assert_eq!(
        sketch("<table>\n<tr><th>Name</th><th>Size</th></tr>\n<tr><td>a<td>1\n<tr><td colspan=2>wide</td></tr>\n</table>\n"),
        ["table [Name,Size] a,1 ; wide,"]
    );
    assert_eq!(
        sketch("<table>\n<tr><td rowspan=\"2\">tall</td><td>1</td></tr>\n<tr><td><p>2</p><ul><li>x</li></ul></td></tr>\n</table>\n"),
        ["table [] tall,1 ; ,2/• x"]
    );
    // 标题是表格前面的一段；格子里套的表格一格一行。
    assert_eq!(
        sketch("<table><caption>About</caption><tr><td><table><tr><td>a</td><td>b</td></tr></table></td></tr></table>\n"),
        ["About", "table [] a/b"]
    );
    // 每一行都有一样多格，单元号除以列数就是第几行。
    let document = Document::parse(
        "<table><tr><td>a</td></tr><tr><td>b</td><td align=right>c</td></tr></table>\n",
    );
    let Block::Table {
        rows, alignments, ..
    } = &document.blocks()[0]
    else {
        panic!("一张表格");
    };
    assert!(rows.iter().all(|row| row.len() == 2));
    assert_eq!(alignments, &[Align::Start, Align::End]);
}

/// 格子里隔着空行写的是 Markdown：表格在那里断开了，字照样显示。
#[test]
fn markdown_in_table_cells_still_shows() {
    assert_eq!(
        sketch("<table>\n<tr>\n<td>\n\n**one**\n\n</td>\n<td>two</td>\n</tr>\n</table>\n"),
        ["one", "two"]
    );
}

#[test]
fn details_fold_what_follows_their_summary() {
    assert_eq!(
        sketch("<details>\n<summary>More</summary>\n\nHidden\n\n<details open><summary><h3>Deep</h3></summary>\n\n- x\n\n</details>\n\nAgain\n\n</details>\n\nOut\n"),
        [
            "> More",
            "  Hidden",
            "  h3 v Deep",
            "    li0 - x",
            "  Again",
            "Out"
        ]
    );
    // 没有标题的收不起来。
    assert_eq!(sketch("<details>\n\nShown\n\n</details>\n"), ["Shown"]);
    assert_eq!(
        sketch("<details><summary> </summary>Shown</details>\n"),
        ["Shown"]
    );
}

#[test]
fn what_is_not_for_reading_is_left_out() {
    assert_eq!(
        sketch("<div>a<script>if (x<y) \"</p>\"</script><style>p {}</style>b<!-- c --><svg><text>d</text></svg><unknown>e</unknown></div>\n"),
        ["abe"]
    );
    assert_eq!(sketch("<div align=\"center\">\n\n</div>\n"), [""; 0]);
}

/// 一段 HTML 排出来的几块首尾相接、盖住整段，都记着它是哪一段。
#[test]
fn the_blocks_of_one_piece_of_html_share_its_lines() {
    let source = "before\n\n<h1>A</h1> <p>B</p>\n<table><tr><td>C</td></tr></table><hr>\n\nafter\n";
    let document = Document::parse(source);
    let html = source.find("<h1>").expect("有")..source.find("<hr>").expect("有") + 4;
    assert_eq!(document.blocks().len(), 6);
    assert!(document.html(0).is_none() && document.html(5).is_none());
    for block in 1..5 {
        assert_eq!(document.html(block), Some(&html));
    }
    assert_eq!(document.lines(1).start, html.start);
    assert_eq!(document.lines(4).end, html.end);
    for block in 1..4 {
        assert_eq!(document.lines(block).end, document.lines(block + 1).start);
    }
}

/// 一项里写了几段：后面的另起一段、和头一段的字对齐，不粘在一起。
#[test]
fn an_item_keeps_its_paragraphs_apart() {
    assert_eq!(
        sketch("- a\n\n  b\n\n  ```\n  c\n  ```\n\n  d\n- e\n"),
        ["li0 - a", "li0 b", "code None \"c\"", "li0 d", "li0 - e"]
    );
    assert_eq!(
        sketch("> 1. a\n>\n>    b\n>\n>    > c\n>\n> d\n"),
        ["li0 1. a", "li0 b", "q2 c", "q1 d"]
    );
    assert_eq!(
        sketch("<ul><li><p>a</p><p>b</p></li></ul>\n"),
        ["li0 - a", "li0 b"]
    );
}
