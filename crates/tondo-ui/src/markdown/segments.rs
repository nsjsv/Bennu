//! 编辑器从上到下分成一段段（[`Segment`]）：文章里的每一块，和块和块之间单独显示原文的行——光标能停的空行、链接
//! 定义这种不显示成块的行。光标所在那块照原文显示，别的块显示渲染好的样子；光标在一段 HTML 里时，它排出来的几块合成
//! 一段照原文显示。
//!
//! 块和块之间的空行大多只是分隔：照「一个空段落 = 前后各一个空行」的写法，从前一个东西（块、单独显示的行、文章开头）
//! 往下数，第偶数个空行、离下一个东西（或文章末尾）还隔着至少一行的，才是光标能停的空段落。在段落末尾回车插进
//! `\n\n`，正好多出一个这样的空行；在它里面打字，它就成了段落、前后的空行又成了分隔。光标所在那一行总单独显示，
//! 光标永远落在某一段里。
//!
//! 原文位置和排好的位置（[`Spot`]）互换见 [`Places`]。

use std::ops::Range;

use super::collect::{line_end, line_start};
use super::document::{table_rows, Block, Document, Unit};
use super::editor_pieces::Laid;
use super::sheet::Spot;
use crate::widgets::press::Units;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Segment {
    /// 文章里第几块。
    Block(usize),
    /// 单独显示原文的一行（行首到行尾，不含换行符）。
    Line(Range<usize>),
    /// 光标所在的那段 HTML：占原文的哪几行，排出来的是文章里哪几块。
    Html {
        lines: Range<usize>,
        blocks: Range<usize>,
    },
}

impl Segment {
    /// 这一段占原文的哪里：光标落在两头之间（含两头）就在这一段里。
    pub(crate) fn range(&self, document: &Document) -> Range<usize> {
        match self {
            Segment::Block(block) => document.lines(*block),
            Segment::Line(range) | Segment::Html { lines: range, .. } => range.clone(),
        }
    }

    /// 是文章里的哪几块；单独显示的一行没有。
    pub(crate) fn blocks(&self) -> Range<usize> {
        match self {
            Segment::Block(block) => *block..*block + 1,
            Segment::Html { blocks, .. } => blocks.clone(),
            Segment::Line(_) => 0..0,
        }
    }
}

/// 整篇分段；光标在原文 `caret` 处（它那一行总单独显示）。
pub(crate) fn segments(document: &Document, source: &str, caret: usize) -> Vec<Segment> {
    let mut gap = Gap {
        caret_line: line_start(source, caret),
        blanks: Vec::new(),
        from_start: true,
        segments: Vec::with_capacity(document.blocks().len() + 1),
    };
    // 下一个还没看过的行、块从哪开始。
    let (mut at, mut block) = (0, 0);
    let count = document.blocks().len();
    while block < count {
        let segment = match document.html(block) {
            Some(html) if html.start <= caret && caret <= html.end => {
                let more = (block..count).take_while(|next| document.html(*next) == Some(html));
                Segment::Html {
                    lines: html.clone(),
                    blocks: block..block + more.count(),
                }
            }
            _ => Segment::Block(block),
        };
        let lines = segment.range(document);
        gap.walk(source, at..lines.start);
        gap.close(false);
        block = segment.blocks().end;
        gap.segments.push(segment);
        at = at.max(lines.end + 1);
    }
    gap.walk(source, at..source.len() + 1);
    gap.close(true);
    gap.segments
}

/// 两个东西之间的空行：看到下一个东西才知道哪几行光标能停。
struct Gap {
    caret_line: usize,
    blanks: Vec<Range<usize>>,
    /// 前一个东西是文章开头。
    from_start: bool,
    segments: Vec<Segment>,
}

impl Gap {
    /// 看行首落在 `lines` 里的那些行。
    fn walk(&mut self, source: &str, lines: Range<usize>) {
        let mut start = lines.start;
        while start < lines.end && start <= source.len() {
            let end = line_end(source, start);
            match blank(&source[start..end]) {
                true => self.blanks.push(start..end),
                false => {
                    self.close(false);
                    self.segments.push(Segment::Line(start..end));
                }
            }
            start = end + 1;
        }
    }

