//! 多行的一段字：按宽度折行，能画选中的底色、按位置找字、算光标在哪、上下挪光标。位置都用整段字
//! 里的字节下标，和 [`crate::TextEdit`] 一样。

use std::ops::Range;

use cosmic_text::{Buffer, Cursor, LayoutGlyph, LayoutRun, Metrics, Wrap};
use unicode_segmentation::UnicodeSegmentation;

use crate::text::{
    draw_runs, record_glyph, shaping_for, FontWeight, LineBox, TextSystem, LINE_HEIGHT,
};
use crate::{Color, Painter, Rect};

/// 排好、折好行的一段字。宽度变了要重新排（[`TextSystem::paragraph`]）。
pub struct Paragraph {
    buffer: Buffer,
    text: String,
    /// 按换行符分开的每一行在整段字里从哪个字节开始。
    starts: Vec<usize>,
    width: f32,
    height: f32,
    line_height: f32,
}

/// 段落里几个字排好的样子（字形、在段落里的位置）另存的一份：段落换掉以后还能照原样画（删掉的字往下掉着淡出）。
#[derive(Clone)]
pub struct Glyphs {
    glyphs: Vec<(usize, LayoutGlyph, LineBox)>,
}

/// 一个字在段落里占的地方（物理像素，相对段落左上角）：`byte` 是它在整段字里从哪个字节开始。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphPlace {
    pub byte: usize,
    pub x: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

/// 一个字这一帧怎么画：离排好的地方挪多少（整像素，字形本来就画在整像素上）、多浓。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphLook {
    pub offset: (i32, i32),
    pub alpha: f32,
}

/// 光标那一道竖线在段落里的位置（物理像素，相对段落左上角）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Caret {
    pub x: f32,
    pub top: f32,
    pub height: f32,
}

impl TextSystem {
    /// 排好一段字（`size` 是物理像素下的字号）。给了 `width` 就按它折行，不给就只在换行符处
    /// 换行（单行输入框）。
    pub fn paragraph(
        &mut self,
        text: &str,
        size: f32,
        weight: FontWeight,
        width: Option<f32>,
    ) -> Paragraph {
        let metrics = Metrics::new(size, (size * LINE_HEIGHT).ceil());
        let fonts = self.fonts();
        let mut buffer = Buffer::new(fonts, metrics);
        buffer.set_wrap(fonts, Wrap::WordOrGlyph);
        buffer.set_size(fonts, width.map(|width| width.max(1.0)), None);
        buffer.set_text(
            fonts,
            text,
            &TextSystem::attrs(weight),
            shaping_for(text),
            None,
        );
        buffer.shape_until_scroll(fonts, false);
        let (mut widest, mut bottom) = (0.0_f32, 0.0_f32);
        for run in buffer.layout_runs() {
            widest = widest.max(run.line_w);
            bottom = bottom.max(run.line_top + run.line_height);
        }
        let starts = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(at, _)| at + 1))
            .collect();
        Paragraph {
            buffer,
            text: text.to_owned(),
            starts,
            width: widest,
            height: bottom.max(metrics.line_height),
            line_height: metrics.line_height,
        }
    }
}

impl Paragraph {
    /// 最宽那一行有多宽。
    pub fn width(&self) -> f32 {
        self.width
    }

    pub fn height(&self) -> f32 {
        self.height
    }

