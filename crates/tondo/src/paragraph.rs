//! 多行的一段字：按宽度折行，能画选中的底色、按位置找字、算光标在哪、上下挪光标。位置都用整段字
//! 里的字节下标，和 [`crate::TextEdit`] 一样。

use std::num::NonZeroUsize;
use std::ops::Range;

use cosmic_text::{
    Attrs, AttrsList, Buffer, BufferLine, CacheKeyFlags, Cursor, LayoutGlyph, LayoutRun,
    LineEnding, Metrics, Wrap,
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthChar;

use crate::text::{
    draw_runs, line_height, record_glyph, shaping_for, visible_controls, FontStyle, FontWeight,
    LineBox, TextSystem, TAB_WIDTH,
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

impl Paragraph {
    /// 每行在 `width` 宽里居中（空着的提示、出错的说明用）。不重新折行：`width` 不能比排的时候窄。
    pub fn center_lines(&mut self, system: &mut TextSystem, width: f32) {
        let fonts = system.fonts();
        for line in &mut self.buffer.lines {
            line.set_align(Some(cosmic_text::Align::Center));
        }
        // 比最宽那行多一点点：浮点误差不让最宽那行折下来。
        self.buffer
            .set_size(fonts, Some(width.max(self.width) + 0.01), None);
        self.buffer.shape_until_scroll(fonts, false);
    }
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
        self.rich_paragraph(&[(text, weight.into())], size, width)
    }

    /// 排好一段分几截的字：各截自己的字体，画的时候各截自己的颜色（[`Paragraph::draw_spans`]，按截的先后给）。
    /// 位置都按连起来的整段字算。
    pub fn rich_paragraph(
        &mut self,
        spans: &[(&str, FontStyle)],
        size: f32,
        width: Option<f32>,
    ) -> Paragraph {
        let metrics = Metrics::new(size, line_height(size));
        let text: String = spans.iter().map(|(text, _)| *text).collect();
        let starts: Vec<usize> = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(at, _)| at + 1))
            .collect();
        let mut end = 0;
        let mut pieces: Vec<Piece> = spans
            .iter()
            .enumerate()
            .map(|(index, (part, style))| {
                end += part.len();
                (end, TextSystem::attrs(*style).metadata(index))
            })
            .collect();
        let mut buffer = self.shape(&text, &starts, &pieces, metrics, width);
        // 汉字、假名这些没有斜体字形，回退时排版库只找同样是斜体的字体，找不到就成了方框：这几个字改用正体的
        // 字形、画的时候斜过来，和常见桌面的做法一样。
        let missing = missing_in_italic(&buffer, &starts, spans);
        if !missing.is_empty() {
            pieces = slanted_upright(&pieces, &missing, spans);
            buffer = self.shape(&text, &starts, &pieces, metrics, width);
        }
        let (mut widest, mut bottom) = (0.0_f32, 0.0_f32);
        for run in buffer.layout_runs() {
            widest = widest.max(run.line_w);
            bottom = bottom.max(run.line_top + run.line_height);
        }
        Paragraph {
            buffer,
            text,
            starts,
            width: widest,
            height: bottom.max(metrics.line_height),
            line_height: metrics.line_height,
        }
    }

    /// 按 `width` 折行、最多 `lines` 行的一段字（图标下面的文件名）。排不下时前几行不动，最后一行去掉中间换成省略号：
    /// 开头前几行已经看得到，留下的多半给结尾（扩展名）。名字里的换行画成符号，不另起一行（[`visible_controls`]）。
    ///
    /// 只排露得出来的那几行：名字可以有两百多个字，一屏上百个都整条排要几十毫秒。
    pub fn clamped_paragraph(
        &mut self,
        text: &str,
        size: f32,
        weight: FontWeight,
        width: f32,
        lines: NonZeroUsize,
    ) -> Paragraph {
        let text = &*visible_controls(text);
        // 再窄一行也排一个字。
        let row = (width / size).max(1.0);
        let mut ems = row * (lines.get() as f32 + 0.5);
        let (start, ends) = loop {
            let part = roughly_first(text, ems);
            let laid = self.paragraph(part, size, weight, Some(width));
            let ends = laid.row_ends();
            let whole = part.len() == text.len();
            if whole && ends.len() <= lines.get() {
                return laid;
            }
            // 超出去了，前几行断在哪就定了：后面还有多少字都一样。
            if whole || ends.len() > lines.get() {
                break (laid, ends);
            }
            ems *= 1.5;
        };
        let kept = &ends[..lines.get() - 1];
        let last = kept.last().copied().unwrap_or(0);
        let room = (width - self.ellipsis(size, weight).width()).max(0.0);
        let share = room / (lines.get() + 1) as f32;
        let mut used = 0.0;
        let mut fits = |glyph_width: f32, limit: f32| {
            let fits = used + glyph_width <= limit;
            if fits {
                used += glyph_width;
            }
            fits
        };
        let head = start
            .clusters()
            .into_iter()
            .skip_while(|(bytes, _)| bytes.start < last)
            .take_while(|(_, wide)| fits(*wide, share))
            .last()
            .map_or(last, |(bytes, _)| bytes.end);
        let rest = &text[head..];
        let mut ems = row * 1.25;
        let mut tail = loop {
            let part = roughly_last(rest, ems);
            // 排成一行来量：折行的地方空格没有宽度。
            let clusters = self.paragraph(part, size, weight, None).clusters();
            let mut used = used;
            let fitting = clusters
                .iter()
                .rev()
                .take_while(|(_, wide)| {
                    used += wide;
                    used <= room
                })
                .count();
            let left_out = clusters.len() - fitting;
            if left_out > 0 || part.len() == rest.len() {
                break clusters
                    .get(left_out)
                    .map_or("", |(bytes, _)| &part[bytes.start..]);
            }
            ems *= 1.5;
        };
        // 每行各自断开、不再折行：重排时一定还是这几行。
        let mut shown = String::with_capacity(head + tail.len() + 2 * lines.get());
        let mut from = 0;
        for end in kept {
            shown.push_str(text[from..*end].trim());
            shown.push('\n');
            from = *end;
        }
        shown.push_str(text[last..head].trim_start());
        shown.push('…');
        let before_tail = shown.len();
        loop {
            shown.push_str(tail);
            let laid = self.paragraph(&shown, size, weight, None);
            // 从中间断开的阿拉伯字母换了连写的样子，会比量的宽一点：再少留一个字。
            let last_row = laid
                .buffer
                .layout_runs()
                .last()
                .map_or(0.0, |run| run.line_w);
            let Some(first) = tail.graphemes(true).next().filter(|_| last_row > width) else {
                return laid;
            };
            tail = &tail[first.len()..];
            shown.truncate(before_tail);
        }
    }

    /// 每一行自己断好交给排版库：它除了 `\n` 还在 `\r`、U+001C、U+0085、U+2029 这些地方断行，和 `starts` 对不上，
    /// 光标、选区就落到别的字上，甚至越界。
    fn shape(
        &mut self,
        text: &str,
        starts: &[usize],
        pieces: &[Piece],
        metrics: Metrics,
        width: Option<f32>,
    ) -> Buffer {
        let shaping = shaping_for(text);
        let line = |(row, start): (usize, &usize)| {
            let line = match starts.get(row + 1) {
                // `\r\n` 换行的，`\r` 不算这一行的字。
                Some(next) => {
                    let line = &text[*start..next - 1];
                    line.strip_suffix('\r').unwrap_or(line)
                }
                None => &text[*start..],
            };
            let attrs = match pieces {
                [(_, attrs)] => AttrsList::new(attrs),
                _ => attrs_within(pieces, *start..*start + line.len()),
            };
            BufferLine::new(line, LineEnding::Lf, attrs, shaping)
        };
        let fonts = self.fonts();
        let mut buffer = Buffer::new(fonts, metrics);
        buffer.set_tab_width(fonts, TAB_WIDTH);
        buffer.set_wrap(fonts, Wrap::WordOrGlyph);
        buffer.set_size(fonts, width.map(|width| width.max(1.0)), None);
        buffer.lines = starts.iter().enumerate().map(line).collect();
        buffer.shape_until_scroll(fonts, false);
        buffer
    }
}

