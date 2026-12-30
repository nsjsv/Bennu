//! 多行文字：折行、按位置找字和光标位置互逆、上下挪、选词选行。

use std::num::NonZeroUsize;

use cosmic_text::{Buffer, CacheKeyFlags, LayoutRun, Metrics, Wrap};

use super::Paragraph;
use crate::text::TAB_WIDTH;
use crate::{Canvas, Color, FontStyle, FontWeight, Level, Rect, TextSystem};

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

/// 从右往左写的字、两个方向混着的：光标在后面那个字开头的那边，选中一个字只铺它那一块，点在光标旁边还是同一个地方。
/// 方向换过来的地方，一个位置在屏幕上有两处，点哪边说不准。
#[test]
fn the_caret_and_the_selection_follow_the_writing_direction() {
    let mut text = TextSystem::new();
    for (sample, width) in [
        ("שלום", None),
        ("مرحبا بالعالم", None),
        ("שלום עולם", Some(50.0)),
        ("report שלום 2.txt", None),
        ("שלום report עולם", None),
        ("剥咚鋆ליקח剥咚", Some(60.0)),
    ] {
        let paragraph = text.paragraph(sample, 16.0, FontWeight::Regular, width);
        for run in paragraph.rows(0..paragraph.lines.len()) {
            for (index, glyph) in run
                .glyphs
                .iter()
                .enumerate()
                .filter(|(_, glyph)| glyph.w > 0.0)
            {
                let caret = paragraph.caret(glyph.start);
                let (left, right) = (glyph.x, glyph.x + glyph.w);
                let opening = if glyph.level.is_rtl() { right } else { left };
                assert_eq!(
                    (caret.x, caret.top),
                    (opening, run.line_top),
                    "{sample} {}",
                    glyph.start
                );
                assert_eq!(
                    paragraph.spans(glyph.start..glyph.end),
                    [Rect::from_edges(
                        left.round() as i32,
                        run.line_top.round() as i32,
                        right.round() as i32,
                        run.line_top.round() as i32 + paragraph.line_height() as i32,
                    )],
                    "{sample} {}",
                    glyph.start
                );
                let before = match glyph.level.is_rtl() == run.rtl {
                    true => index.checked_sub(1),
                    false => Some(index + 1),
                };
                let before = before.and_then(|index| run.glyphs.get(index));
                if before.is_some_and(|before| before.level == glyph.level) {
                    for x in [caret.x - 1.0, caret.x + 1.0] {
                        assert_eq!(paragraph.hit(x, caret.top + 5.0), glyph.start, "{sample}");
                    }
                }
            }
        }
    }
    let hebrew = text.paragraph("שלום", 16.0, FontWeight::Regular, None);
    let end = hebrew.caret(hebrew.text().len()).x;
    assert!(end.abs() < 0.01, "末尾在最左边：{end}");
}

/// 选到行尾的换行符（空行也是）、折行吃掉的空格留一点宽度；折在两个字中间的，从下一行开头选起时上一行什么都没有。
#[test]
fn a_selected_line_break_shows_and_a_fold_between_letters_does_not() {
    let mut text = TextSystem::new();
    let broken = text.paragraph("ab\n\ncd", 16.0, FontWeight::Regular, None);
    let spans = broken.spans(2..5);
    assert_eq!(spans.len(), 3, "第一行末尾、空行、「c」：{spans:?}");
    assert_eq!(spans[0].x, broken.caret(2).x.round() as i32);
    assert!(spans.iter().all(|span| span.width > 0));
    assert_eq!(broken.spans(5..6).len(), 1, "只有「c」");
    let folded = text.paragraph("一二三四五六", 16.0, FontWeight::Regular, Some(50.0));
    let next_row = (0..18)
        .step_by(3)
        .find(|byte| folded.caret(*byte).top > 0.0);
    let next_row = next_row.expect("折行了");
    assert_eq!(folded.spans(next_row..next_row + 3).len(), 1, "上一行没有");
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
    for run in paragraph.rows(0..paragraph.lines.len()) {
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
        // 有的字体把 fi 连成一个字形：看有没有哪一簇包着它，不看有没有哪一簇从它开头。
        let clusters = paragraph.clusters();
        for (byte, c) in mixed.char_indices().filter(|(_, c)| *c != ' ') {
            let shown = clusters.iter().any(|(bytes, _)| bytes.contains(&byte));
            assert!(shown, "{c} 没了");
        }
        for place in places {
            assert!(place.x >= -0.5 && place.x + place.width <= 92.5, "{mixed}");
        }
    }
}

