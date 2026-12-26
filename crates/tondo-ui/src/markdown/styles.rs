//! 文章里的字按什么样子排：渲染好的块按行内格式、代码记号分截（[`inline_styles`]、[`code_styles`]）；编辑器里的
//! 一段字照原文排、只露出光标碰着的符号（[`live_look`]）；光标所在的代码块、表格照原文排时每一截的样子
//! （[`source_look`]）：渲染出来的字照它的格式，没被哪截字盖住的（符号、缩进）淡下去。

use std::ops::Range;

use tondo::FontWeight;

use super::document::{Block, CodeLine, Inline, InlineStyle, TextKind};
use super::editor_rules::list_marker;
use crate::highlight::TokenKind;
use crate::theme::{TextSize, Tone};
use crate::widgets::text::SpanStyle;

/// 标题按级取字号的档：一级最大，五、六级和正文一样大、只靠粗细分出来。
pub(super) fn heading_size(level: u8) -> TextSize {
    match level {
        1 => TextSize::Display,
        2 => TextSize::Headline,
        3 => TextSize::Title,
        4 => TextSize::Heading,
        _ => TextSize::Body,
    }
}

/// 一种行内格式的样子：`weight` 是整段的粗细（标题、表头），粗体的截更粗。
fn inline_style(style: InlineStyle, weight: Option<FontWeight>) -> SpanStyle {
    SpanStyle {
        end: 0,
        tone: style.link.then_some(Tone::Syntax(TokenKind::Link)),
        weight: match style.bold {
            true => Some(FontWeight::Bold),
            false => weight,
        },
        italic: style.italic,
        monospace: style.code,
        strike: style.strike,
        background: style.code.then_some(Tone::High),
    }
}

/// 一段行内格式的字切成分截，盖住整个 `inline.text`。
pub(super) fn inline_styles(inline: &Inline, weight: Option<FontWeight>) -> Vec<SpanStyle> {
    inline
        .styled_ranges()
        .map(|(range, style)| SpanStyle {
            end: range.end,
            ..inline_style(style, weight)
        })
        .collect()
}

/// 代码块的字按记号切开上色，记号没盖到的用正文色；全是等宽字。
pub(super) fn code_styles(text: &str, lines: &[CodeLine]) -> Vec<SpanStyle> {
    let piece = |end: usize, tone: Option<Tone>| SpanStyle {
        end,
        tone,
        monospace: true,
        ..SpanStyle::default()
    };
    let mut styles = Vec::new();
    let mut at = 0;
    for line in lines {
        for token in &line.tokens {
            let (start, end) = (
                line.range.start + token.range.start,
                line.range.start + token.range.end,
            );
            if start > at {
                styles.push(piece(start, None));
            }
            styles.push(piece(end, Some(Tone::Syntax(token.kind))));
            at = end;
        }
        // 行尾到下一行开头（含换行符）。
        let next = (line.range.end + 1).min(text.len());
        if next > at {
            styles.push(piece(next, None));
            at = next;
        }
    }
    styles
}

/// 光标所在的代码块、表格、分隔线（或块和块之间单独显示的一行）照原文排的样子。
pub(super) struct SourceLook {
    pub(super) text: String,
    pub(super) styles: Vec<SpanStyle>,
    pub(super) size: TextSize,
    pub(super) weight: Option<FontWeight>,
    /// 代码块：照样垫着底。
    pub(super) panel: bool,
}

