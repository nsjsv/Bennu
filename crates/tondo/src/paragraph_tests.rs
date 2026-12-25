//! 多行文字：折行、按位置找字和光标位置互逆、上下挪、选词选行。

use std::num::NonZeroUsize;

use cosmic_text::CacheKeyFlags;

use crate::{Canvas, Color, FontStyle, FontWeight, TextSystem};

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

/// 图标下面的文件名：几行放得下就一个字不少；放不下时不多出一行、不比给的宽，前几行不动，扩展名还在。
#[test]
fn a_name_too_long_for_its_lines_keeps_its_beginning_and_its_ending() {
    let mut text = TextSystem::new();
    let lines = NonZeroUsize::new(3).unwrap();
    let names = [
        "短.txt",
        "三行正好放得下的一个中文文件名.png",
        "一个特别特别长的中文文件名里面说了很多很多事情所以怎么也放不下只好省略中间.docx",
        "Screenshot from 2026-12-25 08-13-05 while the compositor was blurring.png",
        "averyveryverylongnamewithoutanyspacesinitthatcannotbreakbetweenwords.tar.gz",
        "עברית בשם קובץ ארוך מאוד שלא נכנס בשלוש שורות בכלל אפילו לא קרוב.txt",
        "a line\nand another\n\nand many more of them in one name that goes on.md",
        "👨‍👩‍👧‍👦👨‍👩‍👧‍👦👨‍👩‍👧‍👦👨‍👩‍👧‍👦👨‍👩‍👧‍👦👨‍👩‍👧‍👦👨‍👩‍👧‍👦👨‍👩‍👧‍👦👨‍👩‍👧‍👦👨‍👩‍👧‍👦👨‍👩‍👧‍👦👨‍👩‍👧‍👦👨‍👩‍👧‍👦👨‍👩‍👧‍👦👨‍👩‍👧‍👦👨‍👩‍👧‍👦👨‍👩‍👧‍👦👨‍👩‍👧‍👦👨‍👩‍👧‍👦👨‍👩‍👧‍👦👨‍👩‍👧‍👦.jpg",
    ];
    for named in names {
        // 名字里的换行画成符号，不另起一行。
        let name = &*named.replace('\n', "␊");
        for width in [60.0, 92.0, 104.0, 173.5] {
            let whole = text.paragraph(name, 13.5, FontWeight::Regular, Some(width));
            let shown = text.clamped_paragraph(named, 13.5, FontWeight::Regular, width, lines);
            let rows = |height: f32| (height / whole.line_height()).round() as usize;
            if rows(whole.height()) <= 3 {
                assert_eq!(shown.text(), name);
                continue;
            }
            assert_eq!(rows(shown.height()), 3, "{name} 在 {width} 里");
            // 省略号两边的字距和原来排的会差一点点。
            assert!(shown.width() <= width + 1.0, "{name}: {}", shown.width());
            let extension = &name[name.rfind('.').unwrap()..];
            assert!(shown.text().ends_with(extension), "{}", shown.text());
            assert!(shown.text().contains('…'));
            let first = shown.text().lines().next().unwrap();
            assert!(name.starts_with(first), "{first}");
        }
    }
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
    assert_eq!(paragraph.word_at(22), 18..22, "点在最后一个字后面");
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

/// 横坐标 `from..to` 之间画上的字里有没有偏红、偏蓝的像素。
fn tints(canvas: &Canvas, from: i32, to: i32) -> (bool, bool) {
    let (mut red, mut blue) = (false, false);
    for y in 0..canvas.height() {
        for x in from.max(0) as u32..(to.max(0) as u32).min(canvas.width()) {
            let [r, _, b, _] = canvas.rgba_at(x, y);
            red |= r > 100 && r > b + 60;
            blue |= b > 100 && b > r + 60;
        }
    }
    (red, blue)
}

#[test]
fn each_span_of_a_paragraph_keeps_its_font_and_color() {
    let mut text = TextSystem::new();
    let bold = FontStyle {
        weight: FontWeight::Bold,
        ..FontStyle::default()
    };
    let paragraph = text.rich_paragraph(
        &[("MMMM ", FontStyle::default()), ("MMMM", bold)],
        24.0,
        None,
    );
    assert_eq!(paragraph.text(), "MMMM MMMM");
    let mut canvas = Canvas::new(400, 60);
    let bounds = canvas.bounds();
    paragraph.draw_spans(
        &mut canvas.painter(bounds),
        &mut text,
        (0, 0),
        &[Color::hex(0xff0000), Color::hex(0x0000ff)],
    );
    let split = paragraph.caret(5).x.round() as i32;
    assert_eq!(tints(&canvas, 0, split - 1), (true, false), "前一截红");
    assert_eq!(tints(&canvas, split + 1, 400), (false, true), "后一截蓝");
    // 位置按连起来的整段字算：后一截里点到的是后一截的字节。
    let caret = paragraph.caret(7);
    assert_eq!(
        paragraph.hit(caret.x + 0.5, caret.top + caret.height / 2.0),
        7
    );
}

/// 汉字没有斜体字形：排版库回退时只找斜体的字体，原来成了方框。现在用正体字形、画的时候斜过来；本来有斜体的
/// 英文照旧用真斜体。
#[test]
fn italic_text_without_italic_glyphs_is_slanted_instead_of_lost() {
    let mut text = TextSystem::new();
    let italic = FontStyle {
        italic: true,
        ..FontStyle::default()
    };
    let paragraph = text.rich_paragraph(&[("ab汉字cd", italic)], 20.0, None);
    for run in paragraph.buffer.layout_runs() {
        for glyph in run.glyphs {
            assert_ne!(glyph.glyph_id, 0, "第 {} 个字节成了方框", glyph.start);
            let han = (2..8).contains(&glyph.start);
            assert_eq!(
                glyph.cache_key_flags.contains(CacheKeyFlags::FAKE_ITALIC),
                han,
                "第 {} 个字节",
                glyph.start
            );
        }
    }
}

/// 左右两个方向的字混着折行：一个字不丢、不伸出框外。上游在从右往左的段里拆长词会丢掉头一截，换方向后的头一个词放不下
/// 也不换行。
#[test]
fn mixed_directions_wrap_without_losing_or_overflowing() {
    let mut text = TextSystem::new();
    for mixed in [
        "שלום see averyveryverylongwordwithoutanybreakinsideit",
        "剥咚鋆痌畜蚟ליקח剥咚鋆",
        "report مرحبا بالعالم final",
    ] {
        let paragraph = text.paragraph(mixed, 14.0, FontWeight::Regular, Some(92.0));
        let mut places = paragraph.places();
        places.retain(|place| !mixed[place.byte..].starts_with(' '));
        for (byte, c) in mixed.char_indices().filter(|(_, c)| *c != ' ') {
            assert!(places.iter().any(|place| place.byte == byte), "{c} 没了");
        }
        for place in places {
            assert!(place.x >= -0.5 && place.x + place.width <= 92.5, "{mixed}");
        }
    }
}
