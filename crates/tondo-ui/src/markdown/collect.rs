//! 把解析器的事件（带原文位置）收成块：行内的字连同它们在原文里的位置、每一块占原文的哪几行、最外层的结构从哪行
//! 开始（改一处以后从那里重新解析，见 [`super::Document::edit`]）。里面写的 HTML 见 `collect_html.rs`。

use std::ops::Range;
use std::sync::Arc;

use pulldown_cmark::{Alignment, CodeBlockKind, Event, LinkType, Options, Parser, Tag, TagEnd};

use super::document::{
    Block, CodeLine, Inline, InlinePicture, InlineStyle, ListMarker, Place, TextKind, Unit,
};
use crate::highlight::{language_for_fence, HighlightCheckpoint, LineHighlighter};
use crate::units::Align;

/// 原文 `window` 那一段解析出来的：块和它们在哪、最外层结构的起点（都是整篇原文里的位置），有没有链接定义、脚注
/// 定义（别处的字跟着它们变，改一处要整篇重新解析）。块里的单元号从 0 数起。
pub(super) struct Parsed {
    pub(super) blocks: Vec<Block>,
    pub(super) places: Vec<Place>,
    pub(super) tops: Vec<Top>,
    pub(super) global: bool,
}

/// 最外层一个结构的起点：能从这里接着解析。
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Top {
    /// 从原文哪一行的行首开始。
    pub(super) at: usize,
    /// 到这里还没关上的 HTML 标签（对齐、折叠），管着它。
    within: Arc<[Container]>,
}

impl Top {
    /// 挪到原文 `at` 的同一个。
    pub(super) fn moved_to(&self, at: usize) -> Self {
        Self {
            at,
            within: Arc::clone(&self.within),
        }
    }
}

