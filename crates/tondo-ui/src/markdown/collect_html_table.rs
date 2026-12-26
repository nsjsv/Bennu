//! HTML 里写的表格收成和 Markdown 的一样：横跨几列、竖占几行的格子旁边补上空的，每一行一样多格。格子里只有一段字：
//! 另起一段的标签只是换行。

use std::ops::Range;

use super::super::super::document::Inline;
use super::super::{Collector, Format, TableBuilder};
use super::tags::{Role, Tag};
use super::InlineTag;
use crate::units::Align;

/// 收表格时除了格子还要记的。
#[derive(Default)]
pub(super) struct TableState {
    /// 格子里又套了几层表格：套着的不排成表格，每格一行。
    nested: usize,
    /// 上面的格子往下还占着每一列几行。
    spanned: Vec<usize>,
    /// 每一列头一个写明的对齐。
    alignments: Vec<Option<Align>>,
    row_align: Option<Align>,
    /// 这一行都是表头的格子。
    all_headers: bool,
    cell: CellSpan,
}

#[derive(Clone, Copy, Default)]
struct CellSpan {
    columns: usize,
    rows: usize,
    align: Option<Align>,
    /// 这一格开始时开着几个行内标签：格子完了，里面没关上的也完了。
    tags: usize,
}

impl Collector<'_> {
    /// 已经有格子的表格里的一个标签：格子里另起一段的只是换行。
    pub(super) fn open_in_table(&mut self, tag: Tag, source: Range<usize>) {
        let nested = self.reading().table.nested > 0;
        match tag.role {
            Role::Row if !nested => {
                self.end_row(source.start);
                self.reading().table.row_align = tag.align;
            }
            Role::Cell {
                header,
                columns,
                rows,
            } if !nested => {
                self.end_cell(source.start);
                let tags = self.tags.len();
                let state = &mut self.reading().table;
                state.cell = CellSpan {
                    columns,
                    rows,
                    align: tag.align.or(state.row_align),
                    tags,
                };
                state.all_headers &= header;
                self.building().cell = Some(Inline::default());
            }
            _ if self.between_cells() => {}
            Role::Table => {
                self.reading().table.nested += 1;
                self.new_row(source);
            }
            Role::Code(_) => {
                self.new_row(source.clone());
                self.formats[Format::Code as usize] += 1;
                self.tags.push(InlineTag {
                    name: tag.name,
                    format: Format::Code,
                    source,
                });
            }
            Role::Item => {
                self.new_row(source.clone());
                let style = self.style();
                self.append_styled("• ", style, source);
            }
            ref role if role.breaks() => self.new_row(source),
            _ => {
                self.open_inline(tag, &source);
            }
        }
    }

    pub(super) fn close_in_table(&mut self, role: &Role, source: Range<usize>) {
        let nested = self.reading().table.nested > 0;
        match role {
            Role::Table if nested => self.reading().table.nested -= 1,
            Role::Table => {
                self.finish_html_table(source.start);
                let table = (self.containers.iter())
                    .rposition(|open| matches!(open.role, Role::Table))
                    .expect("表格是在它里面开始收的");
                self.leave_container(table);
                self.next_from(source.end);
            }
            Role::Row if !nested => self.end_row(source.start),
            Role::Cell { .. } if !nested => self.end_cell(source.start),
            role if role.breaks() && !self.between_cells() => self.new_row(source),
            _ => {}
        }
    }

    fn building(&mut self) -> &mut TableBuilder {
        self.table.as_mut().expect("正在收一个表格")
    }

    /// 正在收的那一格到原文 `at` 为止。
    fn end_cell(&mut self, at: usize) {
        let state = &mut self.reading().table;
        let span = state.cell;
        state.nested = 0;
        let Some(cell) = self.building().cell.take() else {
            return;
        };
        self.close_tags_after(span.tags);
        self.fill_spanned(at);
        let html = self.html.as_mut().expect("在一段 HTML 里面");
        let state = &mut html.table;
        let table = self.table.as_mut().expect("正在收一个表格");
        let first = table.row.len();
        let columns = first..first + span.columns;
        if state.spanned.len() < columns.end {
            state.spanned.resize(columns.end, 0);
            state.alignments.resize(columns.end, None);
        }
        for column in columns {
            state.spanned[column] = span.rows - 1;
            let align = &mut state.alignments[column];
            *align = align.or(span.align);
            table.row.push(Inline::placeholder(at));
        }
        if let Some(cell) = cell.trimmed() {
            table.row[first] = cell.with_addresses();
        }
    }

    /// 上面的格子占着的几列空着。
    fn fill_spanned(&mut self, at: usize) {
        let html = self.html.as_mut().expect("在一段 HTML 里面");
        let table = self.table.as_mut().expect("正在收一个表格");
        while let Some(left) = (html.table.spanned)
            .get_mut(table.row.len())
            .filter(|left| **left > 0)
        {
            *left -= 1;
            table.row.push(Inline::placeholder(at));
        }
    }

    fn end_row(&mut self, at: usize) {
        self.end_cell(at);
        let all_headers = std::mem::replace(&mut self.reading().table.all_headers, true);
        if self.building().row.is_empty() {
            return;
        }
        self.fill_spanned(at);
        let table = self.building();
        let row = std::mem::take(&mut table.row);
        match all_headers && table.header.is_empty() && table.rows.is_empty() {
            true => table.header = row,
            false => table.rows.push(row),
        }
    }

    /// 表格收完了：每一行都补成一样多格，单元号除以列数才是第几行。一个字都没有的不要。
    pub(super) fn finish_html_table(&mut self, at: usize) {
        self.end_row(at);
        let state = std::mem::take(&mut self.reading().table);
        let default = self.align();
        let table = self.building();
        table.alignments = (state.alignments.iter())
            .map(|align| align.unwrap_or(default))
            .collect();
        let columns = table.alignments.len();
        let header = Some(&mut table.header).filter(|header| !header.is_empty());
        for row in header.into_iter().chain(&mut table.rows) {
            row.resize(columns, Inline::placeholder(at));
        }
        let empty = |row: &Vec<Inline>| row.iter().all(|cell| cell.text.is_empty());
        match empty(&table.header) && table.rows.iter().all(empty) {
            true => self.table = None,
            false => self.finish_table(),
        }
    }
}