/// 一个字大概几个字号宽：汉字、表情一个，字母半个，叠在别的字上的不占。
fn roughly_wide(c: char) -> f32 {
    c.width().unwrap_or(0) as f32 / 2.0
}

/// `text` 开头大概 `ems` 个字号宽的一截。只是估的，排出来不够宽要再多拿。
fn roughly_first(text: &str, ems: f32) -> &str {
    let mut wide = 0.0;
    let end = text.char_indices().find(|(_, c)| {
        wide += roughly_wide(*c);
        wide > ems
    });
    &text[..end.map_or(text.len(), |(at, _)| at)]
}

/// 同 [`roughly_first`]，`text` 末尾的一截。
fn roughly_last(text: &str, ems: f32) -> &str {
    let mut wide = 0.0;
    let before = text.char_indices().rev().find(|(_, c)| {
        wide += roughly_wide(*c);
        wide > ems
    });
    &text[before.map_or(0, |(at, c)| at + c.len_utf8())..]
}

/// `pieces` 落在 `line` 这一行里的那几截，位置从行首算。
fn attrs_within(pieces: &[Piece], line: Range<usize>) -> AttrsList {
    let mut attrs = AttrsList::new(&TextSystem::attrs(FontStyle::default()));
    let first = pieces.partition_point(|(end, _)| *end <= line.start);
    let mut start = line.start;
    for (end, piece) in &pieces[first..] {
        if start >= line.end {
            break;
        }
        let end = *end.min(&line.end);
        attrs.add_span(start - line.start..end - line.start, piece);
        start = end;
    }
    attrs
}

