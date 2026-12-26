//! Markdown 里写的 HTML 收成一样的块：切成标签和字（见 `collect_html_tags.rs`），标签按它是什么（[`Role`]）变成段落、
//! 标题、列表、折叠、行内格式，表格见 `collect_html_table.rs`。不认得的标签当没写，里面的字照样显示；脚本、样式表连
//! 里面的字都不要。
//!
//! 一段 HTML（[`HtmlBlock`]，空行为止）整段收齐了才看：引用、列表里每一行前面还有 Markdown 自己的符号，要拼起来才是
//! 一段完整的 HTML（[`Excerpt`]）。对齐、折叠的标签没关上时管着后面的 Markdown，直到关上；别的到这一段末尾为止。

use std::ops::Range;
use std::sync::Arc;

use super::super::document::{Block, Inline, ListMarker, TextKind};
use super::{Active, Collector, Format, TableBuilder};
use crate::units::Align;

#[path = "collect_html_table.rs"]
mod table;
#[path = "collect_html_tags.rs"]
mod tags;

use table::TableState;
use tags::{is_blank, markup, verbatim, words, Excerpt, Markup, Role, Tag};

/// 一段字中间还没关上的标签。
pub(super) struct InlineTag {
    name: String,
    format: Format,
    /// 标签自己在原文里的范围。
    source: Range<usize>,
}

/// 套着的一个块标签。
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Container {
    name: String,
    role: Role,
    align: Option<Align>,
    /// 写在第几层 Markdown 结构里：那一层完了它也就完了。
    depth: usize,
}

/// 正在看的一段 HTML。
pub(super) struct HtmlBlock {
    /// 占原文的哪几行。
    pub(super) lines: Range<usize>,
    /// 里面的字在原文里的一截截。
    parts: Vec<Range<usize>>,
    /// 它排出来的头一块是整篇的第几块。
    first: usize,
    /// 下一块从原文哪里开始。
    pub(super) from: usize,
    /// 下一段字前面的符号。
    marker: Option<ListMarker>,
    /// 前面是只有符号的一项（`- <p>…`）：符号归这段 HTML 的头一段字，它一个字都没有就还回去。
    item: Option<Range<usize>>,
    table: TableState,
}

