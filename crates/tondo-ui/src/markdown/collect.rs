//! 把解析器的事件（带原文位置）收成块：行内的字连同它们在原文里的位置、每一块占原文的哪几行、最外层的结构从哪行
//! 开始（改一处以后从那里重新解析，见 [`super::Document::edit`]）。

use std::ops::Range;

use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

use super::document::{Block, CodeLine, Inline, InlineStyle, ListMarker, TextKind, Unit};
use crate::highlight::{language_for_fence, HighlightCheckpoint, LineHighlighter};
use crate::units::Align;

/// 原文 `window` 那一段解析出来的：块和它们占的行、最外层结构的起点（都是整篇原文里的位置），有没有链接定义、脚注
/// 定义（别处的字跟着它们变，改一处要整篇重新解析）。块里的单元号从 0 数起。
pub(super) struct Parsed {
    pub(super) blocks: Vec<Block>,
    pub(super) lines: Vec<Range<usize>>,
    pub(super) tops: Vec<usize>,
    pub(super) global: bool,
}

pub(super) fn parse(source: &str, window: Range<usize>) -> Parsed {
    let base = window.start;
    let mut parser = Parser::new_ext(&source[window], options()).into_offset_iter();
    let mut collector = Collector {
        source,
        ..Collector::default()
    };
    for (event, range) in parser.by_ref() {
        collector.push(event, range.start + base..range.end + base);
    }
    let global = collector.footnotes || parser.reference_definitions().iter().next().is_some();
    let mut parsed = collector.finish();
    parsed.global = global;
    parsed
}

fn options() -> Options {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_FOOTNOTES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    options.insert(Options::ENABLE_HEADING_ATTRIBUTES);
    options.insert(Options::ENABLE_DEFINITION_LIST);
    options.insert(Options::ENABLE_MATH);
    options.insert(Options::ENABLE_SUBSCRIPT);
    options.insert(Options::ENABLE_SUPERSCRIPT);
    options
}

/// `at` 所在那一行的行首。
pub(super) fn line_start(source: &str, at: usize) -> usize {
    source[..at].rfind('\n').map_or(0, |newline| newline + 1)
}

/// `at` 所在那一行的行尾（换行符的位置，最后一行是原文末尾）。
pub(super) fn line_end(source: &str, at: usize) -> usize {
    source[at..]
        .find('\n')
        .map_or(source.len(), |newline| at + newline)
}

/// 正在收集的块。
enum Active {
    Text {
        kind: TextKind,
        marker: Option<ListMarker>,
        inline: Inline,
    },
    Code {
        language: Option<String>,
        inline: Inline,
    },
}

/// 一层列表。
struct List {
    /// 下一个序号（无序列表为 `None`）。
    next: Option<u64>,
    /// 现在这一项的符号。
    marker: ListMarker,
    /// 写在几层引用里面：再往里的引用是列表项里的引用。
    quote_depth: usize,
}

#[derive(Default)]
struct Collector<'a> {
    source: &'a str,
    blocks: Vec<Block>,
    lines: Vec<Range<usize>>,
    tops: Vec<usize>,
    /// 事件套了几层：0 层开始的是最外层的结构。
    depth: usize,
    active: Option<Active>,
    /// 正在收集的块从原文哪里开始、内容到哪里为止。
    span: Option<Range<usize>>,
    /// 套着的列表，外面的在前。
    lists: Vec<List>,
    quote_depth: usize,
    style: InlineStyle,
    /// 嵌套的强调层数：结束时减一，减到 0 才去掉样式。
    bold_depth: usize,
    italic_depth: usize,
    strike_depth: usize,
    link_depth: usize,
    table: Option<TableBuilder>,
    /// 已经收好的单元有几个（下一个单元的编号）。
    units: usize,
    footnotes: bool,
}

#[derive(Default)]
struct TableBuilder {
    alignments: Vec<Alignment>,
    header: Vec<Inline>,
    rows: Vec<Vec<Inline>>,
    row: Vec<Inline>,
    cell: Option<Inline>,
    in_head: bool,
}

