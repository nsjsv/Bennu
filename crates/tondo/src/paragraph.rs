//! 多行的一段字：按宽度折行，能画选中的底色、按位置找字、算光标在哪、上下挪光标。位置都用整段字
//! 里的字节下标，和 [`crate::TextEdit`] 一样。

use std::num::NonZeroUsize;
use std::ops::Range;

use cosmic_text::{
    Attrs, AttrsList, Buffer, BufferLine, CacheKeyFlags, Cursor, LayoutGlyph, LayoutRun,
    LineEnding, Metrics, Shaping, Wrap,
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthChar;

use crate::text::{
    line_height, record_glyph, shaping_for, visible_controls, FontStyle, FontWeight, Level,
    LineBox, TextSystem, GAP, TAB_WIDTH,
};
use crate::{Color, Painter, Rect};

/// 上下标是这一段字号的几倍，抬高、放低字号的几成。
const SCRIPT_SIZE: f32 = 0.75;
const RAISED: f32 = 0.35;
const LOWERED: f32 = 0.15;

/// 排好、折好行的一段字。宽度变了重新折行（[`Self::rewrap`]）。
pub struct Paragraph {
    buffer: Buffer,
    text: String,
    /// 按换行符分开的每一行在整段字里从哪个字节开始。
    starts: Vec<usize>,
    /// 这每一行排出来从多高开始：问某几个字、某一截高度在哪，直接到那一行，不从头数（[`Self::rows`]）。
    tops: Vec<f32>,
    width: f32,
    height: f32,
    line_height: f32,
    /// 基线在每一行正中间往下多少（[`TextSystem::baseline`]）。
    baseline: f32,
    /// 每一截站多高；都在基线上时空着。
    levels: Vec<Level>,
    size: f32,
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

/// 段落建好时整段都排过（没给高度，排版库不会只排一截）。
const LAID: &str = "整段都排好了";

impl Paragraph {
    /// 收到最宽那一行那么宽（[`Self::width`]）：从右往左写的行靠着折行的那条右边排，放进按内容宽的框里会画到框外面去。
    pub fn hug(&mut self, system: &mut TextSystem) {
        if self.buffer.layout_runs().any(|run| run.rtl) {
            self.resize(system, self.width);
        }
    }

    /// 每行在 `width` 宽里居中（空着的提示、出错的说明用）。不重新折行：`width` 不能比排的时候窄。
    pub fn center_lines(&mut self, system: &mut TextSystem, width: f32) {
        self.align_lines(system, cosmic_text::Align::Center, width);
    }

    /// 每行靠 `width` 宽的右边。同 [`Self::center_lines`]，不重新折行。
    pub fn right_lines(&mut self, system: &mut TextSystem, width: f32) {
        self.align_lines(system, cosmic_text::Align::Right, width);
    }

    fn align_lines(&mut self, system: &mut TextSystem, align: cosmic_text::Align, width: f32) {
        for line in &mut self.buffer.lines {
            line.set_align(Some(align));
        }
        self.resize(system, width.max(self.width));
    }

    fn resize(&mut self, system: &mut TextSystem, width: f32) {
        let fonts = system.fonts();
        // 比最宽那行多一点点：浮点误差不让最宽那行折下来。
        self.buffer.set_size(fonts, Some(width + 0.01), None);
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
        let starts = line_starts(&text);
        let mut pieces: Vec<Piece> = Vec::with_capacity(spans.len());
        let mut start = 0;
        for (index, (part, style)) in spans.iter().enumerate() {
            let attrs = attrs_at(*style, size).metadata(index);
            let end = start + part.len();
            let last = (style.gap).then(|| part.grapheme_indices(true).next_back());
            match last.flatten() {
                Some((last, _)) => {
                    pieces.extend((last > 0).then(|| (start + last, attrs.clone())));
                    pieces.push((end, attrs.letter_spacing(GAP)));
                }
                None => pieces.push((end, attrs)),
            }
            start = end;
        }
        let mut buffer = self.shape(&text, &starts, &pieces, metrics, width);
        // 汉字、假名这些没有斜体字形，回退时排版库只找同样是斜体的字体，找不到就成了方框：这几个字改用正体的
        // 字形、画的时候斜过来，和常见桌面的做法一样。
        let missing = missing_in_italic(&buffer, &starts, spans);
        if !missing.is_empty() {
            pieces = slanted_upright(&pieces, &missing, spans, size);
            buffer = self.shape(&text, &starts, &pieces, metrics, width);
        }
        let on_baseline = (spans.iter()).all(|(_, style)| style.level == Level::Baseline);
        let mut paragraph = Paragraph {
            buffer,
            text,
            starts,
            tops: Vec::new(),
            width: 0.0,
            height: 0.0,
            line_height: metrics.line_height,
            baseline: self.baseline(size, spans.iter().all(|(_, style)| style.monospace)),
            levels: match on_baseline {
                true => Vec::new(),
                false => spans.iter().map(|(_, style)| style.level).collect(),
            },
            size,
        };
        paragraph.measure();
        paragraph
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
        // 不塑形的那条快路按整段算字距，只有末尾一个字后面留空的看不到。
        let gaps = (pieces.iter()).any(|(_, attrs)| attrs.letter_spacing_opt.is_some());
        let shaping = match gaps {
            true => Shaping::Advanced,
            false => shaping_for(text),
        };
        let line = |(row, start): (usize, &usize)| {
            let line = line_text(text, starts, row);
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
        buffer.set_size(fonts, width.map(wrap_width), None);
        buffer.lines = starts.iter().enumerate().map(line).collect();
        buffer.shape_until_scroll(fonts, false);
        buffer
    }
}

/// 按 `width` 折行时交给排版库的宽：没有地方时也留一点，一行一个字地排。
fn wrap_width(width: f32) -> f32 {
    width.max(1.0)
}

/// `text` 按换行符分开的每一行从哪个字节开始。
fn line_starts(text: &str) -> Vec<usize> {
    std::iter::once(0)
        .chain(text.match_indices('\n').map(|(at, _)| at + 1))
        .collect()
}

/// 按换行符分的第 `row` 行的字；`\r\n` 换行的，`\r` 不算这一行的字。
fn line_text<'a>(text: &'a str, starts: &[usize], row: usize) -> &'a str {
    match starts.get(row + 1) {
        Some(next) => {
            let line = &text[starts[row]..next - 1];
            line.strip_suffix('\r').unwrap_or(line)
        }
        None => &text[starts[row]..],
    }
}

/// 字号 `size` 的一段里一截的字体。空出来的地方是一个看不见的字，按 1 像素的字号排、字距撑到那么宽。
fn attrs_at(style: FontStyle, size: f32) -> Attrs<'static> {
    let attrs = TextSystem::attrs(style);
    match style.level {
        Level::Baseline => attrs,
        Level::Above | Level::Below => {
            attrs.metrics(Metrics::new(size * SCRIPT_SIZE, line_height(size)))
        }
        Level::Room(width, height) => attrs
            .metrics(Metrics::new(1.0, line_height(size).max(height as f32)))
            .letter_spacing(width as f32),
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
    size: f32,
) -> Vec<Piece> {
    let mut cut = Vec::with_capacity(pieces.len() + 2 * missing.len());
    let mut start = 0;
    for (end, attrs) in pieces {
        let style = spans[attrs.metadata].1;
        let upright = attrs_at(
            FontStyle {
                italic: false,
                ..style
            },
            size,
        )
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
        self.draw_with(painter, text, origin, colors, 0..0, |_| {
            unreachable!("没有在动的字")
        });
    }

    /// 字形画在哪一行、哪条基线上；空出来的地方没有字可画，是 `None`。
    fn standing(&self, glyph: &LayoutGlyph, line: LineBox) -> Option<LineBox> {
        match self.levels.get(glyph.metadata) {
            None | Some(Level::Baseline) => Some(line),
            Some(Level::Above) => Some(line.lowered(-self.size * RAISED)),
            Some(Level::Below) => Some(line.lowered(self.size * LOWERED)),
            Some(Level::Room(..)) => None,
        }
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
        // 上下各多看一像素：正好挨着边的行也算露出来（`LineBox::meets`）。
        let [top, bottom] = [clip.y - 1, clip.bottom() + 1].map(|edge| (edge - origin.1) as f32);
        let mut lines = self.lines_in(top..bottom);
        if !moving.is_empty() {
            lines.start = lines.start.min(self.cursor(moving.start).line);
            lines.end = lines.end.max(self.cursor(moving.end - 1).line + 1);
        }
        for run in self.rows(lines) {
            let (line, start) = (LineBox::of(&run, self.baseline), self.starts[run.line_i]);
            // 挪着的字可能从看不见的行挪进来：有它们的行不跳过。
            let moves = run
                .glyphs
                .iter()
                .any(|glyph| moving.contains(&(start + glyph.start)));
            if !moves && !line.meets(clip, origin.1) {
                continue;
            }
            for glyph in run.glyphs {
                let Some(line) = self.standing(glyph, line) else {
                    continue;
                };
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

    /// `range` 里从 `keep` 的那些字节开头的字照现在排的样子另存一份。
    pub fn glyphs(&self, range: Range<usize>, keep: impl Fn(usize) -> bool) -> Glyphs {
        let glyphs = self
            .placed_in(self.lines_of(&range))
            .filter(|(byte, ..)| range.contains(byte))
            .filter(|(byte, ..)| keep(*byte))
            .filter_map(|(byte, glyph, line)| {
                Some((byte, glyph.clone(), self.standing(glyph, line)?))
            })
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
        self.places_in(0..self.text.len())
    }

    /// `range` 碰到的那几行（按换行符分的）里每个字占的地方，同 [`Self::places`]。
    pub fn places_in(&self, range: Range<usize>) -> Vec<GlyphPlace> {
        self.placed_in(self.lines_of(&range))
            .map(|(byte, glyph, line)| place(byte, glyph, line))
            .collect()
    }

    fn placed(&self) -> impl Iterator<Item = (usize, &LayoutGlyph, LineBox)> {
        self.placed_in(0..self.starts.len())
    }

    fn placed_in(
        &self,
        lines: Range<usize>,
    ) -> impl Iterator<Item = (usize, &LayoutGlyph, LineBox)> {
        self.rows(lines).flat_map(move |run| {
            let (line, start) = (LineBox::of(&run, self.baseline), self.starts[run.line_i]);
            run.glyphs
                .iter()
                .map(move |glyph| (start + glyph.start, glyph, line))
        })
    }

    /// 按换行符分的第 `lines` 行各自排出来的几行，位置和 [`Buffer::layout_runs`] 给的一样：那个只能从第一行数起。
    fn rows(&self, lines: Range<usize>) -> impl Iterator<Item = LayoutRun<'_>> {
        let usual = self.buffer.metrics().line_height;
        lines.flat_map(move |line_i| {
            let line = &self.buffer.lines[line_i];
            let rtl = line.shape_opt().expect(LAID).rtl;
            let mut bottom = self.tops[line_i];
            line.layout_opt().expect(LAID).iter().map(move |row| {
                let (line_top, line_height) = (bottom, row.line_height_opt.unwrap_or(usual));
                bottom += line_height;
                let centered = (line_height - (row.max_ascent + row.max_descent)) / 2.0;
                LayoutRun {
                    line_i,
                    text: line.text(),
                    rtl,
                    glyphs: &row.glyphs,
                    line_y: line_top + centered + row.max_ascent,
                    line_top,
                    line_height,
                    line_w: row.w,
                }
            })
        })
    }

    /// `range` 碰到按换行符分的哪几行。
    fn lines_of(&self, range: &Range<usize>) -> Range<usize> {
        self.cursor(range.start).line..self.cursor(range.end).line + 1
    }

    /// 从多高到多高（相对段落的上沿，可以伸到段落外面）之间是按换行符分的哪几行。
    fn lines_in(&self, heights: Range<f32>) -> Range<usize> {
        // 上沿在段落上面的从第一行起。
        let first = self.tops.partition_point(|top| *top <= heights.start);
        first.max(1) - 1..self.tops.partition_point(|top| *top < heights.end)
    }

    /// 从多高到多高（同 [`Self::lines_in`]）之间排着的那几行，从第几个字节到第几个。
    pub fn letters_in(&self, heights: Range<f32>) -> Range<usize> {
        let Range { start, end: last } = self.lines_in(heights.clone());
        let mut below = self.rows(start..self.tops.len());
        let start = below.find(|run| run.line_top + run.line_height > heights.start);
        let above = self.rows(last.max(1) - 1..last);
        let end = above.take_while(|run| run.line_top < heights.end).last();
        let letters = |run: &LayoutRun<'_>| run.glyphs.iter().map(|glyph| glyph.start).min();
        start.map_or(self.text.len(), |run| {
            self.starts[run.line_i] + letters(&run).unwrap_or(0)
        })..end.map_or(0, |run| self.starts[run.line_i] + row_end(&run))
    }

    /// `range` 那几段字在每个排出来的行上占的地方（物理像素，相对段落左上角）：铺选中的底色、
    /// 画拼字的下划线用。左右两个方向的字混着时一行可能有几截。一行里只选到行尾换行处、折行吃掉的空格时留一点宽度，
    /// 看得出连着下一行。
    pub fn spans(&self, range: Range<usize>) -> Vec<Rect> {
        let mut spans = Vec::new();
        let mut runs = self.rows(self.lines_of(&range)).peekable();
        while let Some(run) = runs.next() {
            let start = self.starts[run.line_i];
            let within = range.start.max(start) - start..range.end.max(start) - start;
            // 挨着的字并成一截；里面有空出来的地方时和这一行一样高，不然只有字那么高。
            let mut stretches: Vec<(f32, f32)> = Vec::new();
            let mut whole_row = false;
            for cluster in letters(&run) {
                let covered = within.start.max(cluster[0].start)..within.end.min(cluster[0].end);
                if covered.is_empty() {
                    continue;
                }
                let level = self.levels.get(cluster[0].metadata);
                whole_row |= matches!(level, Some(Level::Room(..)));
                let edges =
                    [covered.start, covered.end].map(|index| edge(run.text, cluster, index));
                let (left, right) = (edges[0].min(edges[1]), edges[0].max(edges[1]));
                match stretches.last_mut() {
                    Some((from, to)) if left <= *to + 0.5 && right >= *from - 0.5 => {
                        (*from, *to) = (from.min(left), to.max(right));
                    }
                    _ => stretches.push((left, right)),
                }
            }
            if stretches.is_empty() {
                // 这一行最后一个字和下一行第一个字之间：换行符、折行吃掉的空格。
                let end = start + row_end(&run);
                let next = match runs.peek().filter(|next| next.line_i == run.line_i) {
                    Some(next) => {
                        start
                            + next
                                .glyphs
                                .iter()
                                .map(|glyph| glyph.start)
                                .min()
                                .unwrap_or(0)
                    }
                    None => self.starts.get(run.line_i + 1).copied().unwrap_or(end),
                };
                if range.start.max(end) < range.end.min(next) {
                    let at = caret_x(&run, end - start);
                    stretches.push((at, at));
                }
            }
            for (left, right) in stretches {
                let (left, mut right) = (left.round() as i32, right.round() as i32);
                if left == right {
                    right += (self.line_height / 3.0).round() as i32;
                }
                let (top, height) = match whole_row {
                    true => (run.line_top, run.line_height),
                    false => (self.letters_top(&run), self.line_height),
                };
                let top = top.round() as i32;
                spans.push(Rect::from_edges(left, top, right, top + height as i32));
            }
        }
        spans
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
        let (x, top) = self.row(byte).map_or((0.0, 0.0), |(run, index)| {
            (caret_x(&run, index), self.letters_top(&run))
        });
        Caret {
            x,
            top,
            height: self.line_height,
        }
    }

    /// `byte` 所在的那一排从多高到多高：空出地方的那一排比光标高。
    pub fn row_at(&self, byte: usize) -> Range<f32> {
        self.row(byte).map_or(0.0..self.line_height, |(run, _)| {
            run.line_top..run.line_top + run.line_height
        })
    }

    /// `byte` 落在排出来的哪一排、是那一行字的第几个字节。
    fn row(&self, byte: usize) -> Option<(LayoutRun<'_>, usize)> {
        let Cursor { line, index, .. } = self.cursor(byte);
        let mut last = None;
        for run in self.rows(line..line + 1) {
            if index < row_end(&run) {
                return Some((run, index));
            }
            last = Some((run, index));
        }
        last
    }

    /// 这一排里字的上沿：空出地方的那一排更高，字在正中间。
    fn letters_top(&self, run: &LayoutRun<'_>) -> f32 {
        run.line_top + (run.line_height - self.line_height) / 2.0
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

/// 排出来的一行到这一行字的第几个字节：左右两个方向的字混着时，最右边的不一定是最后一个。
fn row_end(run: &LayoutRun<'_>) -> usize {
    run.glyphs.iter().map(|glyph| glyph.end).max().unwrap_or(0)
}

/// 这一行的字，按排出来的先后；叠在别的字上面的符号、一个字拆成的几个字形在一起。
fn letters<'a>(run: &LayoutRun<'a>) -> impl Iterator<Item = &'a [LayoutGlyph]> {
    run.glyphs.chunk_by(|one, next| one.start == next.start)
}

/// 光标放在这一行字的第 `index` 个字节前面时的横坐标：后面那个字开头的那边，后面没有字了是最后一个字结尾的那边。
fn caret_x(run: &LayoutRun<'_>, index: usize) -> f32 {
    let next = letters(run).filter(|cluster| cluster[0].end > index);
    let next = next.min_by_key(|cluster| cluster[0].start);
    match next.or_else(|| letters(run).max_by_key(|cluster| cluster[0].end)) {
        Some(cluster) => edge(run.text, cluster, index),
        None => run.line_w,
    }
}

/// `text` 的第 `index` 个字节在 `cluster` 里的横坐标：从左往右写的开头在左边，从右往左写的在右边；几个字连写成一个的
/// 按个数平分。
fn edge(text: &str, cluster: &[LayoutGlyph], index: usize) -> f32 {
    let (left, right) = cluster
        .iter()
        .fold((f32::MAX, f32::MIN), |(left, right), glyph| {
            (left.min(glyph.x), right.max(glyph.x + glyph.w))
        });
    let (start, end) = (cluster[0].start, cluster[0].end);
    let part = if index <= start {
        0.0
    } else if index >= end {
        1.0
    } else {
        let starts = text[start..end].grapheme_indices(true);
        let starts: Vec<usize> = starts.map(|(at, _)| start + at).collect();
        starts.partition_point(|at| *at < index) as f32 / starts.len() as f32
    };
    match cluster[0].level.is_rtl() {
        true => right - (right - left) * part,
        false => left + (right - left) * part,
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

#[path = "paragraph_retype.rs"]
mod retype;

#[cfg(test)]
#[path = "paragraph_tests.rs"]
mod tests;