/// `block` 照原文 `source`（它占的那几行，原文位置从这几行的行首数）排的样子；`None` 是块和块之间单独显示的一行，
/// 整行都淡。`preedit` 是正在拼的字和它插在 `source` 里的位置。
pub(super) fn source_look(
    block: Option<&Block>,
    source: &str,
    preedit: Option<(usize, &str)>,
) -> SourceLook {
    let mut base = SpanStyle::default();
    let (mut size, mut panel) = (TextSize::Body, false);
    let mut marks = Vec::new();
    match block {
        Some(Block::Code { content, lines, .. }) => {
            (size, panel, base.monospace) = (TextSize::Caption, true, true);
            let styles = code_styles(&content.inline.text, lines);
            carry(&content.inline, &styles, &mut marks);
        }
        Some(Block::Table { header, rows, .. }) => {
            base.monospace = true;
            let header = header.iter().map(|unit| (unit, Some(FontWeight::Semibold)));
            for (unit, weight) in header.chain(rows.iter().flatten().map(|unit| (unit, None))) {
                let mut styles = inline_styles(&unit.inline, weight);
                for style in &mut styles {
                    style.monospace = true;
                }
                carry(&unit.inline, &styles, &mut marks);
            }
        }
        // 一段字在编辑器里按 [`live_look`] 排，不整块照原文。
        Some(Block::Text { .. } | Block::Rule) | None => {}
    }
    let markup = SpanStyle {
        tone: Some(Tone::Faint),
        ..base
    };
    let mut styles = Vec::with_capacity(marks.len() * 2 + 1);
    let mut at = 0;
    for (range, style) in marks {
        let start = range.start.max(at);
        let end = range.end.min(source.len());
        if start >= end {
            continue;
        }
        if start > at {
            styles.push(SpanStyle {
                end: start,
                ..markup
            });
        }
        styles.push(SpanStyle { end, ..style });
        at = end;
    }
    if source.len() > at {
        styles.push(SpanStyle {
            end: source.len(),
            ..markup
        });
    }
    let mut text = source.to_owned();
    if let Some((at, preedit)) = preedit {
        insert(&mut text, &mut styles, at, preedit, base);
    }
    SourceLook {
        text,
        styles,
        size,
        weight: base.weight,
        panel,
    }
}

/// 编辑器里一段字（段落、标题、列表项、引用）的样子：照原文排，符号藏起来，只露出光标碰着的——光标在里面（或挨着两头）
/// 的行内格式，光标所在那一行开头的标题 `#`、引用 `>`、缩进和行尾的符号，光标在里面的列表符号。
pub(super) struct LiveLook {
    pub(super) text: String,
    pub(super) styles: Vec<SpanStyle>,
    /// 列表的符号露着原文：到显示出来的第几个字节为止。藏着的画成圆点、序号、待办框。
    pub(super) raw_marker: Option<usize>,
    pub(super) map: LiveMap,
}

/// 藏了符号的一段：显示出来的第几个字节对应原文第几个（原文从这一块的行首数）。按先后记着留下来的每一截：显示的起点、
/// 原文的起点、多长。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LiveMap {
    kept: Vec<(usize, usize, usize)>,
}

impl LiveMap {
    fn keep(&mut self, shown: usize, source: usize, len: usize) {
        match self.kept.last_mut() {
            Some((last_shown, last_source, last_len))
                if *last_shown + *last_len == shown && *last_source + *last_len == source =>
            {
                *last_len += len;
            }
            _ => self.kept.push((shown, source, len)),
        }
    }

    /// 显示出来的第 `shown` 个字节在原文哪里：两截交界处算后一截的开头（藏着的符号后面）。
    pub(crate) fn source(&self, shown: usize) -> usize {
        let index = self.kept.partition_point(|(start, ..)| *start <= shown);
        match index.checked_sub(1).map(|index| self.kept[index]) {
            Some((start, source, len)) => source + (shown - start).min(len),
            None => self.kept.first().map_or(shown, |(_, source, _)| *source),
        }
    }

    /// 原文第 `source` 个字节显示在哪：落在藏着的符号里的算到后面最近的字前面。
    pub(crate) fn shown(&self, source: usize) -> usize {
        let index = self.kept.partition_point(|(_, start, _)| *start <= source);
        match index.checked_sub(1).map(|index| self.kept[index]) {
            Some((shown, start, len)) if source <= start + len => shown + (source - start),
            _ => match self.kept.get(index) {
                Some((shown, ..)) => *shown,
                None => self.kept.last().map_or(0, |(shown, _, len)| shown + len),
            },
        }
    }
}

/// 光标碰着这一块的哪些符号（编辑器按它看这一块要不要重排）：光标在第几行、在哪几个行内格式里、在不在列表符号里。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Reveal {
    line: usize,
    elements: Vec<usize>,
    marker: bool,
}

