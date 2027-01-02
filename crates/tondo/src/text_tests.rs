//! 一行字：分段排的各段按自己的颜色画在自己的位置上；只有一段的和普通的一行一模一样。

use crate::{Canvas, Color, FontStyle, FontWeight, Rect, TextSystem};

const WIDTH: u32 = 400;
const HEIGHT: u32 = 40;

/// `x` 从 `from` 到 `to` 这几列里，有没有偏红、偏蓝的像素。
fn tints(canvas: &Canvas, from: i32, to: i32) -> (bool, bool) {
    let (mut red, mut blue) = (false, false);
    for y in 0..HEIGHT {
        for x in from.max(0) as u32..(to as u32).min(WIDTH) {
            let [r, _, b, _] = canvas.rgba_at(x, y);
            red |= r > 60 && b < 20;
            blue |= b > 60 && r < 20;
        }
    }
    (red, blue)
}

/// `x` 从 `from` 到 `to` 这几列里通道 `channel`（R、G、B、A 的第几个）加起来有多少：同样的字，笔画
/// 越粗越多。
fn ink(canvas: &Canvas, from: i32, to: i32, channel: usize) -> u32 {
    let mut sum = 0;
    for y in 0..HEIGHT {
        for x in from.max(0) as u32..(to as u32).min(WIDTH) {
            sum += u32::from(canvas.rgba_at(x, y)[channel]);
        }
    }
    sum
}

#[test]
fn each_span_is_painted_in_its_own_color_where_it_sits() {
    let mut text = TextSystem::new();
    let line = text.rich_line(
        &[
            ("MMMM", FontWeight::Regular.into()),
            ("MMMM", FontWeight::Bold.into()),
        ],
        24.0,
    );
    let mut canvas = Canvas::new(WIDTH, HEIGHT);
    let colors = [Color::hex(0xff0000), Color::hex(0x0000ff)];
    line.draw_spans(
        &mut canvas.painter(Rect::new(0, 0, WIDTH as i32, HEIGHT as i32)),
        &mut text,
        (0, 0),
        WIDTH as i32,
        &colors,
    );
    let (split, _) = line.span_edges(1).expect("有字");
    let split = split.round() as i32;
    assert_eq!(tints(&canvas, 0, split - 1), (true, false), "前一段红");
    assert_eq!(
        tints(&canvas, split + 1, WIDTH as i32),
        (false, true),
        "后一段蓝"
    );
    // 粗体不一定更宽（有的字体粗细两款字宽一样），笔画一定更粗。
    let (regular, bold) = (
        ink(&canvas, 0, split, 0),
        ink(&canvas, split, WIDTH as i32, 2),
    );
    assert!(
        bold > regular * 11 / 10,
        "后一段是粗的：{bold} 对 {regular}"
    );
}

#[test]
fn a_single_span_draws_exactly_like_a_plain_line() {
    let mut text = TextSystem::new();
    let content = "季度报告 report_2026.pdf";
    let plain = text.line(content, 20.0, FontWeight::Medium);
    let rich = text.rich_line(&[(content, FontWeight::Medium.into())], 20.0);
    assert_eq!(plain.width(), rich.width());
    let color = Color::hex(0x336699);
    // 放得下和要截断的都一样。
    for max_width in [WIDTH as i32, 120] {
        let mut canvases = [Canvas::new(WIDTH, HEIGHT), Canvas::new(WIDTH, HEIGHT)];
        let clip = Rect::new(0, 0, WIDTH as i32, HEIGHT as i32);
        plain.draw_fitted(
            &mut canvases[0].painter(clip),
            &mut text,
            4,
            2,
            max_width,
            color,
        );
        rich.draw_spans(
            &mut canvases[1].painter(clip),
            &mut text,
            (4, 2),
            max_width,
            &[color],
        );
        assert!(
            canvases[0].pixels() == canvases[1].pixels(),
            "{max_width} 宽"
        );
    }
}