/// 一行字中间空出来的地方（放图）：和要的一样大，这一行跟着变高，光标还是字那么高；放不下时前后都能折行，不画
/// 东西。
#[test]
fn a_room_in_a_line_is_as_large_as_asked_and_draws_nothing() {
    let mut text = TextSystem::new();
    let room = |width, height| FontStyle {
        level: Level::Room(width, height),
        ..FontStyle::default()
    };
    let parts = [
        ("图 ", FontStyle::default()),
        ("\u{fffc}", room(80, 60)),
        ("\u{fffc}", room(50, 20)),
        (" 后面", FontStyle::default()),
    ];
    let laid = text.rich_paragraph(&parts, 16.0, Some(600.0));
    let places = laid.places();
    let of = |byte: usize| places.iter().find(|place| place.byte == byte).unwrap();
    let start = "图 ".len();
    assert!((of(start).width - 80.0).abs() <= 1.5, "{:?}", of(start));
    assert!((of(start + 3).width - 50.0).abs() <= 1.5);
    assert_eq!(laid.height(), 60.0);
    let caret = laid.caret(0);
    assert_eq!(caret.height, laid.line_height());
    assert!((caret.top - (60.0 - caret.height) / 2.0).abs() < 0.01);
    assert_eq!(laid.row_at(0), 0.0..60.0);
    // 选到图的那一截和整行一样高，只选字的那一截和字一样高。
    assert_eq!(laid.spans(start..start + 3)[0].height, 60);
    assert_eq!(laid.spans(0..1)[0].height, laid.line_height() as i32);

    let narrow = text.rich_paragraph(&parts, 16.0, Some(110.0));
    assert!(
        narrow.height() > 80.0,
        "两块地方该各在一行：{}",
        narrow.height()
    );

    let only = text.rich_paragraph(&[("\u{fffc}", room(80, 60))], 16.0, Some(600.0));
    let mut canvas = Canvas::new(100, 80);
    let bounds = canvas.bounds();
    only.draw(
        &mut canvas.painter(bounds),
        &mut text,
        (0, 0),
        Color::hex(0xffffff),
    );
    assert!(canvas.pixels().iter().all(|byte| *byte == 0));
}

/// 上下标：小一号，一个抬高一个放低，行高不变。
#[test]
fn scripts_stand_above_and_below_without_making_the_line_taller() {
    let mut text = TextSystem::new();
    let mut inked = |level: Level| {
        let style = FontStyle {
            level,
            ..FontStyle::default()
        };
        let laid = text.rich_paragraph(&[("2", style)], 40.0, None);
        assert_eq!(laid.height(), laid.line_height());
        let mut canvas = Canvas::new(80, 80);
        let bounds = canvas.bounds();
        laid.draw(
            &mut canvas.painter(bounds),
            &mut text,
            (0, 0),
            Color::hex(0xffffff),
        );
        let mut rows = (0..80).filter(|y| (0..80).any(|x| canvas.rgba_at(x, *y)[0] > 0));
        let first = rows.next().unwrap();
        (first, rows.next_back().unwrap())
    };
    let (plain, above, below) = (
        inked(Level::Baseline),
        inked(Level::Above),
        inked(Level::Below),
    );
    assert!(above.1 - above.0 < plain.1 - plain.0);
    assert!(
        above.1 < plain.1 && above.0 <= plain.0 + 2,
        "{above:?} {plain:?}"
    );
    assert!(below.1 > plain.1, "{below:?} {plain:?}");
}

/// 末尾留空的一截：它自己的字不动，后面的字往后让。
#[test]
fn a_gap_after_a_run_moves_only_what_follows_it() {
    let mut text = TextSystem::new();
    let [plain, spaced] = [false, true].map(|gap| {
        let key = FontStyle {
            gap,
            ..FontStyle::default()
        };
        let parts = [("Ctrl", key), ("+B", FontStyle::default())];
        let laid = text.rich_paragraph(&parts, 20.0, None);
        laid.places()
            .iter()
            .map(|place| place.x)
            .collect::<Vec<_>>()
    });
    assert_eq!(plain[..4], spaced[..4]);
    for (plain, spaced) in plain[4..].iter().zip(&spaced[4..]) {
        assert!(
            (spaced - plain - 20.0 * crate::GAP).abs() < 0.1,
            "{plain} {spaced}"
        );
    }
}

