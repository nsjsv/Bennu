//! 解析好的 Markdown：应用在后台解析一次，留着给 [`super::markdown`] 画，不再每帧重新解析。编辑器改一处以后只重新
//! 解析改到的那一小段（[`Document::edit`]）。
//!
//! 行内格式（粗体、斜体、代码、删除线、链接）按样式段记下，每一截渲染出来的字记着它在原文里的位置；表格保留列对齐
//! 与每个单元格；围栏代码块按标注的语言高亮。每一块记着它占原文的哪几行。能搜的文字按「单元」排好：一段正文、一个
//! 代码块、一个表格单元格各是一个单元，搜索只在单元内匹配，不匹配 Markdown 标记符号。

use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;

use super::collect::{parse, Parsed, Top};
use crate::highlight::TextToken;
use crate::units::Align;

/// 行内样式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InlineStyle {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub strike: bool,
    pub link: bool,
    /// 键帽（`<kbd>`）。
    pub key: bool,
    /// 上标、下标。
    pub above: bool,
    pub below: bool,
}

/// 图片在渲染出来的字里占的那一个字：排的时候空出图那么大一块。
pub(crate) const PICTURE: char = '\u{fffc}';

/// 一行字中间的一张图：渲染出来的第 `at` 个字节是它的 [`PICTURE`]。
#[derive(Debug, Clone, PartialEq)]
pub struct InlinePicture {
    pub at: usize,
    /// 照文章里写的：网址、本机的路径。
    pub link: Arc<str>,
    pub alt: String,
    /// 文章里说要多宽、多高；没说的按图自己的大小。
    pub width: Option<Side>,
    pub height: Option<Side>,
}

/// 图的一边多长。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Side {
    /// 逻辑像素。
    Pixels(f32),
    /// 占这一栏的几成。
    Share(f32),
}

/// 渲染出来的一截字对应原文的哪一截（原文位置从这一块的头一个字节（[`Document::lines`]）数起：改了前面的字，后面的块只
/// 挪它，不用改每一截）。照原文显示的两边一样长；转义、实体、软换行、图片（整个 `![说明](地址)` 是一个
/// [`PICTURE`]）这些不一样长。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceSpan {
    pub shown: Range<usize>,
    pub source: Range<usize>,
}

/// 一个链接：显示出来的哪几个字，通到哪（照文章里写的）。
#[derive(Debug, Clone, PartialEq)]
pub struct InlineLink {
    pub shown: Range<usize>,
    pub to: Arc<str>,
}

/// 带样式的一段文字：`runs` 首尾相接盖住整个 `text`（每段记终点），`sources` 按先后记着每一截在原文里的位置，
/// `elements` 是行内的格式（粗体、斜体、行内代码、删除线、链接、图片）各自连符号在原文里占的范围：编辑器里光标进了
/// 哪个才露出它的符号。一截字整个就是一个格式的（图片、换行标签），原文里没有字可以露，光标碰着时才照原文显示
/// （[`Self::is_whole`]）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Inline {
    pub text: String,
    pub runs: Vec<(usize, InlineStyle)>,
    pub sources: Vec<SourceSpan>,
    pub elements: Vec<Range<usize>>,
    pub pictures: Vec<InlinePicture>,
    /// 按先后，不重叠。
    pub links: Vec<InlineLink>,
}

impl Inline {
    pub(super) fn push(&mut self, text: &str, style: InlineStyle, source: Range<usize>) {
        if text.is_empty() {
            return;
        }
        let start = self.text.len();
        self.text.push_str(text);
        let end = self.text.len();
        self.sources.push(SourceSpan {
            shown: start..end,
            source,
        });
        match self.runs.last_mut() {
            Some((last_end, last_style)) if *last_style == style => *last_end = end,
            _ => self.runs.push((end, style)),
        }
    }

    /// 原文 `source` 那一截整个是一张图。
    pub(super) fn push_picture(
        &mut self,
        mut picture: InlinePicture,
        style: InlineStyle,
        source: Range<usize>,
    ) {
        picture.at = self.text.len();
        self.pictures.push(picture);
        self.push(PICTURE.encode_utf8(&mut [0; 4]), style, source);
    }