/// 同样大小的字都站在同一条线上：一行里混进别的字体的字（汉字、符号、表情），这一行不跟着高一点低一点——
/// 一列文件名里中文的、英文的、带怪字的挨着，差一两像素就看着歪。
#[test]
fn a_line_stands_on_the_same_baseline_whatever_else_is_in_it() {
    let mut text = TextSystem::new();
    let colors = [Color::hex(0xff0000), Color::hex(0x0000ff)];
    let red = |canvas: &Canvas| {
        let painted = |y: &u32| (0..WIDTH).any(|x| canvas.rgba_at(x, *y)[0] > 0);
        let mut rows = (0..HEIGHT).filter(painted);
        let first = rows.next().expect("有字");
        (first, rows.next_back().unwrap_or(first))
    };
    for monospace in [false, true] {
        let style = FontStyle {
            monospace,
            ..FontStyle::default()
        };
        for size in 11..25 {
            let mut stands = |also: &str| {
                let parts = [("Hxg", style), (also, style)];
                let mut canvases = [Canvas::new(WIDTH, HEIGHT), Canvas::new(WIDTH, HEIGHT)];
                let clip = Rect::new(0, 0, WIDTH as i32, HEIGHT as i32);
                text.rich_line(&parts, size as f32).draw_spans(
                    &mut canvases[0].painter(clip),
                    &mut text,
                    (0, 0),
                    WIDTH as i32,
                    &colors,
                );
                text.rich_paragraph(&parts, size as f32, None).draw_spans(
                    &mut canvases[1].painter(clip),
                    &mut text,
                    (0, 0),
                    &colors,
                );
                canvases.each_ref().map(red)
            };
            let alone = stands("abc");
            for also in ["季度报告", "a\nb", "😀", "한국어", "ไทย"] {
                assert_eq!(stands(also), alone, "{size} 像素，后面跟着 {also:?}");
            }
        }
    }
}

/// 汉字一个个往后排，不会两个叠在一起：排字库的缓存曾把一段字形号（思源黑体里的「背」「胃」）当成附加符号、
/// 宽度清零。系统里没有这款字体时退到别的字体，照样该一个个往后排。
#[test]
fn ideographs_never_lose_their_width() {
    let mut text = TextSystem::new();
    let sample = "窗口透明（背后模糊）胃肯脊";
    let line = text.line(sample, 17.0, FontWeight::Regular);
    let glyphs = &line.glyphs;
    assert_eq!(glyphs.len(), sample.chars().count());
    for pair in glyphs.windows(2) {
        assert!(
            pair[1].x > pair[0].x,
            "「{}」和「{}」叠在一起",
            &sample[pair[0].start..pair[0].end],
            &sample[pair[1].start..pair[1].end]
        );
    }
}

/// 回退的最后一步（界面字体、各文字的回退、常用回退都没有的字挨个字体找）只加载有缺的字的字体，找到的记下来；
/// 哪款都没有的字也不把字体都加载一遍（vendor cosmic-text 的补丁：原来每款都整个加载、留着）。
#[test]
fn the_last_fallback_loads_only_faces_with_the_missing_char() {
    use cosmic_text::{fontdb, Attrs, Buffer, FontSystem, Metrics, PlatformFallback, Shaping};

    const LATIN: &[u8] = include_bytes!("../test-data/fonts/FiraSans-Regular.ttf");
    const ICONS: &[u8] = include_bytes!("../test-data/fonts/Iced-Icons.ttf");
    let mut db = fontdb::Database::new();
    // 一堆没有这个字的字体排在前面，有它的排在最后。
    for _ in 0..20 {
        db.load_font_data(LATIN.to_vec());
    }
    db.load_font_data(ICONS.to_vec());
    db.set_sans_serif_family("Fira Sans");
    let mut fonts =
        FontSystem::new_with_locale_and_db_and_fallback("en-US".into(), db, PlatformFallback);
    let mut faces_of = |text: &str| {
        let mut buffer = Buffer::new(&mut fonts, Metrics::new(14.0, 20.0));
        buffer.set_text(&mut fonts, text, &Attrs::new(), Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut fonts, false);
        let ids: Vec<_> = buffer
            .layout_runs()
            .flat_map(|run| run.glyphs.iter().map(|glyph| glyph.font_id))
            .collect();
        let names: Vec<String> = ids
            .iter()
            .filter_map(|id| fonts.db().face(*id))
            .map(|face| face.families[0].0.clone())
            .collect();
        (names, fonts.loaded_font_count())
    };
    let (names, loaded) = faces_of("a\u{e800}b");
    assert_eq!(names, ["Fira Sans", "Iced-Icons", "Fira Sans"]);
    assert_eq!(loaded, 2, "只加载了界面字体和有这个字的那款");
    let (_, loaded) = faces_of("\u{e801}\u{f8ff}");
    assert_eq!(
        loaded, 2,
        "记下的直接用；哪款都没有的字也不把别的字体加载进来"
    );
}