impl Reveal {
    /// 光标在这一块原文（`source`，从行首数）的第 `caret` 个字节。
    pub(super) fn of(kind: TextKind, inline: &Inline, source: &str, caret: usize) -> Self {
        let elements = (inline.elements.iter().enumerate())
            .filter(|(_, element)| element.start <= caret && caret <= element.end)
            .map(|(index, _)| index)
            .collect();
        let first_line = &source[..super::collect::line_end(source, 0)];
        let marker = match kind {
            TextKind::ListItem { .. } => list_marker(first_line)
                .is_some_and(|marker| within_marker(first_line, &marker, caret)),
            _ => false,
        };
        Self {
            line: source[..caret].matches('\n').count(),
            elements,
            marker,
        }
    }
}

/// 光标在 `line` 开头的列表符号 `marker` 里，或者它还没打完（后面的空格还没打）。在空格后面就是在写字了：刚起的一项
/// 马上是圆点，打字时不再换。
fn within_marker(line: &str, marker: &Range<usize>, caret: usize) -> bool {
    let end = marker.end - usize::from(line[..marker.end].ends_with(' '));
    marker.start <= caret && caret <= end
}

/// `kind` 这种一段字照原文 `source`（它占的那几行）排、藏了符号的样子；光标在原文第 `caret` 个字节（不在这一块是
/// `None`），正在拼的字 `preedit` 插在光标处。
pub(super) fn live_look(
    kind: TextKind,
    inline: &Inline,
    source: &str,
    caret: Option<usize>,
    preedit: Option<&str>,
) -> LiveLook {
    let weight = match kind {
        TextKind::Heading(_) => Some(FontWeight::Semibold),
        _ => None,
    };
    let mut styles = inline_styles(inline, weight);
    if let TextKind::Quote { .. } = kind {
        for style in &mut styles {
            style.tone = style.tone.or(Some(Tone::Muted));
        }
    }
    let mut marks = Vec::new();
    carry(inline, &styles, &mut marks);
    let hidden = hidden_bytes(kind, inline, source, &marks, caret);
    let markup = SpanStyle {
        tone: Some(Tone::Faint),
        weight,
        ..SpanStyle::default()
    };
    // 按原文从头到尾：渲染出来的字照它的格式，符号露着的淡、藏着的跳过。
    let (mut text, mut out, mut map) = (String::new(), Vec::new(), LiveMap::default());
    let mut put = |range: Range<usize>, style: SpanStyle| {
        let mut at = range.start;
        while at < range.end {
            let keep = !hidden[at];
            let end = (at..range.end)
                .find(|byte| hidden[*byte] == keep)
                .unwrap_or(range.end);
            if keep {
                map.keep(text.len(), at, end - at);
                text.push_str(&source[at..end]);
                out.push(SpanStyle {
                    end: text.len(),
                    ..style
                });
            }
            at = end;
        }
    };
    let mut at = 0;
    for (range, style) in &marks {
        let (start, end) = (range.start.max(at), range.end.min(source.len()));
        if start >= end {
            continue;
        }
        if start > at {
            put(at..start, markup);
        }
        put(start..end, *style);
        at = end;
    }
    if source.len() > at {
        put(at..source.len(), markup);
    }
    if text.is_empty() {
        // 只有符号、又藏着的一项：光标、点它都在符号后面。
        map.keep(0, source.len(), 0);
    }
    let raw_marker = match kind {
        TextKind::ListItem { .. } => list_marker(&source[..super::collect::line_end(source, 0)]),
        _ => None,
    }
    .filter(|marker| !hidden[marker.start])
    .map(|marker| map.shown(marker.end));
    if let (Some(caret), Some(preedit)) = (caret, preedit) {
        let base = SpanStyle {
            weight,
            ..SpanStyle::default()
        };
        insert(&mut text, &mut out, map.shown(caret), preedit, base);
    }
    LiveLook {
        text,
        styles: out,
        raw_marker,
        map,
    }
}