impl Collector<'_> {
    fn push(&mut self, event: Event<'_>, range: Range<usize>) {
        match &event {
            Event::Start(_) => {
                if self.depth == 0 {
                    self.tops.push(line_start(self.source, range.start));
                }
                self.depth += 1;
            }
            Event::End(_) => self.depth = self.depth.saturating_sub(1),
            Event::Rule if self.depth == 0 => self.tops.push(line_start(self.source, range.start)),
            _ => {}
        }
        match event {
            Event::Start(tag) => self.start_tag(tag, range),
            Event::End(tag) => self.end_tag(tag, range),
            Event::Text(text) => self.append(&text, range),
            Event::Code(code) | Event::InlineMath(code) | Event::DisplayMath(code) => {
                self.element(range.clone());
                // 原文里还有两头的反引号、美元符：渲染的字对应里面那一截。
                let inner = self.source[range.clone()]
                    .find(&*code)
                    .map_or(range.clone(), |at| {
                        range.start + at..range.start + at + code.len()
                    });
                let style = InlineStyle {
                    code: true,
                    ..self.style
                };
                self.append_styled(&code, style, inner);
            }
            Event::SoftBreak => self.append_break(" ", range),
            Event::HardBreak => self.append_break("\n", range),
            Event::Rule => {
                self.finish_active();
                self.blocks.push(Block::Rule);
                self.lines.push(self.whole_lines(range));
            }
            Event::TaskListMarker(checked) => {
                let task = ListMarker::Task { done: checked };
                if let Some(list) = self.lists.last_mut() {
                    list.marker = task;
                }
                let item = self.item();
                if let Some(Active::Text { kind, marker, .. }) = &mut self.active {
                    (*kind, *marker) = (item, Some(task));
                }
                self.reach(range.end);
            }
            Event::FootnoteReference(label) => self.append(&format!("[{label}]"), range),
            Event::Html(html) | Event::InlineHtml(html) => self.append(&html, range),
        }
    }

    /// 原文 `range` 盖到的整几行。
    fn whole_lines(&self, range: Range<usize>) -> Range<usize> {
        // 结构的范围常连着末尾的换行符：行尾按最后一个字算。
        let last = match range.end > range.start {
            true => self.source[..range.end]
                .char_indices()
                .next_back()
                .map_or(range.start, |(at, _)| at.max(range.start)),
            false => range.start,
        };
        line_start(self.source, range.start)..line_end(self.source, last)
    }

    /// 正在收集的块的内容一直到原文 `end`。
    fn reach(&mut self, end: usize) {
        if let Some(span) = &mut self.span {
            span.end = span.end.max(end);
        }
    }

    fn start_tag(&mut self, tag: Tag<'_>, range: Range<usize>) {
        match tag {
            Tag::Paragraph => self.start_paragraph(range.start),
            Tag::Heading { level, .. } => {
                self.start_text(TextKind::Heading(level as u8), None, range.start);
                self.reach(range.end);
            }
            Tag::BlockQuote(_) => {
                self.finish_active();
                self.quote_depth += 1;
            }
            Tag::CodeBlock(kind) => {
                self.finish_active();
                self.active = Some(Active::Code {
                    language: match kind {
                        CodeBlockKind::Fenced(label) => {
                            let label = label.trim();
                            (!label.is_empty()).then(|| label.to_owned())
                        }
                        CodeBlockKind::Indented => None,
                    },
                    inline: Inline::default(),
                });
                self.span = Some(range);
            }
            Tag::List(start) => {
                self.finish_active();
                self.lists.push(List {
                    next: start,
                    marker: ListMarker::Bullet,
                    quote_depth: self.quote_depth,
                });
            }
            Tag::Item => {
                let marker = self.next_marker();
                self.start_text(self.item(), Some(marker), range.start);
                // 只有符号的一项（`- ` 后面还没字）：这一项也到这一行行尾。
                let first_line = line_end(self.source, range.start);
                self.reach(first_line.min(range.end));
            }
            Tag::Emphasis => {
                self.element(range);
                self.italic_depth += 1;
                self.style.italic = true;
            }
            Tag::Strong => {
                self.element(range);
                self.bold_depth += 1;
                self.style.bold = true;
            }
            Tag::Strikethrough => {
                self.element(range);
                self.strike_depth += 1;
                self.style.strike = true;
            }
            Tag::Link { .. } => {
                self.element(range);
                self.link_depth += 1;
                self.style.link = true;
            }
            Tag::Image { .. } => {
                self.element(range.clone());
                self.append("🖼 ", range.start..range.start);
            }
            Tag::Table(alignments) => {
                self.finish_active();
                self.table = Some(TableBuilder {
                    alignments,
                    ..TableBuilder::default()
                });
                self.span = Some(range);
            }
            Tag::TableHead => {
                if let Some(table) = &mut self.table {
                    table.in_head = true;
                }
            }
            Tag::TableRow => {}
            Tag::TableCell => {
                if let Some(table) = &mut self.table {
                    table.cell = Some(Inline::default());
                }
            }
            Tag::FootnoteDefinition(_) => {
                self.footnotes = true;
                self.finish_active();
            }
            Tag::DefinitionListTitle | Tag::DefinitionListDefinition => self.finish_active(),
            Tag::HtmlBlock
            | Tag::Superscript
            | Tag::Subscript
            | Tag::DefinitionList
            | Tag::MetadataBlock(_) => {}
        }
    }

    fn end_tag(&mut self, tag: TagEnd, range: Range<usize>) {
        match tag {
            TagEnd::Paragraph => {
                if matches!(
                    self.active,
                    Some(Active::Text {
                        kind: TextKind::Paragraph | TextKind::Quote { .. },
                        ..
                    })
                ) {
                    self.finish_active();
                }
            }
            TagEnd::CodeBlock => {
                self.span = Some(range);
                self.finish_active();
            }
            TagEnd::Heading(_) | TagEnd::Item => self.finish_active(),
            TagEnd::BlockQuote(_) => {
                self.finish_active();
                self.quote_depth = self.quote_depth.saturating_sub(1);
            }
            TagEnd::List(_) => {
                self.finish_active();
                self.lists.pop();
            }
            TagEnd::Emphasis => {
                self.italic_depth = self.italic_depth.saturating_sub(1);
                self.style.italic = self.italic_depth > 0;
            }
            TagEnd::Strong => {
                self.bold_depth = self.bold_depth.saturating_sub(1);
                self.style.bold = self.bold_depth > 0;
            }
            TagEnd::Strikethrough => {
                self.strike_depth = self.strike_depth.saturating_sub(1);
                self.style.strike = self.strike_depth > 0;
            }
            TagEnd::Link => {
                self.link_depth = self.link_depth.saturating_sub(1);
                self.style.link = self.link_depth > 0;
            }
            TagEnd::TableHead => {
                if let Some(table) = &mut self.table {
                    table.in_head = false;
                    table.header = std::mem::take(&mut table.row);
                }
            }
            TagEnd::TableRow => {
                if let Some(table) = &mut self.table {
                    let row = std::mem::take(&mut table.row);
                    table.rows.push(row);
                }
            }
            TagEnd::TableCell => {
                if let Some(table) = &mut self.table {
                    // 空着的格子记下它在原文里的地方（两道竖线中间），点上去光标落在那里。
                    let cell = table.cell.take().unwrap_or_default();
                    let inner = &self.source[range.clone()];
                    let at = range.start + (inner.len() - inner.trim_start().len());
                    table
                        .row
                        .push(cell.trimmed().unwrap_or_else(|| Inline::placeholder(at)));
                }
            }
            TagEnd::Table => {
                self.span = Some(range);
                self.finish_table();
            }
            TagEnd::FootnoteDefinition
            | TagEnd::DefinitionListTitle
            | TagEnd::DefinitionListDefinition => self.finish_active(),
            TagEnd::Image
            | TagEnd::HtmlBlock
            | TagEnd::DefinitionList
            | TagEnd::Superscript
            | TagEnd::Subscript
            | TagEnd::MetadataBlock(_) => {}
        }
    }

    /// 现在这层列表里的一项。
    fn item(&self) -> TextKind {
        TextKind::ListItem {
            depth: self.lists.len().saturating_sub(1),
            behind: (self.lists.last()).map_or(ListMarker::Bullet, |list| list.marker),
        }
    }

    /// 现在这层列表里下一项的符号。
    fn next_marker(&mut self) -> ListMarker {
        let Some(list) = self.lists.last_mut() else {
            return ListMarker::Bullet;
        };
        list.marker = match &mut list.next {
            Some(number) => {
                *number += 1;
                ListMarker::Ordered(*number - 1)
            }
            None => ListMarker::Bullet,
        };
        list.marker
    }

    /// 列表项里的头一段接在列表项的符号后面。
    fn start_paragraph(&mut self, at: usize) {
        match &self.active {
            Some(Active::Text { inline, .. }) if inline.text.is_empty() => {}
            _ => self.start_text(self.paragraph(), None, at),
        }
    }

    /// 现在另起一段是什么：列表项里后面几段和它的字对齐，没有符号；引用里的是引用。
    fn paragraph(&self) -> TextKind {
        match (self.lists.last(), self.quote_depth) {
            (Some(list), depth) if list.quote_depth == depth => self.item(),
            (_, 0) => TextKind::Paragraph,
            (_, depth) => TextKind::Quote { depth },
        }
    }

    fn start_text(&mut self, kind: TextKind, marker: Option<ListMarker>, at: usize) {
        self.finish_active();
        self.active = Some(Active::Text {
            kind,
            marker,
            inline: Inline::default(),
        });
        self.span = Some(at..at);
    }

    /// 一个行内格式连符号占原文 `range`：记在正在收的那段字（表格的格子）上。
    fn element(&mut self, range: Range<usize>) {
        if let Some(cell) = self.table.as_mut().and_then(|table| table.cell.as_mut()) {
            cell.elements.push(range);
            return;
        }
        if let Some(Active::Text { inline, .. }) = &mut self.active {
            inline.elements.push(range);
        }
    }

    fn append(&mut self, text: &str, source: Range<usize>) {
        let style = self.style;
        self.append_styled(text, style, source);
    }

    fn append_styled(&mut self, text: &str, style: InlineStyle, source: Range<usize>) {
        if let Some(cell) = self.table.as_mut().and_then(|table| table.cell.as_mut()) {
            cell.push(text, style, source);
            return;
        }
        if self.active.is_none() {
            self.start_paragraph(source.start);
        }
        self.reach(source.end);
        match &mut self.active {
            Some(Active::Text { inline, .. }) => inline.push(text, style, source),
            Some(Active::Code { inline, .. }) => inline.push(
                text,
                InlineStyle {
                    code: true,
                    ..InlineStyle::default()
                },
                source,
            ),
            None => {}
        }
    }

    fn append_break(&mut self, text: &str, source: Range<usize>) {
        match &mut self.active {
            Some(Active::Code { .. }) => self.append_styled("\n", InlineStyle::default(), source),
            _ => self.append(text, source),
        }
    }

    fn next_unit(&mut self) -> usize {
        self.units += 1;
        self.units - 1
    }

    fn finish_active(&mut self) {
        let span = self.span.take().unwrap_or(0..0);
        let lines = self.whole_lines(span);
        let origin = lines.start;
        let block = match self.active.take() {
            Some(Active::Text {
                kind,
                marker,
                inline,
            }) => {
                // 没字的段落、引用不显示；没字的列表项、标题照样有（刚打了 `- `、`# `，光标得有地方放：放在行尾）。
                let inline = match (inline.trimmed(), kind) {
                    (Some(inline), _) => inline,
                    (None, TextKind::ListItem { .. } | TextKind::Heading(_)) => {
                        Inline::placeholder(lines.end)
                    }
                    (None, _) => return,
                };
                Block::Text {
                    kind,
                    marker,
                    content: Unit {
                        unit: self.next_unit(),
                        inline: inline.relative_to(origin),
                    },
                }
            }
            Some(Active::Code { language, inline }) => {
                let inline = inline.trimmed_end().relative_to(origin);
                let lines = highlighted_lines(language.as_deref(), &inline.text);
                Block::Code {
                    language,
                    content: Unit {
                        unit: self.next_unit(),
                        inline,
                    },
                    lines,
                }
            }
            None => return,
        };
        self.blocks.push(block);
        self.lines.push(lines);
    }

    fn finish_table(&mut self) {
        let Some(table) = self.table.take() else {
            return;
        };
        let span = self.span.take().unwrap_or(0..0);
        let lines = self.whole_lines(span);
        let origin = lines.start;
        let mut unit = |inline: Inline| Unit {
            unit: self.next_unit(),
            inline: inline.relative_to(origin),
        };
        let header = table.header.into_iter().map(&mut unit).collect();
        let rows = table
            .rows
            .into_iter()
            .map(|row| row.into_iter().map(&mut unit).collect())
            .collect();
        self.blocks.push(Block::Table {
            alignments: table
                .alignments
                .into_iter()
                .map(|alignment| match alignment {
                    Alignment::Center => Align::Center,
                    Alignment::Right => Align::End,
                    Alignment::Left | Alignment::None => Align::Start,
                })
                .collect(),
            header,
            rows,
        });
        self.lines.push(lines);
    }

    fn finish(mut self) -> Parsed {
        self.finish_active();
        self.finish_table();
        Parsed {
            blocks: self.blocks,
            lines: self.lines,
            tops: self.tops,
            global: false,
        }
    }
}

/// 代码块逐行高亮：标注的语言认不出就只分行、没有记号。
fn highlighted_lines(language: Option<&str>, text: &str) -> Vec<CodeLine> {
    let mut highlighter = language
        .and_then(language_for_fence)
        .map(|language| LineHighlighter::resume(&HighlightCheckpoint::at_start(&language, 0)));
    let mut start = 0;
    text.split('\n')
        .map(|line| {
            let range = start..start + line.len();
            start = range.end + 1;
            let tokens = highlighter
                .as_mut()
                .map_or_else(Vec::new, |highlighter| highlighter.line(line));
            CodeLine { range, tokens }
        })
        .collect()
}