    /// 第 `start` 个字节起刚收的字通到 `to`；同一个链接前面收过的接上。
    pub(super) fn link_from(&mut self, start: usize, to: &Arc<str>) {
        let end = self.text.len();
        match self.links.last_mut() {
            Some(last) if Arc::ptr_eq(&last.to, to) => last.shown.end = end,
            _ if start < end => self.links.push(InlineLink {
                shown: start..end,
                to: Arc::clone(to),
            }),
            _ => {}
        }
    }

    /// `span` 整个就是一个行内格式。
    pub(super) fn is_whole(&self, span: &SourceSpan) -> bool {
        self.elements.contains(&span.source)
    }

    /// 没有字、只记着原文里放字的地方（`at`，整篇原文里的位置）：刚打了 `- ` 的列表项、空着的表格格子，点上去
    /// 光标落在这里。
    pub(super) fn placeholder(at: usize) -> Self {
        Self {
            sources: vec![SourceSpan {
                shown: 0..0,
                source: at..at,
            }],
            ..Self::default()
        }
    }

    /// 去掉首尾空白（样式段、原文位置跟着移）；全是空白时 None。
    pub(super) fn trimmed(self) -> Option<Self> {
        let start = self.text.len() - self.text.trim_start().len();
        let end = self.text.trim_end().len();
        (start < end).then(|| self.cut(start..end))
    }

    /// 只去掉末尾的空白（代码块：开头的缩进是代码的一部分）。
    pub(super) fn trimmed_end(self) -> Self {
        let end = self.text.trim_end().len();
        self.cut(0..end)
    }

    /// 原文位置都减去 `origin`（这一块的行首）。
    pub(super) fn relative_to(mut self, origin: usize) -> Self {
        for span in &mut self.sources {
            span.source = span.source.start - origin..span.source.end - origin;
        }
        for element in &mut self.elements {
            *element = element.start - origin..element.end - origin;
        }
        self
    }

    fn cut(self, keep: Range<usize>) -> Self {
        let runs = self
            .runs
            .into_iter()
            .filter(|(run_end, _)| *run_end > keep.start)
            .map(|(run_end, style)| (run_end.min(keep.end) - keep.start, style))
            .fold(Vec::new(), |mut runs: Vec<(usize, InlineStyle)>, run| {
                if runs.last().is_none_or(|last| last.0 < run.0) {
                    runs.push(run);
                }
                runs
            });
        let sources = self
            .sources
            .into_iter()
            .filter(|span| span.shown.end > keep.start && span.shown.start < keep.end)
            .map(|span| {
                let shown = span.shown.start.max(keep.start)..span.shown.end.min(keep.end);
                // 照原文显示的那截跟着一起剪；不一样长的整截留着原文位置。
                let source = match span.shown.len() == span.source.len() {
                    true => {
                        span.source.start + (shown.start - span.shown.start)
                            ..span.source.end - (span.shown.end - shown.end)
                    }
                    false => span.source,
                };
                SourceSpan {
                    shown: shown.start - keep.start..shown.end - keep.start,
                    source,
                }
            })
            .collect();
        let mut pictures = self.pictures;
        pictures.retain(|picture| keep.contains(&picture.at));
        for picture in &mut pictures {
            picture.at -= keep.start;
        }
        let mut links = self.links;
        links.retain(|link| link.shown.end > keep.start && link.shown.start < keep.end);
        for link in &mut links {
            let shown = link.shown.start.max(keep.start)..link.shown.end.min(keep.end);
            link.shown = shown.start - keep.start..shown.end - keep.start;
        }
        Self {
            text: self.text[keep].to_owned(),
            runs,
            sources,
            elements: self.elements,
            pictures,
            links,
        }
    }