/// 界面字体没装、各回退也没有时，头一款照样随便挑一款没禁掉的（不能因为还不知道缺什么就一款都不给）。
#[test]
fn without_the_interface_font_the_first_installed_face_is_used() {
    use cosmic_text::{fontdb, Attrs, Buffer, FontSystem, Metrics, PlatformFallback, Shaping};

    const LATIN: &[u8] = include_bytes!("../test-data/fonts/FiraSans-Regular.ttf");
    let mut db = fontdb::Database::new();
    db.load_font_data(LATIN.to_vec());
    db.set_sans_serif_family("Not Installed Sans");
    let mut fonts =
        FontSystem::new_with_locale_and_db_and_fallback("en-US".into(), db, PlatformFallback);
    let mut buffer = Buffer::new(&mut fonts, Metrics::new(14.0, 20.0));
    buffer.set_text(&mut fonts, "abc", &Attrs::new(), Shaping::Advanced, None);
    buffer.shape_until_scroll(&mut fonts, false);
    let glyphs = buffer
        .layout_runs()
        .map(|run| run.glyphs.len())
        .sum::<usize>();
    assert_eq!(glyphs, 3);
}

/// 放不下的一行从中间省略：开头、结尾照原样，结尾紧跟着省略号（字宽的时候中间不空出一截），不画出给的宽度。
#[test]
fn a_line_too_long_keeps_both_ends_and_drops_the_middle() {
    let mut text = TextSystem::new();
    let color = Color::hex(0x336699);
    let clip = Rect::new(0, 0, WIDTH as i32, HEIGHT as i32);
    let size = 20.0;
    for content in [
        "/home/me/projects/alpha/beta/gamma/final-folder",
        "第四季度各地门店销售汇总最终版本第三稿.xlsx",
    ] {
        let line = text.line(content, size, FontWeight::Regular);
        for max_width in 150..175 {
            assert!(line.width() > max_width as f32 * 1.5);
            let mut fitted = Canvas::new(WIDTH, HEIGHT);
            line.draw_middle_fitted(&mut fitted.painter(clip), &mut text, 0, 0, max_width, color);
            let mut uncut = |x: i32| {
                let mut canvas = Canvas::new(WIDTH, HEIGHT);
                line.draw_fitted(&mut canvas.painter(clip), &mut text, x, 0, i32::MAX, color);
                canvas
            };
            let whole = uncut(0);
            let shifted = uncut((max_width as f32 - line.width()).floor() as i32);
            let column = |canvas: &Canvas, x: i32| -> Vec<[u8; 4]> {
                (0..HEIGHT).map(|y| canvas.rgba_at(x as u32, y)).collect()
            };
            let columns = |canvas: &Canvas, from: i32, to: i32| -> Vec<Vec<[u8; 4]>> {
                (from..to).map(|x| column(canvas, x)).collect()
            };
            let blank = column(&fitted, WIDTH as i32 - 1);
            let drawn = |canvas: &Canvas| -> Vec<i32> {
                let inked = |x: &i32| column(canvas, *x) != blank;
                (0..WIDTH as i32).filter(inked).collect()
            };
            assert!(
                columns(&fitted, 0, 24) == columns(&whole, 0, 24),
                "开头照原样"
            );
            let (ours, theirs) = (drawn(&fitted), drawn(&shifted));
            let (end, its_end) = (ours[ours.len() - 1] + 1, theirs[theirs.len() - 1] + 1);
            let tail = columns(&fitted, end - 24, end);
            assert!(
                tail == columns(&shifted, its_end - 24, its_end),
                "结尾照原样"
            );
            assert!(end <= max_width, "不画出给的宽度");
            assert!(
                end > max_width - size as i32 - 4,
                "地方用足：{end} / {max_width}"
            );
            let widest = ours.windows(2).map(|pair| pair[1] - pair[0]).max();
            assert!(widest < Some(size as i32 / 2), "中间不空着：{widest:?}");
        }
    }
}