    /// 到了下一个东西（`end` 是文章末尾）：攒着的空行里光标能停的、光标所在的单独显示。
    fn close(&mut self, end: bool) {
        // 文章开头当作前一个东西在两行以前，末尾当作下一个东西在两行以后。
        let lead = usize::from(self.from_start);
        let total = self.blanks.len() + lead + usize::from(end);
        for (index, range) in self.blanks.drain(..).enumerate() {
            let from_previous = index + 1 + lead;
            let to_next = total + 1 - from_previous;
            let stop = from_previous % 2 == 0 && from_previous >= 2 && to_next >= 2;
            if stop || range.start == self.caret_line {
                self.segments.push(Segment::Line(range));
            }
        }
        self.from_start = false;
    }
}

/// 只有空白、引用的 `>` 的行：分隔，不显示。
fn blank(line: &str) -> bool {
    line.chars().all(|char| char == '>' || char.is_whitespace())
}

/// 原文位置和排好的位置互换：`laid` 的每一块就是 `segments` 的每一段。一段字照原文排、藏了符号的按它记着的对法；
/// `shown` 那一段（光标所在的代码块、表格）照原文排；别的渲染好。正在拼的字插在原文 `preedit.0` 处、`preedit.1` 个
/// 字节长。
pub(super) struct Places<'a> {
    pub(super) document: &'a Document,
    pub(super) segments: &'a [Segment],
    pub(super) shown: Option<usize>,
    pub(super) laid: &'a Laid,
    pub(super) preedit: Option<(usize, usize)>,
}

/// 原文位置在不在哪一段里：在第几段里，或者落在哪两段中间的空隙里（前一段、后一段，没有是 `None`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Found {
    In(usize),
    Between(Option<usize>, Option<usize>),
}

/// 原文 `at` 落在哪一段里，或哪两段中间。
pub(crate) fn find(document: &Document, segments: &[Segment], at: usize) -> Found {
    let after = segments.partition_point(|segment| segment.range(document).start <= at);
    let before = after.checked_sub(1);
    match before {
        Some(index) if at <= segments[index].range(document).end => Found::In(index),
        _ => Found::Between(before, (after < segments.len()).then_some(after)),
    }
}