impl Collector<'_> {
    pub(super) fn start_html(&mut self, range: Range<usize>) {
        let lines = self.whole_lines(range);
        let bare_item = match &self.active {
            Some(Active::Text { marker, inline, .. }) if inline.text.is_empty() => *marker,
            _ => None,
        };
        let item = match bare_item {
            Some(_) => {
                self.active = None;
                self.span.take()
            }
            None => {
                self.finish_active();
                None
            }
        };
        self.html = Some(HtmlBlock {
            parts: Vec::new(),
            first: self.blocks.len(),
            from: lines.start,
            marker: bare_item,
            item,
            table: TableState::default(),
            lines,
        });
    }

    pub(super) fn html_part(&mut self, range: Range<usize>) {
        self.reading().parts.push(range);
    }

    fn reading(&mut self) -> &mut HtmlBlock {
        self.html.as_mut().expect("在一段 HTML 里面")
    }

    /// 下一块从原文 `at` 开始；头一块总从这段 HTML 的行首开始。
    fn next_from(&mut self, at: usize) {
        if self.blocks.len() > self.reading().first {
            self.reading().from = at;
        }
    }

    pub(super) fn finish_html(&mut self) {
        let parts = std::mem::take(&mut self.reading().parts);
        self.read_html(&Excerpt::of(self.source, &parts));
        self.finish_active();
        if self.table.is_some() {
            let end = self.reading().lines.end;
            self.finish_html_table(end);
        }
        self.close_tags();
        // 关上以前一直管着后面的只有对齐和折叠；套在它们里面的也留着，后面好和关上的标签配对。
        let mut outer = 0;
        while let Some(container) = self.containers.get(outer) {
            let stays = match container.role {
                Role::Fold { .. } => true,
                // 段落遇到下一段就自己关上。
                Role::Division | Role::Heading(_) if container.name != "p" => {
                    container.align.is_some() || outer > 0
                }
                _ => false,
            };
            match stays {
                true => outer += 1,
                false => {
                    let container = self.containers.remove(outer);
                    self.left(&container);
                }
            }
        }
        let html = self.html.take().expect("在一段 HTML 里面");
        let mut end = html.lines.end;
        for place in self.places[html.first..].iter_mut().rev() {
            place.lines.end = end;
            end = place.lines.start;
        }
        if let (Some(marker), Some(span)) = (html.marker, html.item) {
            self.start_text(self.item(), Some(marker), span.start);
            self.span = Some(span);
        }
    }

    /// Markdown 的一层结构完了：写在里面的标签没关上的也完了。
    pub(super) fn leave_containers(&mut self) {
        while (self.containers.last()).is_some_and(|container| container.depth > self.depth) {
            self.leave_container(self.containers.len() - 1);
        }
    }

    /// 关上第 `outer` 个和套在它里面的。
    fn leave_container(&mut self, outer: usize) {
        for container in self.containers.split_off(outer).iter().rev() {
            self.left(container);
        }
    }

    fn left(&mut self, container: &Container) {
        match container.role {
            Role::Quote => self.quote_depth -= 1,
            Role::List(_) => {
                self.lists.pop();
            }
            // 空的一项、没字的折叠标题：符号不归后面的字。
            Role::Item | Role::FoldTitle => self.reading().marker = None,
            _ => {}
        }
    }

    pub(super) fn align(&self) -> Align {
        let aligned = |container: &Container| container.align;
        let align = self.containers.iter().rev().find_map(aligned);
        align.unwrap_or_default()
    }

    /// 现在在几层折叠里面：没有标题的收不起来，不算。
    pub(super) fn folds(&self) -> usize {
        let folds =
            |container: &&Container| matches!(container.role, Role::Fold { titled, .. } if titled);
        self.containers.iter().filter(folds).count()
    }

    /// 最里面那层折叠。
    fn fold(&mut self) -> Option<(bool, &mut bool)> {
        (self.containers.iter_mut().rev()).find_map(|container| match &mut container.role {
            Role::Fold { open, titled } => Some((*open, titled)),
            _ => None,
        })
    }

    /// 折叠的标题排出来了，后面的都是它收着的。
    pub(super) fn fold_titled(&mut self) {
        if let Some((_, titled)) = self.fold() {
            *titled = true;
        }
    }

    /// 段落中间的一个标签、一段注释。
    pub(super) fn inline_html(&mut self, range: Range<usize>) {
        // 图的说明里只要字。
        if self.picturing.is_some() {
            return;
        }
        for (_, markup) in markup(&self.source[range.clone()]) {
            match markup {
                Markup::Open(tag) => {
                    if let Some(tag) = self.open_inline(tag, &range) {
                        // 段落中间的块标签管不到别处，当没写。
                        debug_assert!(!matches!(tag.role, Role::Format(_)));
                        self.element(range.clone());
                    }
                }
                Markup::Close(name) if self.close_inline(&name, &range) => {}
                Markup::Close(_) | Markup::Text | Markup::Aside => self.element(range.clone()),
            }
        }
    }

    /// 行内的标签：格式、换行、图。不是的还回来。
    fn open_inline(&mut self, tag: Tag, source: &Range<usize>) -> Option<Tag> {
        match tag.role {
            Role::Format(format) => {
                self.formats[format as usize] += 1;
                if let Some(address) = tag.address {
                    self.links.push(Arc::from(address.trim()));
                }
                self.tags.push(InlineTag {
                    name: tag.name,
                    format,
                    source: source.clone(),
                });
            }
            Role::Break => {
                self.element(source.clone());
                self.break_line(source.clone());
            }
            Role::Picture(picture) => self.append_picture(picture, source.clone()),
            _ => return Some(tag),
        }
        None
    }

    /// 关上最近那个叫 `name` 的行内标签：从它到这里是一个格式。没有开着的返回假。
    fn close_inline(&mut self, name: &str, source: &Range<usize>) -> bool {
        let Some(index) = self.tags.iter().rposition(|tag| tag.name == name) else {
            return false;
        };
        let tag = self.tags.remove(index);
        self.leave(tag.format);
        self.element(tag.source.start..source.end);
        true
    }

    /// 这段字、这个格子完了：没关上的标签也到这里为止，自己藏起来。
    pub(super) fn close_tags(&mut self) {
        self.close_tags_after(0);
    }

    fn close_tags_after(&mut self, kept: usize) {
        for tag in self.tags.split_off(kept) {
            self.leave(tag.format);
            self.element(tag.source);
        }
    }

    /// 另起一行：还没有字的不用。
    fn break_line(&mut self, source: Range<usize>) {
        if (self.collected()).is_some_and(|inline| !inline.text.is_empty()) {
            let style = self.style();
            self.append_styled("\n", style, source);
        }
    }

    /// 格子里另起一段：已经在新的一行开头了的不用。
    fn new_row(&mut self, source: Range<usize>) {
        if (self.collected()).is_some_and(|inline| !inline.text.ends_with('\n')) {
            self.break_line(source);
        }
    }

    fn read_html(&mut self, excerpt: &Excerpt) {
        let mut hidden: Option<String> = None;
        for (range, markup) in markup(&excerpt.text) {
            if let Some(name) = &hidden {
                if matches!(&markup, Markup::Close(closed) if closed == name) {
                    hidden = None;
                }
                continue;
            }
            let source = excerpt.source(range.clone());
            match markup {
                Markup::Open(tag) if matches!(tag.role, Role::Hidden) => hidden = Some(tag.name),
                Markup::Open(tag) if self.in_code() => self.open_in_code(tag, source),
                Markup::Open(tag) if self.table.is_some() => self.open_in_table(tag, source),
                Markup::Open(tag) => {
                    if let Some(tag) = self.open_inline(tag, &source) {
                        self.open_block(tag, source);
                    }
                }
                Markup::Close(name) => {
                    if !self.close_inline(&name, &source) {
                        self.close_block(&name, source);
                    }
                }
                Markup::Text => self.html_text(excerpt, range),
                Markup::Aside => {}
            }
        }
    }

    fn in_code(&self) -> bool {
        matches!(self.active, Some(Active::Code { .. }))
    }

    /// 在表格里、不在格子里。
    fn between_cells(&self) -> bool {
        (self.table.as_ref()).is_some_and(|table| table.cell.is_none())
    }

    fn html_text(&mut self, excerpt: &Excerpt, range: Range<usize>) {
        if self.between_cells() {
            return;
        }
        let text = &excerpt.text[range.clone()];
        let source =
            |part: Range<usize>| excerpt.source(range.start + part.start..range.start + part.end);
        let style = self.style();
        let preformatted = self.tags.iter().any(|tag| tag.name == "pre");
        if self.in_code() || preformatted {
            for (part, shown) in verbatim(text) {
                let bare = match &self.active {
                    Some(Active::Code { inline, .. }) => inline.text.is_empty(),
                    _ => false,
                };
                // 开头的换行不是代码。
                if !(bare && shown == "\n") {
                    self.append_styled(&shown, style, source(part));
                }
            }
            return;
        }
        for (part, shown) in words(text) {
            // 一段字开头的空白、跟在空白后面的空白都不要。
            let joined = (self.collected())
                .is_some_and(|inline| !inline.text.is_empty() && !inline.text.ends_with(is_blank));
            if shown != " " || joined {
                self.append_styled(&shown, style, source(part));
            }
        }
    }

    /// `<pre>` 里的标签：只认换行和标注语言的 `<code>`。
    fn open_in_code(&mut self, tag: Tag, source: Range<usize>) {
        match (&tag.role, &mut self.active) {
            (Role::Break, _) => self.append_styled("\n", self.style(), source),
            (Role::Format(Format::Code), Some(Active::Code { language, .. })) => {
                *language = language.take().or(tag.language);
            }
            _ => {}
        }
    }

    fn open_block(&mut self, tag: Tag, source: Range<usize>) {
        if !tag.role.breaks() {
            return;
        }
        self.finish_active();
        // 段落里放不下块：没写 `</p>` 的在这里关上。
        if let Some(open) = self.containers.iter().rposition(|open| open.name == "p") {
            self.leave_container(open);
        }
        self.next_from(source.start);
        let role = match tag.role {
            Role::Rule => {
                let lines = self.take_lines();
                self.put(Block::Rule, lines);
                self.next_from(source.end);
                return;
            }
            Role::Code(language) => {
                self.active = Some(Active::Code {
                    language: language.or(tag.language),
                    inline: Inline::default(),
                });
                Role::Code(None)
            }
            Role::Quote => {
                self.quote_depth += 1;
                Role::Quote
            }
            Role::List(start) => {
                self.enter_list(start);
                Role::List(start)
            }
            Role::Item => {
                // 上一项没写 `</li>`。
                let list = (self.containers.iter())
                    .rposition(|open| matches!(open.role, Role::List(_)))
                    .map_or(0, |list| list + 1);
                let last = (self.containers[list..].iter())
                    .position(|open| matches!(open.role, Role::Item));
                if let Some(last) = last {
                    self.leave_container(list + last);
                }
                let marker = self.next_marker();
                self.mark(marker);
                Role::Item
            }
            Role::FoldTitle => match self.fold() {
                Some((open, titled)) if !*titled => {
                    self.mark(ListMarker::Fold { open });
                    Role::FoldTitle
                }
                _ => Role::Division,
            },
            Role::Row | Role::Cell { .. } => {
                let in_table =
                    (self.containers.iter()).any(|open| matches!(open.role, Role::Table));
                if in_table {
                    self.table = Some(TableBuilder {
                        align: self.align(),
                        ..TableBuilder::default()
                    });
                    self.reading().table = TableState::default();
                    return self.open_in_table(tag, source);
                }
                // 表格在前面断开了：里面的字照样显示。
                Role::Division
            }
            role => role,
        };
        self.containers.push(Container {
            name: tag.name,
            role,
            align: tag.align,
            depth: self.depth,
        });
    }

    /// 下一段字前面画 `marker`。
    fn mark(&mut self, marker: ListMarker) {
        let html = self.reading();
        html.marker = Some(marker);
        html.item = None;
    }

    pub(super) fn start_html_text(&mut self, at: usize) {
        let heading = (self.containers.iter().rev()).find_map(|open| match open.role {
            Role::Heading(level) => Some(TextKind::Heading(level)),
            _ => None,
        });
        let marker = self.reading().marker.take();
        let (kind, marker) = match (marker, heading) {
            (Some(fold @ ListMarker::Fold { .. }), heading) => {
                (heading.unwrap_or(TextKind::Paragraph), Some(fold))
            }
            (_, Some(heading)) => (heading, None),
            (Some(marker), None) => (self.item(), Some(marker)),
            (None, None) => (self.paragraph(), None),
        };
        self.start_text(kind, marker, at);
    }

    fn close_block(&mut self, name: &str, source: Range<usize>) {
        let role = Role::named(name);
        if self.table.is_some() {
            return self.close_in_table(&role, source);
        }
        if !role.breaks() || (self.in_code() && !matches!(role, Role::Code(_))) {
            return;
        }
        self.finish_active();
        if let Some(open) = self.containers.iter().rposition(|open| open.name == name) {
            self.leave_container(open);
        }
        self.next_from(source.end);
    }
}

#[cfg(test)]
#[path = "collect_html_tests.rs"]
mod tests;