    pub fn line_height(&self) -> f32 {
        self.line_height
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    fn cursor(&self, byte: usize) -> Cursor {
        let byte = byte.min(self.text.len());
        let line = self.starts.partition_point(|start| *start <= byte) - 1;
        Cursor::new(line, byte - self.starts[line])
    }

    fn byte(&self, cursor: Cursor) -> usize {
        (self.starts[cursor.line] + cursor.index).min(self.text.len())
    }

    /// 以 `origin` 为左上角画。
    pub fn draw(
        &self,
        painter: &mut Painter,
        text: &mut TextSystem,
        origin: (i32, i32),
        color: Color,
    ) {
        draw_runs(&self.buffer, painter, text, origin, &[color], f32::INFINITY);
    }

    /// 和 [`Self::draw`] 一样画，`moving` 里那几个字节开头的字按 `look` 挪一挪、淡一淡（打字时新字淡入、
    /// 后面的字滑过去）。只问这几个字：长段落里别的行照样按可见范围跳过。
    pub fn draw_with(
        &self,
        painter: &mut Painter,
        text: &mut TextSystem,
        origin: (i32, i32),
        color: Color,
        moving: Range<usize>,
        mut look: impl FnMut(usize) -> GlyphLook,
    ) {
        let clip = painter.clip();
        for run in self.buffer.layout_runs() {
            let (line, start) = (LineBox::of(&run), self.starts[run.line_i]);
            // 挪着的字可能从看不见的行挪进来：有它们的行不跳过。
            let moves = run
                .glyphs
                .iter()
                .any(|glyph| moving.contains(&(start + glyph.start)));
            if !moves && !line.meets(clip, origin.1) {
                continue;
            }
            for glyph in run.glyphs {
                let byte = start + glyph.start;
                let GlyphLook { offset, alpha } = match moving.contains(&byte) {
                    true => look(byte),
                    false => GlyphLook {
                        offset: (0, 0),
                        alpha: 1.0,
                    },
                };
                if alpha > 0.0 {
                    let at = (origin.0 + offset.0, origin.1 + offset.1);
                    record_glyph(
                        painter,
                        text,
                        glyph,
                        line,
                        at,
                        color.with_alpha(color.a * alpha),
                    );
                }
            }
        }
    }

    /// 从 `keep` 的那些字节开头的字照现在排的样子另存一份。
    pub fn glyphs(&self, keep: impl Fn(usize) -> bool) -> Glyphs {
        let glyphs = self
            .placed()
            .filter(|(byte, ..)| keep(*byte))
            .map(|(byte, glyph, line)| (byte, glyph.clone(), line))
            .collect();
        Glyphs { glyphs }
    }

    /// 每个字占的地方，按排出来的先后（从右往左排的字不按字节的先后）。
    pub fn places(&self) -> Vec<GlyphPlace> {
        self.placed()
            .map(|(byte, glyph, line)| place(byte, glyph, line))
            .collect()
    }

    fn placed(&self) -> impl Iterator<Item = (usize, &LayoutGlyph, LineBox)> {
        self.buffer.layout_runs().flat_map(move |run| {
            let (line, start) = (LineBox::of(&run), self.starts[run.line_i]);
            run.glyphs
                .iter()
                .map(move |glyph| (start + glyph.start, glyph, line))
        })
    }

    /// `range` 那几段字在每个排出来的行上占的地方（物理像素，相对段落左上角）：铺选中的底色、
    /// 画拼字的下划线用。选到行尾换行处的那一行留一点宽度，看得出连着下一行。
    pub fn spans(&self, range: Range<usize>) -> Vec<Rect> {
        if range.is_empty() {
            return Vec::new();
        }
        let (start, end) = (self.cursor(range.start), self.cursor(range.end));
        self.buffer
            .layout_runs()
            .filter_map(|run| {
                let (x, width) = run.highlight(start, end)?;
                let width = if width < 1.0 {
                    self.line_height / 3.0
                } else {
                    width
                };
                Some(Rect::new(
                    x.round() as i32,
                    run.line_top.round() as i32,
                    width.round() as i32,
                    self.line_height as i32,
                ))
            })
            .collect()
    }

    /// 离 `(x, y)` 最近的字和字之间的位置（相对段落左上角）。
    pub fn hit(&self, x: f32, y: f32) -> usize {
        match self.buffer.hit(x, y.max(0.0)) {
            Some(cursor) => self.byte(cursor),
            None => self.text.len(),
        }
    }

    /// 光标放在 `byte` 前面时那一道竖线在哪。折行处的位置算在下一行的开头。
    pub fn caret(&self, byte: usize) -> Caret {
        let cursor = self.cursor(byte);
        let runs: Vec<LayoutRun<'_>> = self
            .buffer
            .layout_runs()
            .filter(|run| run.line_i == cursor.line)
            .collect();
        let caret = |x: f32, run: &LayoutRun<'_>| Caret {
            x,
            top: run.line_top,
            height: self.line_height,
        };
        for (index, run) in runs.iter().enumerate() {
            let last = index + 1 == runs.len();
            let end = run.glyphs.last().map_or(0, |glyph| glyph.end);
            if cursor.index < end || last {
                let x = run
                    .glyphs
                    .iter()
                    .find(|glyph| glyph.start >= cursor.index)
                    .map_or(run.line_w, |glyph| glyph.x);
                return caret(x, run);
            }
        }
        Caret {
            x: 0.0,
            top: 0.0,
            height: self.line_height,
        }
    }

    /// 从 `byte` 往下（正数）或往上（负数）挪 `lines` 个排出来的行，尽量停在横坐标 `x` 附近；
    /// 到头了停在第一行开头、最后一行末尾。
    pub fn vertical(&self, byte: usize, lines: i32, x: f32) -> usize {
        let caret = self.caret(byte);
        let target = caret.top + caret.height / 2.0 + lines as f32 * self.line_height;
        if target < 0.0 {
            return 0;
        }
        if target > self.height {
            return self.text.len();
        }
        self.hit(x, target)
    }

    /// `byte` 所在的词（标点、空白各自算一段）：双击选词用。
    pub fn word_at(&self, byte: usize) -> Range<usize> {
        self.text
            .split_word_bound_indices()
            .map(|(start, word)| start..start + word.len())
            .find(|range| range.contains(&byte))
            .unwrap_or(self.text.len()..self.text.len())
    }

    /// `byte` 所在的那一行（按换行符分的，不含换行符）：三击选一行用。
    pub fn line_at(&self, byte: usize) -> Range<usize> {
        let line = self.cursor(byte).line;
        let end = self
            .starts
            .get(line + 1)
            .map_or(self.text.len(), |next| next - 1);
        self.starts[line]..end
    }
}

fn place(byte: usize, glyph: &LayoutGlyph, line: LineBox) -> GlyphPlace {
    GlyphPlace {
        byte,
        x: glyph.x,
        top: line.top,
        width: glyph.w,
        height: line.height,
    }
}

impl Glyphs {
    pub fn is_empty(&self) -> bool {
        self.glyphs.is_empty()
    }

    /// 存下来时每个字占的地方。
    pub fn places(&self) -> impl Iterator<Item = GlyphPlace> + '_ {
        self.glyphs
            .iter()
            .map(|(byte, glyph, line)| place(*byte, glyph, *line))
    }

    /// 照存下来时的位置画，原来段落的左上角在 `origin`。
    pub fn draw(
        &self,
        painter: &mut Painter,
        text: &mut TextSystem,
        origin: (i32, i32),
        color: Color,
    ) {
        for (_, glyph, line) in &self.glyphs {
            record_glyph(painter, text, glyph, *line, origin, color);
        }
    }
}

#[cfg(test)]
#[path = "paragraph_tests.rs"]
mod tests;