/// 终端的一段字按格子画：格子比字宽、比字窄时，第 n 个字都画在第 n 格里，不跟着字宽越走越偏。
#[test]
fn text_drawn_in_cells_keeps_each_letter_in_its_own_cell() {
    let mut text = TextSystem::new();
    let style = crate::FontStyle {
        monospace: true,
        ..crate::FontStyle::default()
    };
    let line = text.rich_line(&[("IIIIIIIIIIIIIIIIIIII", style)], 16.0);
    let advance = line.width() / 20.0;
    for cell in [advance * 1.3, advance * 0.8] {
        let mut canvas = Canvas::new(WIDTH, HEIGHT);
        line.draw_in_cells(
            &mut canvas.painter(Rect::new(0, 0, WIDTH as i32, HEIGHT as i32)),
            &mut text,
            (0.0, 0),
            cell,
            Color::hex(0xff0000),
        );
        // 最后一格的中间有字，再往右一格没有。
        let last = (19.0 * cell) as i32;
        let after = (20.0 * cell).ceil() as i32 + 1;
        assert!(
            tints(&canvas, last, (20.0 * cell) as i32).0,
            "第 20 个字在第 20 格里（格宽 {cell}）"
        );
        assert!(
            !tints(&canvas, after, WIDTH as i32).0,
            "第 20 格右边没有字（格宽 {cell}）"
        );
    }
}

#[test]
fn a_tab_is_four_spaces_wide() {
    let mut text = TextSystem::new();
    let mut width = |words: &str| text.line(words, 14.0, FontWeight::Regular).width();
    let (tab, spaces) = (width("\ta"), width("    a"));
    assert!((tab - spaces).abs() < 0.5, "{tab} 和 {spaces}");
}

/// 名字里的换行、控制字符画成看得见的符号，后面的字还在这一行里，不会掉到看不见的下一行。
#[test]
fn a_line_break_in_a_name_stays_on_the_line() {
    let mut text = TextSystem::new();
    let broken = text.line("a\nb\u{1b}c\r", 20.0, FontWeight::Regular);
    let drawn = text.line("a␊b␛c␍", 20.0, FontWeight::Regular);
    assert_eq!(broken.width(), drawn.width());
    assert!(broken.width() > text.line("abc", 20.0, FontWeight::Regular).width());
}

/// 不成对的谚文字母（开头的辅音后面直接跟收尾的辅音）也排得下来：它们拼不成一个字，不能硬拼出一个不存在的。
#[test]
fn hangul_letters_that_do_not_pair_up_are_laid_out() {
    let mut text = TextSystem::new();
    for loose in ["\u{1112}\u{1191}", "\u{ac00}\u{1161}", "\u{1100}\u{11a8}"] {
        assert!(text.line(loose, 20.0, FontWeight::Regular).width() > 0.0);
    }
}

/// 分段字符前后方向不一样（英文、希伯来文）也排得下来：文件名、文章里都可以有，上游在这里断言失败，程序就没了。
#[test]
fn a_separator_between_two_directions_is_laid_out() {
    let mut text = TextSystem::new();
    for separator in [
        '\u{1c}', '\u{1d}', '\u{1e}', '\u{85}', '\u{2029}', '\r', '\n',
    ] {
        let mixed = format!("abc{separator}שלום{separator}def");
        assert!(text.line(&mixed, 20.0, FontWeight::Regular).width() > 0.0);
        let paragraph = text.paragraph(&mixed, 20.0, FontWeight::Regular, Some(80.0));
        assert!(paragraph.caret(mixed.len()).x > 0.0);
    }
}

