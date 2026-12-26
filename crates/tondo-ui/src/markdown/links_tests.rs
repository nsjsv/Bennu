use super::*;

/// 文章里的链接：显示的字、通到哪。
fn links(source: &str) -> Vec<(String, String)> {
    let document = Document::parse(source);
    let inlines = document.blocks().iter().flat_map(|block| match block {
        Block::Text { content, .. } => vec![&content.inline],
        Block::Table { header, rows, .. } => {
            let cells = table_rows(header, rows).flatten();
            cells.map(|unit| &unit.inline).collect()
        }
        Block::Code { .. } | Block::Rule => Vec::new(),
    });
    inlines
        .flat_map(|inline| {
            let shown = |link: &InlineLink| inline.text[link.shown.clone()].to_owned();
            (inline.links.iter()).map(move |link| (shown(link), link.to.to_string()))
        })
        .collect()
}

fn assert_links(source: &str, wanted: &[(&str, &str)]) {
    let found = links(source);
    let found: Vec<_> = (found.iter())
        .map(|(shown, to)| (shown.as_str(), to.as_str()))
        .collect();
    assert_eq!(found, wanted, "{source:?}");
}

#[test]
fn every_way_to_write_a_link_says_where_it_leads() {
    assert_links(
        "See [the *old* `code`](a%20b.md) now",
        &[("the old code", "a%20b.md")],
    );
    assert_links(
        "[here][ref]\n\n[ref]: https://x.y/z",
        &[("here", "https://x.y/z")],
    );
    assert_links(
        "<https://x.y> <me@x.y>",
        &[("https://x.y", "https://x.y"), ("me@x.y", "mailto:me@x.y")],
    );
    assert_links(
        "a <a href=\" b.md \">two <b>words</b></a> c",
        &[("two words", "b.md")],
    );
    assert_links(
        "<p><a href=\"b.md\">inside</a> html</p>",
        &[("inside", "b.md")],
    );
    assert_links(
        "| a | b |\n| - | - |\n| [x](1) | http://y.z |",
        &[("x", "1"), ("http://y.z", "http://y.z")],
    );
    assert_links(
        "[![logo](l.png)](https://x.y)",
        &[("\u{fffc}", "https://x.y")],
    );
    assert_links("[one](1)[two](2)", &[("one", "1"), ("two", "2")]);
    assert_links("[](1) nothing", &[]);
}

#[test]
fn a_bare_address_ends_before_the_punctuation_around_it() {
    for (source, address) in [
        ("Go to https://x.y/a_b?c=d#e.", "https://x.y/a_b?c=d#e"),
        ("(see http://x.y/a_(b))", "http://x.y/a_(b)"),
        ("看https://x.y/路径，再说", "https://x.y/路径"),
        ("“HTTPS://x.y”", "HTTPS://x.y"),
    ] {
        assert_links(source, &[(address, address)]);
    }
    for source in [
        "xhttp://x.y",
        "ftp://x.y",
        "https://",
        "`https://x.y`",
        "x.y",
    ] {
        assert_links(source, &[]);
    }
    assert_links(
        "[https://a.b](https://c.d)",
        &[("https://a.b", "https://c.d")],
    );
}

#[test]
fn an_anchor_finds_the_heading_it_names() {
    let document = Document::parse("# Get Started!\n\ntext\n\n## 常见 问题\n\n## Notes\n\n# Notes");
    for (anchor, block) in [
        ("get-started", Some(0)),
        ("Get-Started", Some(0)),
        ("常见-问题", Some(2)),
        ("%E5%B8%B8%E8%A7%81-%E9%97%AE%E9%A2%98", Some(2)),
        ("notes", Some(3)),
        ("notes-1", Some(4)),
        ("notes-2", None),
        ("text", None),
    ] {
        assert_eq!(document.heading(anchor), block, "{anchor}");
    }
}

/// 一段里全是网址：打一个字就要重认一遍，不能越多越慢得离谱。
#[test]
fn a_paragraph_full_of_addresses_is_read_in_one_pass() {
    let source = "https://x.y/z ".repeat(20_000) + &"http://".repeat(20_000) + &")".repeat(50_000);
    let started = std::time::Instant::now();
    assert_eq!(links(&source).len(), 20_001);
    assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
}