/// 折行时没看的行只数了几行、多宽，摆出来得和数的一样，也和排版库从第一行排下来的一样：差一行，下面的字、光标、滚动条
/// 就全错位。
pub(crate) fn assert_counted_right(system: &mut TextSystem, laid: &Paragraph) {
    let mut whole = Buffer::new(system.fonts(), Metrics::new(laid.size, laid.line_height));
    whole.set_wrap(system.fonts(), Wrap::WordOrGlyph);
    whole.set_tab_width(system.fonts(), TAB_WIDTH);
    whole.set_size(system.fonts(), laid.room, None);
    whole.lines = laid.lines.iter().map(|line| line.source.clone()).collect();
    whole.shape_until_scroll(system.fonts(), false);
    let seen = |run: LayoutRun<'_>| {
        let glyphs: Vec<_> = (run.glyphs.iter())
            .map(|glyph| (glyph.start, glyph.end, glyph.x, glyph.w))
            .collect();
        let heights = [run.line_top, run.line_y, run.line_height, run.line_w];
        (run.line_i, run.rtl, heights, glyphs)
    };
    let expected: Vec<_> = whole.layout_runs().map(seen).collect();
    let asked: Vec<_> = (0..laid.lines.len())
        .flat_map(|line| laid.rows(line..line + 1))
        .map(seen)
        .collect();
    assert_eq!(asked, expected);
    let (mut widest, mut bottom) = (0.0_f32, 0.0_f32);
    for (_, _, [top, _, height, width], _) in &expected {
        widest = widest.max(*width);
        bottom = top + height;
    }
    assert_eq!(
        (laid.width, laid.height),
        (widest, bottom.max(laid.line_height))
    );
}

/// 从哪一行问起都和从头数的一样：画字按从头数的那份，底色、光标按直接问的那份，差一点就对不齐。
#[test]
fn a_row_is_where_counting_from_the_top_puts_it() {
    let mut text = TextSystem::new();
    let room = FontStyle {
        level: Level::Room(40, 50),
        ..FontStyle::default()
    };
    let words = "one two three four\r\n\n汉字 مرحبا abc 😀\n";
    let parts = [
        (words, FontStyle::default()),
        ("\u{fffc}", room),
        ("after\n\nlast words that fold", FontStyle::default()),
    ];
    let laid = text.rich_paragraph(&parts, 13.3, Some(90.0));
    let folded = laid.rows(0..laid.lines.len()).count() > laid.lines.len();
    assert!(folded, "有折行的");
    assert_counted_right(&mut text, &laid);
}

/// 只数行数的那条路：词放不下、一个词比整行宽、行尾好几个空格、窄到一个字也放不下，折在哪都和排版库一样。
#[test]
fn rows_counted_without_laying_them_out_match_the_library() {
    let mut text = TextSystem::new();
    let words = "one two  three     four \nasupercalifragilisticword and more \n\n   \n\tx\n\
                 中文没有空格，也要折行。mixed 中英 words 😀😀😀\n   leading and trailing   ";
    let mut laid = text.paragraph(words, 13.3, FontWeight::Regular, None);
    assert_counted_right(&mut text, &laid);
    for width in (0..400).step_by(3) {
        laid.rewrap(width as f32);
        assert_counted_right(&mut text, &laid);
    }
}

/// 换宽度时看不见的行只数、不摆。
#[test]
fn only_the_lines_looked_at_are_laid_out_after_a_new_width() {
    let mut text = TextSystem::new();
    let words = ["some words that fold at this width"; 100].join("\n");
    let mut laid = text.paragraph(&words, 13.0, FontWeight::Regular, Some(300.0));
    laid.rewrap(100.0);
    let row = laid.line_height();
    let height = laid.height();
    let mut canvas = Canvas::new(200, 60);
    let mut painter = canvas.painter(Rect::new(0, 0, 200, 60));
    let top = -(height / 2.0) as i32;
    laid.draw(&mut painter, &mut text, (0, top), Color::hex(0xffffff));
    let shown = laid.lines.iter().filter(|line| line.is_laid()).count();
    assert!(
        (1..=(60.0 / row) as usize + 2).contains(&shown),
        "摆了 {shown} 行"
    );
}

#[test]
fn the_letters_between_two_heights_are_the_rows_that_show_there() {
    let mut text = TextSystem::new();
    let laid = text.paragraph("aaaa\n\nbbbb\ncccc\ndddd", 16.0, FontWeight::Regular, None);
    let row = laid.line_height();
    assert_eq!(laid.letters_in(-100.0..1000.0), 0..20);
    assert_eq!(laid.letters_in(-5.0..row), 0..4);
    // 露出一点的行也算。
    assert_eq!(laid.letters_in(row * 2.5..row * 3.1), 6..15);
    assert_eq!(laid.letters_in(row * 1.2..row * 1.8), 5..5, "空行也有位置");
    assert_eq!(laid.letters_in(row * 9.0..row * 10.0), 20..20);
    assert_eq!(laid.letters_in(-50.0..-10.0), 0..0);
}