/// 从 `start` 解析到原文 `end`。
pub(super) fn parse(source: &str, start: &Top, end: usize) -> Parsed {
    let (base, window) = (start.at, start.at..end);
    let mut parser = Parser::new_ext(&source[window], options()).into_offset_iter();
    let mut collector = Collector {
        source,
        containers: start.within.to_vec(),
        within: Arc::clone(&start.within),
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

/// 套着算的行内格式：里面几层一样的，外面那层结束了才算完。
#[derive(Clone, Copy, Debug, PartialEq)]
enum Format {
    Bold,
    Italic,
    Strike,
    Link,
    Above,
    Below,
    Code,
    /// 键帽。
    Key,
}

const FORMATS: usize = 8;

/// 正在收的图片：里面的字是说明，不是正文；说明里又套着的图不算，`nested` 记着套了几层。
struct Picturing {
    picture: InlinePicture,
    source: Range<usize>,
    nested: usize,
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
    places: Vec<Place>,
    tops: Vec<Top>,
    /// 事件套了几层：0 层开始的是最外层的结构。
    depth: usize,
    active: Option<Active>,
    /// 正在收集的块从原文哪里开始、内容到哪里为止。
    span: Option<Range<usize>>,
    /// 套着的列表，外面的在前。
    lists: Vec<List>,
    quote_depth: usize,
    /// 每种 [`Format`] 现在套了几层。
    formats: [usize; FORMATS],
    /// 套着的链接通到哪，里面的在后。
    links: Vec<Arc<str>>,
    picturing: Option<Picturing>,
    table: Option<TableBuilder>,
    /// 一段字中间还没关上的标签（`<b>`、`<kbd>`）。
    tags: Vec<InlineTag>,
    /// 套着的块标签（`<div>`、`<ul>`），外面的在前：对齐的、折叠的关上以前一直管着后面的 Markdown。
    containers: Vec<Container>,
    /// 上一个最外层结构开始时的 [`Self::containers`]：大多没变，几个结构共用一份。
    within: Arc<[Container]>,
    /// 正在看的那段 HTML。
    html: Option<HtmlBlock>,
    /// 已经收好的单元有几个（下一个单元的编号）。
    units: usize,
    footnotes: bool,
}

#[derive(Default)]
struct TableBuilder {
    align: Align,
    alignments: Vec<Align>,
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
                self.top(range.start);
                self.depth += 1;
            }
            Event::End(_) => self.depth = self.depth.saturating_sub(1),
            Event::Rule => self.top(range.start),
            _ => {}
        }
        match event {
            Event::Start(tag) => self.start_tag(tag, range),
            Event::End(tag) => {
                self.end_tag(tag, range);
                self.leave_containers();
            }
            // 引用、列表里的 HTML 缩进用的制表符拆出来的空格，不是原文里的字。
            Event::Text(_) if self.html.is_some() => {}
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
                    ..self.style()
                };
                self.append_styled(&code, style, inner);
            }
            Event::SoftBreak => self.append_break(" ", range),
            Event::HardBreak => self.append_break("\n", range),
            Event::Rule => {
                self.finish_active();
                self.put(Block::Rule, self.whole_lines(range));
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
            Event::Html(_) => self.html_part(range),
            Event::InlineHtml(_) => self.inline_html(range),
        }
    }

    /// 要是最外层的结构从原文 `at` 那一行开始，记下来。
    fn top(&mut self, at: usize) {
        if self.depth > 0 {
            return;
        }
        if *self.within != self.containers {
            self.within = Arc::from(self.containers.as_slice());
        }
        self.tops.push(Top {
            at: line_start(self.source, at),
            within: Arc::clone(&self.within),
        });
    }

    fn put(&mut self, block: Block, lines: Range<usize>) {
        self.places.push(Place {
            lines,
            html: self.html.as_ref().map(|html| html.lines.clone()),
            folds: self.folds(),
        });
        self.blocks.push(block);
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
                self.enter_list(start);
            }
            Tag::Item => {
                let marker = self.next_marker();
                self.start_text(self.item(), Some(marker), range.start);
                // 只有符号的一项（`- ` 后面还没字）：这一项也到这一行行尾。
                let first_line = line_end(self.source, range.start);
                self.reach(first_line.min(range.end));
            }
            Tag::Emphasis => self.enter(Format::Italic, range),
            Tag::Strong => self.enter(Format::Bold, range),
            Tag::Strikethrough => self.enter(Format::Strike, range),
            Tag::Link {
                link_type,
                dest_url,
                ..
            } => {
                self.links.push(match link_type {
                    LinkType::Email => format!("mailto:{dest_url}").into(),
                    _ => Arc::from(&*dest_url),
                });
                self.enter(Format::Link, range);
            }
            Tag::Superscript => self.enter(Format::Above, range),
            Tag::Subscript => self.enter(Format::Below, range),
            Tag::Image { dest_url, .. } => match &mut self.picturing {
                Some(outer) => outer.nested += 1,
                None => {
                    self.picturing = Some(Picturing {
                        picture: InlinePicture {
                            at: 0,
                            link: Arc::from(&*dest_url),
                            alt: String::new(),
                            width: None,
                            height: None,
                        },
                        source: range,
                        nested: 0,
                    });
                }
            },
            Tag::Table(alignments) => {
                self.finish_active();
                self.table = Some(TableBuilder {
                    align: self.align(),
                    alignments: (alignments.into_iter())
                        .map(|alignment| match alignment {
                            Alignment::Center => Align::Center,
                            Alignment::Right => Align::End,
                            Alignment::Left | Alignment::None => Align::Start,
                        })
                        .collect(),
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
            Tag::HtmlBlock => self.start_html(range),
            Tag::DefinitionList | Tag::MetadataBlock(_) => {}
        }
    }

    fn end_tag(&mut self, tag: TagEnd, range: Range<usize>) {
        match tag {
            TagEnd::Paragraph => {
                self.close_tags();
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
            TagEnd::Emphasis => self.leave(Format::Italic),
            TagEnd::Strong => self.leave(Format::Bold),
            TagEnd::Strikethrough => self.leave(Format::Strike),
            TagEnd::Link => self.leave(Format::Link),
            TagEnd::Superscript => self.leave(Format::Above),
            TagEnd::Subscript => self.leave(Format::Below),
            TagEnd::Image => match self.picturing.take() {
                Some(outer) if outer.nested > 0 => {
                    self.picturing = Some(Picturing {
                        nested: outer.nested - 1,
                        ..outer
                    });
                }
                Some(whole) => self.append_picture(whole.picture, whole.source),
                None => unreachable!("图片的开头和结尾成对"),
            },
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
                self.close_tags();
                if let Some(table) = &mut self.table {
                    // 空着的格子记下它在原文里的地方（两道竖线中间），点上去光标落在那里。
                    let cell = table.cell.take().unwrap_or_default();
                    let inner = &self.source[range.clone()];
                    let at = range.start + (inner.len() - inner.trim_start().len());
                    table.row.push(match cell.trimmed() {
                        Some(cell) => cell.with_addresses(),
                        None => Inline::placeholder(at),
                    });
                }
            }
            TagEnd::Table => {
                self.span = Some(range);
                self.finish_table();
            }
            TagEnd::FootnoteDefinition
            | TagEnd::DefinitionListTitle
            | TagEnd::DefinitionListDefinition => self.finish_active(),
            TagEnd::HtmlBlock => self.finish_html(),
            TagEnd::DefinitionList | TagEnd::MetadataBlock(_) => {}
        }
    }

    /// 现在这层列表里的一项。
    fn item(&self) -> TextKind {
        TextKind::ListItem {
            depth: self.lists.len().saturating_sub(1),
            // HTML 里有不写在列表里的 `<li>`。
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

    fn enter_list(&mut self, start: Option<u64>) {
        self.lists.push(List {
            next: start,
            marker: ListMarker::Bullet,
            quote_depth: self.quote_depth,
        });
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

    /// 进了一个行内格式，它连符号占原文 `range`。
    fn enter(&mut self, format: Format, range: Range<usize>) {
        self.element(range);
        self.formats[format as usize] += 1;
    }

    fn leave(&mut self, format: Format) {
        self.formats[format as usize] -= 1;
        if format == Format::Link {
            self.links.pop();
        }
    }

    fn style(&self) -> InlineStyle {
        let within = |format: Format| self.formats[format as usize] > 0;
        InlineStyle {
            bold: within(Format::Bold),
            italic: within(Format::Italic),
            strike: within(Format::Strike),
            link: within(Format::Link),
            above: within(Format::Above),
            below: within(Format::Below),
            code: within(Format::Code),
            key: within(Format::Key),
        }
    }

    /// 原文 `at` 那里有字、图，还没有哪一段接着：起一段。
    fn open_text(&mut self, at: usize) {
        let in_cell = self
            .table
            .as_ref()
            .is_some_and(|table| table.cell.is_some());
        if !in_cell && self.active.is_none() {
            match self.html {
                Some(_) => self.start_html_text(at),
                None => self.start_paragraph(at),
            }
        }
    }

    /// 一个行内格式连符号占原文 `range`：记在正在收的那段字（表格的格子）上。一段 HTML 整段照原文改，不一个个露出
    /// 符号，不用记。
    fn element(&mut self, range: Range<usize>) {
        if self.picturing.is_some() || self.html.is_some() {
            return;
        }
        if let Some(cell) = self.table.as_mut().and_then(|table| table.cell.as_mut()) {
            cell.elements.push(range);
            return;
        }
        if let Some(Active::Text { inline, .. }) = &mut self.active {
            inline.elements.push(range);
        }
    }

    fn append(&mut self, text: &str, source: Range<usize>) {
        // 换行标签后面跟着的换行、空格不是字。
        let lead = match self.collected() {
            Some(inline) if inline.text.ends_with('\n') => {
                text.len() - text.trim_start_matches(' ').len()
            }
            _ => 0,
        };
        if lead < text.len() {
            let style = self.style();
            self.append_styled(&text[lead..], style, source.start + lead..source.end);
        }
    }

    /// 正在收的那段字、那个格子里已经有的。
    fn collected(&self) -> Option<&Inline> {
        let cell = self.table.as_ref().and_then(|table| table.cell.as_ref());
        cell.or(match &self.active {
            Some(Active::Text { inline, .. }) => Some(inline),
            Some(Active::Code { .. }) | None => None,
        })
    }

    /// 原文 `source` 那一截是一张图。
    fn append_picture(&mut self, picture: InlinePicture, source: Range<usize>) {
        let style = self.style();
        self.open_text(source.start);
        self.element(source.clone());
        self.reach(source.end);
        self.extend(|inline| inline.push_picture(picture, style, source));
    }

    fn append_styled(&mut self, text: &str, style: InlineStyle, source: Range<usize>) {
        if let Some(picturing) = &mut self.picturing {
            picturing.picture.alt.push_str(text);
            return;
        }
        self.open_text(source.start);
        self.reach(source.end);
        if let Some(Active::Code { inline, .. }) = &mut self.active {
            let style = InlineStyle {
                code: true,
                ..InlineStyle::default()
            };
            inline.push(text, style, source);
            return;
        }
        self.extend(|inline| inline.push(text, style, source));
    }

    /// 接在正在收的那段字、那个格子后面；在链接里的记上通到哪。
    fn extend(&mut self, push: impl FnOnce(&mut Inline)) {
        let cell = self.table.as_mut().and_then(|table| table.cell.as_mut());
        let Some(inline) = cell.or(match &mut self.active {
            Some(Active::Text { inline, .. }) => Some(inline),
            Some(Active::Code { .. }) | None => None,
        }) else {
            return;
        };
        let start = inline.text.len();
        push(inline);
        if let Some(to) = self.links.last() {
            inline.link_from(start, to);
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

    /// 正在收的块在原文里的地方：里面的位置从它的开头数。
    fn take_lines(&mut self) -> Range<usize> {
        let span = self.span.take().unwrap_or(0..0);
        match &self.html {
            // 到哪为止看完这段 HTML 再定。
            Some(html) => html.from..html.from,
            None => self.whole_lines(span),
        }
    }

    fn finish_active(&mut self) {
        if self.html.is_none() {
            self.close_tags();
        }
        let lines = self.take_lines();
        let origin = lines.start;
        let block = match self.active.take() {
            Some(Active::Text {
                kind,
                marker,
                inline,
            }) => {
                // 没字的段落、引用不显示；没字的列表项、标题照样有（刚打了 `- `、`# `，光标得有地方放：放在行尾）。
                let inline = match (inline.trimmed(), kind) {
                    (Some(inline), _) => inline.with_addresses(),
                    (None, _) if self.html.is_some() => return,
                    (None, TextKind::ListItem { .. } | TextKind::Heading(_)) => {
                        Inline::placeholder(lines.end)
                    }
                    (None, _) => return,
                };
                Block::Text {
                    kind,
                    marker,
                    align: match (kind, marker) {
                        (TextKind::Quote { .. }, _) | (_, Some(_)) => Align::Start,
                        (_, None) => self.align(),
                    },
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
        let titles_fold = matches!(
            block,
            Block::Text {
                marker: Some(ListMarker::Fold { .. }),
                ..
            }
        );
        self.put(block, lines);
        if titles_fold {
            self.fold_titled();
        }
    }

    fn finish_table(&mut self) {
        let Some(table) = self.table.take() else {
            return;
        };
        let lines = self.take_lines();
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
        let table = Block::Table {
            align: table.align,
            alignments: table.alignments,
            header,
            rows,
        };
        self.put(table, lines);
    }

    fn finish(mut self) -> Parsed {
        self.finish_active();
        self.finish_table();
        Parsed {
            blocks: self.blocks,
            places: self.places,
            tops: self.tops,
            global: false,
        }
    }
}

/// 代码块逐行高亮：标注的语言认不出就只分行、没有记号。
pub(super) fn highlighted_lines(language: Option<&str>, text: &str) -> Vec<CodeLine> {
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

#[path = "collect_html.rs"]
mod html;

use html::{Container, HtmlBlock, InlineTag};