    /// 按样式切开：（字节范围，样式）。
    pub fn styled_ranges(&self) -> impl Iterator<Item = (Range<usize>, InlineStyle)> + '_ {
        let mut start = 0;
        self.runs.iter().map(move |(end, style)| {
            let range = start..*end;
            start = *end;
            (range, *style)
        })
    }

    /// 渲染出来的第 `shown` 个字节（字和字之间的位置）在原文里的位置（从这一块的行首数）。照原文显示的一截里一一
    /// 对应，两截交界处算后一截的开头（跳过中间的符号）；不一样长的一截只认两头。没有字的是 0。
    pub fn source_at(&self, shown: usize) -> usize {
        let index = self.sources.partition_point(|span| span.shown.end <= shown);
        match self.sources.get(index) {
            Some(span) if shown <= span.shown.start => span.source.start,
            Some(span) if span.shown.len() == span.source.len() => {
                span.source.start + (shown - span.shown.start)
            }
            Some(span) => span.source.end,
            None => self.sources.last().map_or(0, |span| span.source.end),
        }
    }

    /// 渲染出来到第 `shown` 个字节为止的字，在原文里到哪为止（后面跟着的符号不算）。
    pub(super) fn source_end(&self, shown: usize) -> usize {
        let index = (self.sources).partition_point(|span| span.shown.start < shown);
        match index.checked_sub(1).map(|index| &self.sources[index]) {
            Some(span) if span.shown.len() == span.source.len() && shown < span.shown.end => {
                span.source.start + (shown - span.shown.start)
            }
            Some(span) => span.source.end,
            None => 0,
        }
    }

    /// 原文第 `source` 个字节（从这一块的行首数，字和字之间的位置）在渲染出来的字里的位置：落在符号里（`**`、
    /// 反引号）的算到后面最近的字前面。
    pub fn shown_at(&self, source: usize) -> usize {
        for span in &self.sources {
            if source <= span.source.start {
                return span.shown.start;
            }
            if source <= span.source.end {
                return match span.shown.len() == span.source.len() {
                    true => span.shown.start + (source - span.source.start),
                    false => span.shown.end,
                };
            }
        }
        self.text.len()
    }
}

/// 一段字前面的符号：列表项的，待办项画成勾选框；折叠标题的三角（`<details>` 的 `<summary>`，字是段落或标题）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListMarker {
    Bullet,
    Ordered(u64),
    Task {
        done: bool,
    },
    /// `open` 是文章里写的一开始展没展开。
    Fold {
        open: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextKind {
    Paragraph,
    /// 第几级标题（1 到 6）。
    Heading(u8),
    ListItem {
        depth: usize,
        /// 写在哪个符号后面：几段字都和头一段对齐，后几段不画符号也照它往里缩。
        behind: ListMarker,
    },
    Quote {
        depth: usize,
    },
}

/// 一个能搜的单元：正文段、代码块或表格单元格。
#[derive(Debug, Clone, PartialEq)]
pub struct Unit {
    pub unit: usize,
    pub inline: Inline,
}

/// 代码块的一行：在代码块文字里的范围与高亮记号（行内下标）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeLine {
    pub range: Range<usize>,
    pub tokens: Vec<TextToken>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Text {
        kind: TextKind,
        /// 前面的符号，不算能搜的文字；列表项里第二段起没有。
        marker: Option<ListMarker>,
        /// 每一行靠哪边：引用、前面有符号的都靠左。
        align: Align,
        content: Unit,
    },
    Code {
        language: Option<String>,
        /// 文字在单元里；`lines` 是逐行的高亮（认不出语言时没有记号）。
        content: Unit,
        lines: Vec<CodeLine>,
    },
    Table {
        /// 整个表格靠哪边。
        align: Align,
        /// 每一列怎么对齐（没标的靠左）。
        alignments: Vec<Align>,
        /// 没有表头的是空的（HTML 里写的表格）。
        header: Vec<Unit>,
        rows: Vec<Vec<Unit>>,
    },
    Rule,
}

impl Block {
    /// 排出来的字：表格是各格连起来的，格和格之间一个制表符，行和行之间一个换行，短了的行补上空格子。
    pub(super) fn shown_text(&self) -> Cow<'_, str> {
        match self {
            Block::Text { content, .. } | Block::Code { content, .. } => {
                Cow::Borrowed(&content.inline.text)
            }
            Block::Table { header, rows, .. } => {
                let columns = table_columns(header, rows);
                let row = |cells: &[Unit]| {
                    let texts = (0..columns)
                        .map(|column| cells.get(column).map_or("", |unit| &unit.inline.text));
                    texts.collect::<Vec<_>>().join("\t")
                };
                let rows: Vec<String> = table_rows(header, rows).map(row).collect();
                Cow::Owned(rows.join("\n"))
            }
            Block::Rule => Cow::Borrowed(""),
        }
    }

    /// 里面的单元，按先后。
    fn units_mut(&mut self) -> Box<dyn Iterator<Item = &mut Unit> + '_> {
        match self {
            Block::Text { content, .. } | Block::Code { content, .. } => {
                Box::new(std::iter::once(content))
            }
            Block::Table { header, rows, .. } => {
                Box::new(header.iter_mut().chain(rows.iter_mut().flatten()))
            }
            Block::Rule => Box::new(std::iter::empty()),
        }
    }
}