/// 原文里哪些字节藏起来：没被渲染出来的字盖住的（符号、缩进），光标没碰着的。
fn hidden_bytes(
    kind: TextKind,
    inline: &Inline,
    source: &str,
    marks: &[(Range<usize>, SpanStyle)],
    caret: Option<usize>,
) -> Vec<bool> {
    let len = source.len();
    let mut covered = vec![false; len];
    for (range, _) in marks {
        covered[range.start.min(len)..range.end.min(len)].fill(true);
    }
    // 每个没盖住的字节归最里面那个包着它的行内格式（大的先填、小的后填盖上去）。
    let mut owner: Vec<Option<usize>> = vec![None; len];
    let mut order: Vec<usize> = (0..inline.elements.len()).collect();
    order.sort_by_key(|index| std::cmp::Reverse(inline.elements[*index].len()));
    for index in order {
        let element = &inline.elements[index];
        owner[element.start.min(len)..element.end.min(len)].fill(Some(index));
    }
    let touches =
        |range: &Range<usize>| caret.is_some_and(|at| range.start <= at && at <= range.end);
    let mut hidden = vec![false; len];
    let mut line_start = 0;
    for (number, line) in source.split('\n').enumerate() {
        let line_end = line_start + line.len();
        let on_line = touches(&(line_start..line_end));
        let first = (line_start..line_end).find(|byte| covered[*byte]);
        let last = (line_start..line_end).rev().find(|byte| covered[*byte]);
        let marker = match (number, kind) {
            (0, TextKind::ListItem { .. }) => {
                list_marker(line).map(|marker| line_start + marker.start..line_start + marker.end)
            }
            _ => None,
        };
        for byte in line_start..line_end {
            if covered[byte] {
                continue;
            }
            hidden[byte] = match (owner[byte], &marker) {
                (Some(index), _) => !touches(&inline.elements[index]),
                (None, Some(marker)) if marker.contains(&byte) => {
                    !caret.is_some_and(|caret| within_marker(line, marker, caret))
                }
                // 整行都是符号（setext 标题的下划线）、行首的 `#`、`>`、缩进、行尾的 `#`：光标在这一行才露出来。
                (None, _) => match (first, last) {
                    (Some(first), Some(last)) if byte > first && byte < last => false,
                    _ => !on_line,
                },
            };
        }
        // 整行藏掉的连前面那个换行一起藏，不空出一行。
        let whole = line_end > line_start && (line_start..line_end).all(|byte| hidden[byte]);
        if whole && line_start > 0 {
            hidden[line_start - 1] = true;
        }
        line_start = line_end + 1;
    }
    hidden
}

/// 渲染出来的字上的分截（`shown`，按渲染出来的字节）照 `inline.sources` 搬到原文上：照原文显示的一截一个字节对一个
/// 字节，不一样长的（转义、实体、软换行）整截取开头那个字的样子。
fn carry(inline: &Inline, shown: &[SpanStyle], marks: &mut Vec<(Range<usize>, SpanStyle)>) {
    let Some(last) = shown.last() else {
        return;
    };
    for span in &inline.sources {
        if span.source.is_empty() {
            continue;
        }
        let first = shown.partition_point(|style| style.end <= span.shown.start);
        if span.shown.len() != span.source.len() {
            let style = shown.get(first).unwrap_or(last);
            marks.push((span.source.clone(), *style));
            continue;
        }
        let mut start = span.shown.start;
        for style in &shown[first..] {
            let end = style.end.min(span.shown.end);
            if end > start {
                let offset = |at: usize| span.source.start + (at - span.shown.start);
                marks.push((offset(start)..offset(end), *style));
                start = end;
            }
            if style.end >= span.shown.end {
                break;
            }
        }
    }
}

/// 正在拼的字插到 `text` 的第 `at` 个字节，按 `style` 排；后面的截跟着往后挪。
fn insert(
    text: &mut String,
    styles: &mut Vec<SpanStyle>,
    at: usize,
    preedit: &str,
    style: SpanStyle,
) {
    text.insert_str(at, preedit);
    let split = styles.partition_point(|span| span.end <= at);
    let start = split.checked_sub(1).map_or(0, |before| styles[before].end);
    if let (Some(span), true) = (styles.get(split).copied(), start < at) {
        // 插在一截中间：这一截剪成两半，拼的字夹在中间。
        styles.insert(split, SpanStyle { end: at, ..span });
    }
    let split = styles.partition_point(|span| span.end <= at);
    for span in &mut styles[split..] {
        span.end += preedit.len();
    }
    styles.insert(
        split,
        SpanStyle {
            end: at + preedit.len(),
            ..style
        },
    );
}

#[cfg(test)]
#[path = "spans_tests.rs"]
mod tests;