/// 照字母表接起来的字和交给排版库从头排的一样：字形、位置、宽，每个字号、每种粗细，连着的空格、结尾的空格也是。
#[test]
fn plain_words_put_together_from_letters_match_shaping_them() {
    let mut text = TextSystem::new();
    let every: String = (' '..='~').collect();
    for words in [
        "2026-12-29  14:05 ",
        "Weekly AV To. report (final).pdf",
        "",
        " ",
        &every,
    ] {
        for weight in [FontWeight::Regular, FontWeight::Medium] {
            for size in [11.0, 13.5, 27.0] {
                let joined = text.plain_row(words, size, weight);
                let shaped = text.shaped_row(words, size, weight);
                assert!(
                    (joined.width - shaped.width).abs() < 0.01,
                    "{words:?} {} {}",
                    joined.width,
                    shaped.width
                );
                assert_eq!(joined.glyphs.len(), shaped.glyphs.len(), "{words:?}");
                for (glyph, shaped) in joined.glyphs.iter().zip(&shaped.glyphs) {
                    assert!((glyph.x - shaped.x).abs() < 0.01, "{words:?}");
                    let of = |glyph: &cosmic_text::LayoutGlyph| {
                        let key = glyph.physical((0.0, 0.0), 1.0).cache_key;
                        (
                            key.font_id,
                            key.glyph_id,
                            key.font_size_bits,
                            key.font_weight,
                            key.flags,
                        )
                    };
                    assert_eq!(of(glyph), of(shaped), "{words:?}");
                    assert_eq!((glyph.start, glyph.end), (shaped.start, shaped.end));
                }
            }
        }
    }
}

/// 只重画一行字下面（旁边那一行变了）时，这一行伸过去的笔画也要补上：阿拉伯字母下面的点不能被擦掉。
#[test]
fn letters_that_stick_out_of_their_line_survive_a_repaint_next_to_it() {
    let mut text = TextSystem::new();
    let black = Color::hex(0x000000);
    for words in ["عربي", "བརྒྱུད"] {
        let line = text.line(words, 13.0, FontWeight::Regular);
        let block = text.paragraph(words, 13.0, FontWeight::Regular, None);
        assert_eq!(line.overhang(), block.overhang(), "{words:?}");
        let below = 10 + line.height() as i32;
        let whole = Rect::new(0, 0, WIDTH as i32, HEIGHT as i32);
        // 紧挨着行底的一块本来就算碰到这一行，再隔开一行像素的才靠伸出去多远来认。
        let edges = [0, 9, 10, below, below + 1, HEIGHT as i32];
        let parts: Vec<Rect> = (edges.windows(2))
            .map(|edge| Rect::from_edges(0, edge[0], WIDTH as i32, edge[1]))
            .collect();
        let mut painted = |areas: &[Rect]| {
            let mut canvases = [Canvas::new(WIDTH, HEIGHT), Canvas::new(WIDTH, HEIGHT)];
            for area in areas {
                for canvas in &mut canvases {
                    canvas.painter(*area).fill_rect(whole, Color::hex(0xffffff));
                }
                let [one, many] = &mut canvases;
                line.draw(&mut one.painter(*area), &mut text, 10, 10, black);
                block.draw(&mut many.painter(*area), &mut text, (10, 10), black);
            }
            canvases
        };
        for (at_once, in_parts) in painted(&[whole]).iter().zip(&painted(&parts)) {
            let differs = |&(x, y): &(u32, u32)| at_once.rgba_at(x, y) != in_parts.rgba_at(x, y);
            let mut pixels = (0..HEIGHT).flat_map(|y| (0..WIDTH).map(move |x| (x, y)));
            assert_eq!(pixels.find(differs), None, "{words:?}");
        }
    }
}