impl Places<'_> {
    fn range(&self, segment: usize) -> Range<usize> {
        self.segments[segment].range(self.document)
    }

    pub(crate) fn find(&self, at: usize) -> Found {
        find(self.document, self.segments, at)
    }

    /// 落在两段中间的位置挪到前一段的末尾（`forward` 是后一段的开头）；没有那一段就挪到另一边。
    pub(crate) fn snap(&self, at: usize, forward: bool) -> usize {
        match self.find(at) {
            Found::In(_) => at,
            Found::Between(before, after) => {
                let before = before.map(|index| self.range(index).end);
                let after = after.map(|index| self.range(index).start);
                match (forward, before, after) {
                    (true, _, Some(after)) | (false, None, Some(after)) => after,
                    (_, Some(before), _) => before,
                    (_, None, None) => at,
                }
            }
        }
    }

    /// `at` 正是某一段的开头、前一段和它之间隔着空行时，那一截空隙（退格删掉它：两段并成一段）。
    pub(crate) fn gap_before(&self, at: usize) -> Option<Range<usize>> {
        let Found::In(index) = self.find(at) else {
            return None;
        };
        let start = self.range(index).start;
        let before = self.range(index.checked_sub(1)?).end;
        (at == start && before + 1 < start).then_some(before..start)
    }

    /// `at` 正是某一段的末尾、它和后一段之间隔着空行时，那一截空隙（Delete 删掉它）。
    pub(crate) fn gap_after(&self, at: usize) -> Option<Range<usize>> {
        let Found::In(index) = self.find(at) else {
            return None;
        };
        let end = self.range(index).end;
        let next = Some(index + 1).filter(|next| *next < self.segments.len())?;
        let after = self.range(next).start;
        (at == end && end + 1 < after).then_some(end..after)
    }

    /// 原文 `at` 在排好的哪里（落在两段中间的算到前一段末尾）。
    pub(crate) fn spot(&self, at: usize) -> Spot {
        let at = self.snap(at, false);
        let Found::In(segment) = self.find(at) else {
            return Spot::default();
        };
        let range = self.range(segment);
        let local = at - range.start;
        if let Some(map) = self.laid.map(segment) {
            let shown = map.shown(local);
            let at = match self.preedit {
                Some((caret, len)) if caret >= range.start && at > caret => shown + len,
                _ => shown,
            };
            return Spot { block: segment, at };
        }
        let at = match (&self.segments[segment], self.shown == Some(segment)) {
            (Segment::Line(_) | Segment::Html { .. }, _) | (_, true) => {
                self.after_preedit(range.start, local, at)
            }
            (Segment::Block(block), false) => match &self.document.blocks()[*block] {
                Block::Text { content, .. } | Block::Code { content, .. } => {
                    content.inline.shown_at(local)
                }
                Block::Table { header, rows, .. } => {
                    let cell = table_cell(header, rows, local);
                    return self.laid.sheet.table_spot(segment, cell);
                }
                Block::Rule => 0,
            },
        };
        Spot { block: segment, at }
    }

    /// 照原文排的一段里原文 `at`（这一段从 `start` 起，`local` 是段里第几个字节）排出来是第几个字节：拼的字后面的往后挪。
    fn after_preedit(&self, start: usize, local: usize, at: usize) -> usize {
        match self.preedit {
            Some((caret, len)) if caret >= start && at > caret => local + len,
            _ => local,
        }
    }

    /// 排好的 `spot` 在原文哪里。
    pub(crate) fn source(&self, spot: Spot) -> usize {
        let Some(segment) = self.segments.get(spot.block) else {
            return 0;
        };
        let range = segment.range(self.document);
        let start = range.start;
        if let Some(map) = self.laid.map(spot.block) {
            // 落在拼的字里的算在光标处，后面的往前挪回来。
            let at = match self.preedit {
                Some((caret, len)) if (start..=range.end).contains(&caret) => {
                    let composing = map.shown(caret - start);
                    match spot.at {
                        at if at >= composing + len => at - len,
                        at if at > composing => composing,
                        at => at,
                    }
                }
                _ => spot.at,
            };
            return start + map.source(at);
        }
        match (segment, self.shown == Some(spot.block)) {
            (Segment::Line(_) | Segment::Html { .. }, _) | (_, true) => match self.preedit {
                // 落在拼的字里的算在光标处。
                Some((caret, len)) if caret >= start && spot.at > caret - start => {
                    start + spot.at.saturating_sub(len).max(caret - start)
                }
                _ => start + spot.at,
            },
            (Segment::Block(block), false) => match &self.document.blocks()[*block] {
                Block::Text { content, .. } | Block::Code { content, .. } => {
                    start + content.inline.source_at(spot.at)
                }
                Block::Table { header, rows, .. } => {
                    let Some((row, column, at)) = self.laid.sheet.table_cell(spot) else {
                        return start;
                    };
                    let cells = table_rows(header, rows).nth(row).unwrap_or_default();
                    match (cells.get(column), cells.last()) {
                        (Some(unit), _) => start + unit.inline.source_at(at),
                        // 短了的一行补的空格子：算在这一行最后一格的末尾。
                        (None, Some(last)) => start + last.inline.source_at(last.inline.text.len()),
                        (None, None) => start,
                    }
                }
                Block::Rule => start,
            },
        }
    }
}

/// 双击、三击按原文位置选：排出来的那个词、那一块（照原文排的块按原文，渲染好的块按渲染出来的字）换回原文位置。
impl Units for Places<'_> {
    fn word_at(&self, byte: usize) -> Range<usize> {
        let spot = self.spot(byte);
        self.back(spot.block, self.laid.sheet.word_at(spot))
    }

    fn line_at(&self, byte: usize) -> Range<usize> {
        let spot = self.spot(byte);
        self.back(spot.block, self.laid.sheet.line_at(spot))
    }
}

impl Places<'_> {
    /// 第 `block` 块排出来的 `range` 换回原文位置。
    fn back(&self, block: usize, range: Range<usize>) -> Range<usize> {
        let at = |at: usize| self.source(Spot { block, at });
        at(range.start)..at(range.end)
    }
}

/// 表格里原文 `local`（从表格的行首数）落在哪一格：第几行、第几列、格里第几个字节。落在竖线、对齐那一行里的算到
/// 前面最近那一格的末尾。
fn table_cell(header: &[Unit], rows: &[Vec<Unit>], local: usize) -> (usize, usize, usize) {
    let start = |unit: &Unit| {
        unit.inline
            .sources
            .first()
            .map_or(0, |span| span.source.start)
    };
    let mut cells = table_rows(header, rows)
        .enumerate()
        .flat_map(|(row, cells)| {
            cells
                .iter()
                .enumerate()
                .map(move |(column, unit)| (row, column, unit))
        });
    let first = cells.next();
    let found = cells
        .take_while(|(_, _, unit)| start(unit) <= local)
        .last()
        .or(first);
    found.map_or((0, 0, 0), |(row, column, unit)| {
        (row, column, unit.inline.shown_at(local))
    })
}