/// 表格的每一行，有表头的表头在最前。
pub(super) fn table_rows<'a>(
    header: &'a [Unit],
    rows: &'a [Vec<Unit>],
) -> impl Iterator<Item = &'a [Unit]> {
    let header = Some(header).filter(|header| !header.is_empty());
    header.into_iter().chain(rows.iter().map(Vec::as_slice))
}

/// 表格有几列：最长的那一行有几格。
pub(super) fn table_columns(header: &[Unit], rows: &[Vec<Unit>]) -> usize {
    rows.iter()
        .map(Vec::len)
        .fold(header.len(), usize::max)
        .max(1)
}

/// 一块在原文里的地方。
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Place {
    /// 占哪几行：第一行行首到最后一行行尾（不含换行符）。一段 HTML 排出好几块的，几块首尾相接分着这一段。
    pub(super) lines: Range<usize>,
    /// 写在一段 HTML 里的：那一段占哪几行。
    pub(super) html: Option<Range<usize>>,
    /// 在几层折叠里面：折叠标题后面，比它深的都是它收起来的。
    pub(super) folds: usize,
}

impl Place {
    fn moved(&self, shift: impl Fn(usize) -> usize) -> Self {
        let moved = |range: &Range<usize>| shift(range.start)..shift(range.end);
        Self {
            lines: moved(&self.lines),
            html: self.html.as_ref().map(moved),
            folds: self.folds,
        }
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct Document {
    blocks: Vec<Block>,
    /// 每一块在原文里的地方。
    places: Vec<Place>,
    /// 最外层每个结构（段落、标题、列表、引用、代码块、表格……）的起点：改一处以后从这里接着解析。
    tops: Vec<Top>,
    /// 单元 → 所在块的下标（搜索跳过去时滚到那一块）。
    unit_blocks: Vec<usize>,
    /// 有链接定义、脚注定义：别处的字跟着它们变，改一处要整篇重新解析。
    global: bool,
}

/// 改一处以后哪几块换了：原来第 `removed` 那几块换成了从 `removed.start` 起的 `added` 块，后面的块挪了位置。
/// `gone` 是换掉的那几块和它们原来占的行（改之前的原文位置）：编辑器让那几块里的字从原来画着的地方滑到新地方。
#[derive(Debug, Clone, PartialEq)]
pub struct Splice {
    pub removed: Range<usize>,
    pub added: usize,
    pub gone: Vec<(Block, Range<usize>)>,
}

impl Document {
    pub fn parse(markdown: &str) -> Self {
        let mut document = Self::from(parse(markdown, &Top::default(), markdown.len()));
        document.number_units();
        document
    }

    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    /// 第 `block` 块占原文的哪几行；写在 HTML 里的可能只占一行里的一截。
    pub fn lines(&self, block: usize) -> Range<usize> {
        self.places[block].lines.clone()
    }

    /// 第 `block` 块写在一段 HTML 里的话，那一段占原文的哪几行（可能排出好几块）。
    pub(super) fn html(&self, block: usize) -> Option<&Range<usize>> {
        self.places[block].html.as_ref()
    }

    /// 第 `block` 块在几层折叠里面。
    pub(super) fn folds(&self, block: usize) -> usize {
        self.places[block].folds
    }

    pub fn block_of_unit(&self, unit: usize) -> Option<usize> {
        self.unit_blocks.get(unit).copied()
    }

    /// 所有能搜的单元，按出现顺序（单元号递增）。
    pub fn units(&self) -> impl Iterator<Item = &Unit> {
        self.blocks
            .iter()
            .flat_map(|block| -> Box<dyn Iterator<Item = &Unit>> {
                match block {
                    Block::Text { content, .. } | Block::Code { content, .. } => {
                        Box::new(std::iter::once(content))
                    }
                    Block::Table { header, rows, .. } => {
                        Box::new(header.iter().chain(rows.iter().flatten()))
                    }
                    Block::Rule => Box::new(std::iter::empty()),
                }
            })
    }

    /// 原文改了一处（原来 `replaced` 那一段换成了 `inserted` 个字节，`source` 是改好的整篇）：从改到的那个结构前面一个
    /// 最外层结构起重新解析，直到新的结构起点和原来的（挪过位置以后）对上，只换掉中间那几块。
    ///
    /// 对上了还要再多解析一个结构核对：后面那个结构没被前面吞进去（改出一个列表，下面缩进的几行就成了它的），前面的
    /// 最后一个也没因为后面的字变样（没关上的代码块一路吞到底）。对不上就再往后看，每回多看一倍的结构：最坏整篇，也
    /// 只是几遍，不是有几个结构就几遍。
    pub fn edit(&mut self, source: &str, replaced: Range<usize>, inserted: usize) -> Splice {
        if self.global {
            return self.reparse(source);
        }
        let shift = |at: usize| at + inserted - replaced.len();
        let containing = self.tops.partition_point(|top| top.at <= replaced.start);
        let restart = containing
            .checked_sub(2)
            .map_or(Top::default(), |index| self.tops[index].clone());
        let mut after = self.tops.partition_point(|top| top.at <= replaced.end);
        let mut step = 1;
        let parsed = loop {
            let Some(next) = self.tops.get(after) else {
                break parse(source, &restart, source.len());
            };
            let bound = shift(next.at);
            let beyond = self
                .tops
                .get(after + 1)
                .map_or(source.len(), |top| shift(top.at));
            let window = parse(source, &restart, bound);
            let check = parse(source, &restart, beyond);
            let kept = check
                .places
                .partition_point(|place| place.lines.start < bound);
            if check.tops.contains(&next.moved_to(bound))
                && check.blocks[..kept] == window.blocks[..]
                && check.places[..kept] == window.places[..]
            {
                break window;
            }
            after = (after + step).min(self.tops.len());
            step *= 2;
        };
        if parsed.global {
            return self.reparse(source);
        }
        let old_bound = self.tops.get(after).map_or(usize::MAX, |top| top.at);
        let before = |bound: usize| {
            let starts_before = |place: &Place| place.lines.start < bound;
            self.places.partition_point(starts_before)
        };
        let (first, last) = (before(restart.at), before(old_bound));
        let added = parsed.blocks.len();
        let gone_blocks: Vec<Block> = self.blocks.splice(first..last, parsed.blocks).collect();
        let moved = self.places.split_off(last);
        let gone_places = self.places.split_off(first);
        self.places.extend(parsed.places);
        self.places
            .extend(moved.iter().map(|place| place.moved(shift)));
        let moved_tops = self.tops.split_off(after);
        self.tops
            .truncate(self.tops.partition_point(|top| top.at < restart.at));
        self.tops.extend(parsed.tops);
        let moved_tops = moved_tops.iter().map(|top| top.moved_to(shift(top.at)));
        self.tops.extend(moved_tops);
        self.number_units();
        Splice {
            removed: first..last,
            added,
            gone: gone(gone_blocks, gone_places),
        }
    }

    /// 整篇重新解析（有链接定义、脚注定义时）：所有块都换了。
    fn reparse(&mut self, source: &str) -> Splice {
        let old = std::mem::replace(self, Self::parse(source));
        Splice {
            removed: 0..old.blocks.len(),
            added: self.blocks.len(),
            gone: gone(old.blocks, old.places),
        }
    }

    /// 单元号按先后从 0 数，记下每个单元在哪一块。
    fn number_units(&mut self) {
        self.unit_blocks.clear();
        for (index, block) in self.blocks.iter_mut().enumerate() {
            for unit in block.units_mut() {
                unit.unit = self.unit_blocks.len();
                self.unit_blocks.push(index);
            }
        }
    }
}

fn gone(blocks: Vec<Block>, places: Vec<Place>) -> Vec<(Block, Range<usize>)> {
    let lines = places.into_iter().map(|place| place.lines);
    blocks.into_iter().zip(lines).collect()
}

impl From<Parsed> for Document {
    fn from(parsed: Parsed) -> Self {
        Self {
            blocks: parsed.blocks,
            places: parsed.places,
            tops: parsed.tops,
            unit_blocks: Vec::new(),
            global: parsed.global,
        }
    }
}

#[cfg(test)]
#[path = "document_tests.rs"]
mod tests;
