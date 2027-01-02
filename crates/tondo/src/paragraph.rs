//! 多行的一段字：按宽度折行，能画选中的底色、按位置找字、算光标在哪、上下挪光标。位置都用整段字
//! 里的字节下标，和 [`crate::TextEdit`] 一样。

use std::cell::OnceCell;
use std::num::NonZeroUsize;
use std::ops::Range;
use std::sync::Arc;

use cosmic_text::{
    Attrs, AttrsList, BufferLine, CacheKeyFlags, Cursor, LayoutGlyph, LayoutRun, LineEnding,
    Metrics, Shaping,
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthChar;

use crate::glyph_run::{record_line, record_row, GlyphPaint, GlyphRun};
use crate::text::{
    line_height, shaping_for, visible_controls, FontStyle, FontWeight, Level, LineBox, TextSystem,
    GAP,
};
use crate::{Color, Painter, Rect};

use lines::{Line, Row};

/// 上下标是这一段字号的几倍，抬高、放低字号的几成。
const SCRIPT_SIZE: f32 = 0.75;
const RAISED: f32 = 0.35;
const LOWERED: f32 = 0.15;

/// 排好、折好行的一段字。宽度变了重新折行（[`Self::rewrap`]）。
pub struct Paragraph {
    /// 按换行符分开的每一行。
    lines: Vec<Line>,
    /// 折行宽，没有就只在换行符处换行。
    room: Option<f32>,
    text: String,
    /// 每一行在整段字里从哪个字节开始。
    starts: Vec<usize>,
    /// 每一行排出来从多高开始：问某几个字、某一截高度在哪，直接到那一行，不从头数（[`Self::rows`]）。
    tops: Vec<f32>,
    width: f32,
    height: f32,
    line_height: f32,
    /// 基线在每一行正中间往下多少（[`TextSystem::baseline`]）。
    baseline: f32,
    /// 画出来最多伸到段落外面多远。
    overhang: f32,
    /// 每一截站多高；都在基线上时空着。
    levels: Vec<Level>,
    size: f32,
    /// 排不下、去掉了中间一截（[`TextSystem::clamped_paragraph`]）。
    cut: bool,
}

/// 段落里几个字排好的样子（字形、在段落里的位置）另存的一份：段落换掉以后还能照原样画（删掉的字往下掉着淡出）。
#[derive(Clone)]
pub struct Glyphs {
    glyphs: Vec<LayoutGlyph>,
    /// 各从哪个字节来，站在哪一行上。
    places: Vec<(usize, LineBox)>,
    /// 头一次画时备好。
    run: OnceCell<Arc<GlyphRun>>,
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
    /// 收到最宽那一行那么宽（[`Self::width`]）：从右往左写的行靠着折行的那条右边排，放进按内容宽的框里会画到框外面去。
    pub fn hug(&mut self) {
        if self.lines.iter().any(|line| line.shape().rtl) {
            self.widen(self.width);
        }
    }

    /// 每行在 `width` 宽里居中（空着的提示、出错的说明用）。不重新折行：`width` 不能比排的时候窄。
    pub fn center_lines(&mut self, width: f32) {
        self.align_lines(cosmic_text::Align::Center, width);
    }

    /// 每行靠 `width` 宽的右边。同 [`Self::center_lines`]，不重新折行。
    pub fn right_lines(&mut self, width: f32) {
        self.align_lines(cosmic_text::Align::Right, width);
    }

    fn align_lines(&mut self, align: cosmic_text::Align, width: f32) {
        for line in &mut self.lines {
            line.source.set_align(Some(align));
        }
        self.widen(width.max(self.width));
    }

    fn widen(&mut self, width: f32) {
        // 比最宽那行多一点点：浮点误差不让最宽那行折下来。
        self.fold(Some(width + 0.01));
    }

    fn fold(&mut self, room: Option<f32>) {
        self.room = room;
        self.lines.iter_mut().for_each(Line::clear);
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
        let room = width.map(wrap_width);
        let mut lines = self.shape(&text, &starts, &pieces, size);
        // 汉字、假名这些没有斜体字形，回退时排版库只找同样是斜体的字体，找不到就成了方框：这几个字改用正体的
        // 字形、画的时候斜过来，和常见桌面的做法一样。
        let missing = match spans.iter().any(|(_, style)| style.italic) {
            true => missing_in_italic(&lines, (size, room), &starts, spans),
            false => Vec::new(),
        };
        if !missing.is_empty() {
            pieces = slanted_upright(&pieces, &missing, spans, size);
            lines = self.shape(&text, &starts, &pieces, size);
        }
        let on_baseline = (spans.iter()).all(|(_, style)| style.level == Level::Baseline);
        let mut paragraph = Paragraph {
            lines,
            room,
            text,
            starts,
            tops: Vec::new(),
            width: 0.0,
            height: 0.0,
            line_height: line_height(size),
            overhang: 0.0,
            baseline: self.baseline(size, spans.iter().all(|(_, style)| style.monospace)),
            levels: match on_baseline {
                true => Vec::new(),
                false => spans.iter().map(|(_, style)| style.level).collect(),
            },
            size,
            cut: false,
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
            let last_row = laid.rows(laid.lines.len() - 1..laid.lines.len()).last();
            let last_row = last_row.map_or(0.0, |run| run.line_w);
            let Some(first) = tail.graphemes(true).next().filter(|_| last_row > width) else {
                return Paragraph { cut: true, ..laid };
            };
            tail = &tail[first.len()..];
            shown.truncate(before_tail);
        }
    }

    /// 每一行自己断好交给排版库：它除了 `\n` 还在 `\r`、U+001C、U+0085、U+2029 这些地方断行，和 `starts` 对不上，
    /// 光标、选区就落到别的字上，甚至越界。
    fn shape(&mut self, text: &str, starts: &[usize], pieces: &[Piece], size: f32) -> Vec<Line> {
        // 不塑形的那条快路按整段算字距，只有末尾一个字后面留空的看不到。
        let gaps = (pieces.iter()).any(|(_, attrs)| attrs.letter_spacing_opt.is_some());
        let shaping = match gaps {
            true => Shaping::Advanced,
            false => shaping_for(text),
        };
        let fonts = self.fonts();
        let line = |(row, start): (usize, &usize)| {
            let line = line_text(text, starts, row);
            let attrs = match pieces {
                [(_, attrs)] => AttrsList::new(attrs),
                _ => attrs_within(pieces, *start..*start + line.len()),
            };
            let source = BufferLine::new(line, LineEnding::Lf, attrs, shaping);
            Line::new(fonts, source, size)
        };
        starts.iter().enumerate().map(line).collect()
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
    lines: &[Line],
    (size, room): (f32, Option<f32>),
    starts: &[usize],
    spans: &[(&str, FontStyle)],
) -> Vec<Range<usize>> {
    let mut missing: Vec<Range<usize>> = Vec::new();
    for (laid, line) in lines.iter().zip(starts) {
        let rows = laid.rows(size, room).iter();
        for glyph in rows.flat_map(|row| &row.laid.glyphs) {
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

    /// 画出来最多伸到段落外面多远（物理像素），同 [`crate::TextLine::overhang`]。
    pub fn overhang(&self) -> f32 {
        self.overhang
    }

    pub fn line_height(&self) -> f32 {
        self.line_height
    }

    /// 排不下、省略了中间一截。
    pub fn is_cut(&self) -> bool {
        self.cut
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    fn cursor(&self, byte: usize) -> Cursor {
        let byte = byte.min(self.text.len());
        let line = self.starts.partition_point(|start| *start <= byte) - 1;
        Cursor::new(line, byte - self.starts[line])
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
        let mut lines = self.lines_in(top - self.overhang..bottom + self.overhang);
        if !moving.is_empty() {
            lines.start = lines.start.min(self.cursor(moving.start).line);
            lines.end = lines.end.max(self.cursor(moving.end - 1).line + 1);
        }
        for (run, row) in self.laid_rows(lines) {
            let (line, start) = (LineBox::of(&run, self.baseline), self.starts[run.line_i]);
            // 挪着的字可能从看不见的行挪进来：有它们的行不跳过。
            let moves = !moving.is_empty()
                && (run.glyphs.iter()).any(|glyph| moving.contains(&(start + glyph.start)));
            if !moves && !line.meets(clip, origin.1, self.overhang) {
                continue;
            }
            if !moves && self.levels.is_empty() {
                record_line(painter, run.glyphs, row.run(text), (line, origin), colors);
                continue;
            }
            record_row(painter, run.glyphs, row.run(text), |_, glyph| {
                let line = self.standing(glyph, line)?;
                let byte = start + glyph.start;
                let GlyphLook { offset, alpha } = match moving.contains(&byte) {
                    true => look(byte),
                    false => GlyphLook {
                        offset: (0, 0),
                        alpha: 1.0,
                    },
                };
                let color = colors[glyph.metadata.min(colors.len() - 1)];
                (alpha > 0.0).then(|| GlyphPaint {
                    line,
                    origin: (origin.0 + offset.0, origin.1 + offset.1),
                    color: color.with_alpha(color.a * alpha),
                })
            });
        }
    }

    /// `range` 里从 `keep` 的那些字节开头的字照现在排的样子另存一份。
    pub fn glyphs(&self, range: Range<usize>, keep: impl Fn(usize) -> bool) -> Glyphs {
        let (glyphs, places) = self
            .placed_in(self.lines_of(&range))
            .filter(|(byte, ..)| range.contains(byte))
            .filter(|(byte, ..)| keep(*byte))
            .filter_map(|(byte, glyph, line)| {
                Some((glyph.clone(), (byte, self.standing(glyph, line)?)))
            })
            .unzip();
        Glyphs {
            glyphs,
            places,
            run: OnceCell::new(),
        }
    }

    /// 排出来的每一行到哪个字节。有的行一个字形都没有（全是看不见的字），停在上一行停的地方。
    fn row_ends(&self) -> Vec<usize> {
        let mut end = 0;
        self.rows(0..self.lines.len())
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

    /// 按换行符分的第 `lines` 行各自排出来的几行，位置和从第一行数起的一样。只摆问到的这几行。
    fn rows(&self, lines: Range<usize>) -> impl Iterator<Item = LayoutRun<'_>> {
        self.laid_rows(lines).map(|(run, _)| run)
    }

    /// [`Self::rows`]，连同它们各自存在哪。
    fn laid_rows(&self, lines: Range<usize>) -> impl Iterator<Item = (LayoutRun<'_>, &Row)> {
        lines.flat_map(move |line_i| {
            let line = &self.lines[line_i];
            let rtl = line.shape().rtl;
            let mut bottom = self.tops[line_i];
            line.rows(self.size, self.room).iter().map(move |row| {
                let laid = &row.laid;
                let line_height = laid.line_height_opt.unwrap_or(self.line_height);
                let line_top = bottom;
                bottom += line_height;
                let centered = (line_height - (laid.max_ascent + laid.max_descent)) / 2.0;
                let run = LayoutRun {
                    line_i,
                    text: line.source.text(),
                    rtl,
                    glyphs: &laid.glyphs,
                    line_y: line_top + centered + laid.max_ascent,
                    line_top,
                    line_height,
                    line_w: laid.w,
                };
                (run, row)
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
        let line = self.tops.partition_point(|top| *top <= y).max(1) - 1;
        let mut rows = self.rows(line..line + 1);
        let mut below = rows.next().expect("一行至少排出一行");
        if y >= self.height {
            below = rows.last().unwrap_or(below);
            return self.starts[line] + far_end(&below);
        }
        for row in rows.take_while(|row| row.line_top <= y) {
            below = row;
        }
        self.starts[line] + nearest(&below, x)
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

/// 离横坐标 `x` 最近的字和字之间的位置，是这一行字的第几个字节。
fn nearest(run: &LayoutRun<'_>, x: f32) -> usize {
    let covers = |glyph: &LayoutGlyph| x >= glyph.x && x <= glyph.x + glyph.w;
    let Some(cluster) = letters(run).find(|cluster| cluster.iter().any(covers)) else {
        let first = run.glyphs.first();
        // 从右往左写的头一个字在最右边。
        let before = first.is_some_and(|first| if run.rtl { x > first.x } else { x < first.x });
        return match before {
            true => first.map_or(0, |glyph| glyph.start),
            false => run.glyphs.last().map_or(0, |glyph| glyph.end),
        };
    };
    let (start, end) = (cluster[0].start, cluster[0].end);
    let away = |index: usize| (edge(run.text, cluster, index) - x).abs();
    let inside = run.text[start..end].grapheme_indices(true).skip(1);
    // 正好在一个字的正中间时算右边那头。
    let rtl = cluster[0].level.is_rtl();
    (inside.map(|(at, _)| start + at).chain([end])).fold(start, |best, next| {
        let closer = if rtl {
            away(next) < away(best)
        } else {
            away(next) <= away(best)
        };
        if closer {
            next
        } else {
            best
        }
    })
}

/// 点在整段字下面时停在最后一行写到头的那边，是这一行字的第几个字节。
fn far_end(run: &LayoutRun<'_>) -> usize {
    (run.glyphs.last()).map_or(0, |glyph| if run.rtl { glyph.start } else { glyph.end })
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
        (self.glyphs.iter().zip(&self.places))
            .map(|(glyph, (byte, line))| place(*byte, glyph, *line))
    }

    /// 照存下来时的位置画，原来段落的左上角在 `origin`；分截排的字各截用自己的颜色（`colors` 按截的先后给）。
    pub fn draw(
        &self,
        painter: &mut Painter,
        text: &mut TextSystem,
        origin: (i32, i32),
        colors: &[Color],
    ) {
        let run = self.run.get_or_init(|| text.glyph_run(&self.glyphs));
        record_row(painter, &self.glyphs, run, |index, glyph| {
            Some(GlyphPaint {
                line: self.places[index].1,
                origin,
                color: colors[glyph.metadata.min(colors.len() - 1)],
            })
        });
    }
}

#[path = "paragraph_lines.rs"]
mod lines;
#[path = "paragraph_retype.rs"]
mod retype;

#[cfg(test)]
#[path = "paragraph_tests.rs"]
pub(crate) mod tests;
