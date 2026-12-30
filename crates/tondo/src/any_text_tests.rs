//! 什么字都排得了、画得了：文件名、文章里可以有任何字符，哪一个让程序崩了，那个文件夹、那篇文章就再也打不开。

use std::num::NonZeroUsize;
use std::ops::RangeInclusive;
use std::time::{Duration, Instant};

use super::*;
use crate::paragraph::tests::assert_counted_right;
use crate::{Canvas, Paragraph};

/// 容易出事的几种：控制字符、分段分行的、改方向的、看不见的、叠在上面的、拼起来的表情、从右往左的、要连写的。
const TROUBLE: [RangeInclusive<u32>; 14] = [
    0x00..=0x1F,
    0x7F..=0xA0,
    0x300..=0x36F,
    0x590..=0x6FF,
    0x900..=0x97F,
    0xE00..=0xFFF,
    0x1100..=0x11FF,
    0x2000..=0x206F,
    0x3040..=0x30FF,
    0xAC00..=0xD7A3,
    0xFE00..=0xFE0F,
    0xFFF0..=0xFFFF,
    0x1F1E6..=0x1F64F,
    0xE0000..=0xE01EF,
];

/// 每次一样的随机数。
struct Dice(u64);

impl Dice {
    fn below(&mut self, sides: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (self.0 >> 33) as usize % sides
    }

    fn text(&mut self) -> String {
        let mut text = String::new();
        for _ in 0..self.below(24) {
            let kind = self.below(TROUBLE.len() + 4);
            for _ in 0..=self.below(4) {
                let code = match TROUBLE.get(kind) {
                    Some(range) => range.start() + self.below(range.clone().count()) as u32,
                    None if kind.is_multiple_of(2) => 0x20 + self.below(95) as u32,
                    None => self.below(0x11_0000) as u32,
                };
                // 代理码位不是字。
                text.extend(char::from_u32(code));
            }
        }
        text
    }

    /// 在字和字之间切成几截，各截随便什么字体。
    fn spans<'a>(&mut self, text: &'a str) -> Vec<(&'a str, FontStyle)> {
        let mut spans = Vec::new();
        let mut rest = text;
        while !rest.is_empty() {
            let cut = rest.char_indices().nth(1 + self.below(12));
            let (part, after) = rest.split_at(cut.map_or(rest.len(), |(at, _)| at));
            let style = FontStyle {
                weight: [FontWeight::Regular, FontWeight::Bold][self.below(2)],
                italic: self.below(3) == 0,
                monospace: self.below(3) == 0,
                level: [Level::Baseline, Level::Baseline, Level::Above, Level::Below]
                    [self.below(4)],
                gap: self.below(4) == 0,
            };
            spans.push((part, style));
            rest = after;
        }
        spans
    }
}

/// 光标、选区、点击在每个字上都问一遍，再画出来。
fn use_paragraph(
    paragraph: &Paragraph,
    dice: &mut Dice,
    canvas: &mut Canvas,
    system: &mut TextSystem,
) {
    let text = paragraph.text();
    let bytes: Vec<usize> = text.char_indices().map(|(at, _)| at).collect();
    for byte in bytes.iter().copied().chain([text.len()]) {
        let caret = paragraph.caret(byte);
        assert!(caret.x.is_finite() && caret.top.is_finite());
        assert!(text.is_char_boundary(paragraph.vertical(byte, 1, caret.x)));
        assert!(text.is_char_boundary(paragraph.vertical(byte, -1, caret.x)));
        let (word, line) = (paragraph.word_at(byte), paragraph.line_at(byte));
        assert!(text.get(word).is_some() && text.get(line).is_some());
        paragraph.spans(byte..text.len());
    }
    let (x, y) = (dice.below(200) as f32, dice.below(200) as f32);
    assert!(text.is_char_boundary(paragraph.hit(x, y)));
    let mut painter = canvas.painter(Rect::new(0, 0, 200, 60));
    paragraph.draw(&mut painter, system, (0, 0), Color::hex(0xffffff));
}

/// 每个看得见的字从哪个字节开始，按字节的先后。
fn drawn(paragraph: &Paragraph) -> Vec<usize> {
    let text = paragraph.text();
    let mut bytes: Vec<usize> = paragraph.places().iter().map(|place| place.byte).collect();
    bytes.retain(|byte| !text[*byte..].starts_with(char::is_whitespace));
    bytes.sort_unstable();
    bytes.dedup();
    bytes
}

/// 平时过头两百段；`ANY_TEXT_SECONDS=60` 连着过这么久，`ANY_TEXT_SEED` 从第几段起。
#[test]
fn any_text_lays_out_and_draws() {
    let lasting = std::env::var("ANY_TEXT_SECONDS")
        .ok()
        .map(|seconds| Duration::from_secs(seconds.parse().expect("几秒")));
    let first: u64 = match std::env::var("ANY_TEXT_SEED") {
        Ok(seed) => seed.parse().expect("第几段"),
        Err(_) => 1,
    };
    let started = Instant::now();
    let mut system = TextSystem::new();
    let mut canvas = Canvas::new(200, 60);
    let mut done = 0_u64;
    while lasting.map_or(done < 200, |lasting| started.elapsed() < lasting) {
        let seed = first + done;
        let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let text = dice.text();
        // 崩了时看得到是哪一段。
        println!("ANY_TEXT_SEED={seed} {text:?}");
        // 一行字排成了几行的话，这里面自己会停下（调试构建）。
        let line = system.line(&text, 14.0, FontWeight::Regular);
        assert!(line.width().is_finite());
        let spans = dice.spans(&text);
        let rich = system.rich_line(&spans, 14.0);
        let mut painter = canvas.painter(Rect::new(0, 0, 200, 60));
        let color = Color::hex(0xffffff);
        line.draw_middle_fitted(&mut painter, &mut system, 0, 0, 120, color);
        rich.draw_spans(&mut painter, &mut system, (0, 20), 120, &[color]);
        drop(painter);
        let width = dice.below(300) as f32;
        let lines = NonZeroUsize::new(1 + dice.below(4)).expect("至少一行");
        let clamped = system.clamped_paragraph(&text, 14.0, FontWeight::Regular, width, lines);
        let rows = (clamped.height() / clamped.line_height()).round() as usize;
        assert!(rows <= lines.get(), "最多 {lines} 行，排出了 {rows} 行");
        let whole = system.paragraph(&text, 14.0, FontWeight::Regular, None);
        let wrapped = system.paragraph(&text, 14.0, FontWeight::Regular, Some(width));
        assert_eq!(drawn(&whole), drawn(&wrapped), "折行一个字不少");
        for paragraph in [
            whole,
            wrapped,
            system.rich_paragraph(&spans, 14.0, Some(width)),
            clamped,
        ] {
            assert_counted_right(&mut system, &paragraph);
            use_paragraph(&paragraph, &mut dice, &mut canvas, &mut system);
        }
        done += 1;
    }
    println!("过了 {done} 段");
}