/// 排一段字时的一截：到整段字的第几个字节、用什么字体（截的下标记在 metadata 里，画的时候按它取颜色）。
type Piece = (usize, Attrs<'static>);

/// 斜体的截里字体没有的字（字形编号是 0）在整段字里的字节范围，挨着的并成一段。
fn missing_in_italic(
    buffer: &Buffer,
    starts: &[usize],
    spans: &[(&str, FontStyle)],
) -> Vec<Range<usize>> {
    if !spans.iter().any(|(_, style)| style.italic) {
        return Vec::new();
    }
    let mut missing: Vec<Range<usize>> = Vec::new();
    for run in buffer.layout_runs() {
        let line = starts[run.line_i];
        for glyph in run.glyphs {
            if glyph.glyph_id != 0 || !spans[glyph.metadata].1.italic {
                continue;
            }
            let range = line + glyph.start..line + glyph.end;
            match missing.last_mut() {
                Some(last) if last.end == range.start => last.end = range.end,
                _ => missing.push(range),
            }
        }
    }
    missing
}

/// `pieces` 在 `missing` 那几段切开，那几段换成正体的字形、画的时候斜过来（还记着原来那一截的下标）。
fn slanted_upright(
    pieces: &[Piece],
    missing: &[Range<usize>],
    spans: &[(&str, FontStyle)],
) -> Vec<Piece> {
    let mut cut = Vec::with_capacity(pieces.len() + 2 * missing.len());
    let mut start = 0;
    for (end, attrs) in pieces {
        let style = spans[attrs.metadata].1;
        let upright = TextSystem::attrs(FontStyle {
            italic: false,
            ..style
        })
        .metadata(attrs.metadata)
        .cache_key_flags(CacheKeyFlags::FAKE_ITALIC);
        let mut at = start;
        for range in missing
            .iter()
            .filter(|range| range.start < *end && range.end > start)
        {
            if range.start > at {
                cut.push((range.start, attrs.clone()));
            }
            at = range.end.min(*end);
            cut.push((at, upright.clone()));
        }
        if *end > at {
            cut.push((*end, attrs.clone()));
        }
        start = *end;
    }
    cut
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
        self.draw_spans(painter, text, origin, &[color]);
    }

    /// 分截排的字（[`TextSystem::rich_paragraph`]）各截用自己的颜色画，`colors` 按截的先后给。
    pub fn draw_spans(
        &self,
        painter: &mut Painter,
        text: &mut TextSystem,
        origin: (i32, i32),
        colors: &[Color],
    ) {
        draw_runs(&self.buffer, painter, text, origin, colors, f32::INFINITY);
    }

    /// 和 [`Self::draw_spans`] 一样画，`moving` 里那几个字节开头的字按 `look` 挪一挪、淡一淡（打字时新字淡入、
    /// 后面的字滑过去）。只问这几个字：长段落里别的行照样按可见范围跳过。
    pub fn draw_with(
        &self,
        painter: &mut Painter,
        text: &mut TextSystem,
        origin: (i32, i32),
        colors: &[Color],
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
                    let color = colors[glyph.metadata.min(colors.len() - 1)];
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

    /// 排出来的每一行到哪个字节。有的行一个字形都没有（全是看不见的字），停在上一行停的地方。
    fn row_ends(&self) -> Vec<usize> {
        let mut end = 0;
        self.buffer
            .layout_runs()
            .map(|run| {
                let start = self.starts[run.line_i];
                let in_row = run.glyphs.iter().map(|glyph| start + glyph.end);
                end = in_row.fold(end, usize::max);
                end
            })
            .collect()
    }

    /// 每一簇字形（一个字连同叠在上面的）从哪个字节到哪个字节、多宽，按字节的先后（从右往左写的字排出来是反的）。
    fn clusters(&self) -> Vec<(Range<usize>, f32)> {
        let mut clusters: Vec<(Range<usize>, f32)> = self
            .placed()
            .map(|(start, glyph, _)| (start..start + glyph.end - glyph.start, glyph.w))
            .collect();
        clusters.sort_by_key(|(bytes, _)| bytes.start);
        clusters.dedup_by(|(next, wide), (bytes, total)| {
            let same = next.start == bytes.start;
            if same {
                *total += *wide;
            }
            same
        });
        clusters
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

    /// `byte` 所在的词（标点、空白各自算一段）：双击选词用。落在最后一个字后面的算最后那个词。
    pub fn word_at(&self, byte: usize) -> Range<usize> {
        self.text
            .split_word_bound_indices()
            .map(|(start, word)| start..start + word.len())
            .find(|range| range.contains(&byte) || range.end == self.text.len())
            .unwrap_or(0..0)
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

    /// 照存下来时的位置画，原来段落的左上角在 `origin`；分截排的字各截用自己的颜色（`colors` 按截的先后给）。
    pub fn draw(
        &self,
        painter: &mut Painter,
        text: &mut TextSystem,
        origin: (i32, i32),
        colors: &[Color],
    ) {
        for (_, glyph, line) in &self.glyphs {
            let color = colors[glyph.metadata.min(colors.len() - 1)];
            record_glyph(painter, text, glyph, *line, origin, color);
        }
    }
}

#[cfg(test)]
#[path = "paragraph_tests.rs"]
mod tests;
