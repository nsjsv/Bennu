//! 文章里的链接：直接写着的网址也算（[`Inline::with_addresses`]），`#标题` 是哪一块（[`Document::heading`]），指针下面的
//! 是哪个（[`link_under`]）。

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use percent_encoding::percent_decode_str;

use super::document::{
    table_rows, Block, Document, Inline, InlineLink, InlineStyle, TextKind, PICTURE,
};
use super::sheet::{Sheet, Spot, Still};

impl Inline {
    /// 直接写着的网址也是链接；已经在链接里的、代码里的不动。
    pub(super) fn with_addresses(mut self) -> Self {
        let found = {
            let taken = self
                .styled_ranges()
                .filter(|(_, style)| style.link || style.code);
            let mut taken = taken.map(|(range, _)| range).peekable();
            let mut found = addresses(&self.text);
            found.retain(|address| {
                while taken.next_if(|taken| taken.end <= address.start).is_some() {}
                taken.peek().is_none_or(|taken| address.end <= taken.start)
            });
            found
        };
        if found.is_empty() {
            return self;
        }
        self.runs = linked_runs(&self, &found);
        let links = found.into_iter().map(|shown| InlineLink {
            to: Arc::from(&self.text[shown.clone()]),
            shown,
        });
        self.links.extend(links);
        self.links.sort_by_key(|link| link.shown.start);
        self
    }

    /// 光标在原文 `caret` 处时是不是在改 `link`：在它的字里，或者在只管它的符号里。贴着两头的不算：刚写完就点得开。
    pub(super) fn edits_link(&self, link: &InlineLink, caret: usize) -> bool {
        let words = self.source_at(link.shown.start)..self.source_end(link.shown.end);
        let own = (self.elements.iter()).filter(|element| {
            self.shown_at(element.start) >= link.shown.start
                && self.shown_at(element.end) <= link.shown.end
        });
        std::iter::once(&words)
            .chain(own)
            .any(|range| range.start < caret && caret < range.end)
    }
}

/// `inline` 的样式，`addresses`（按先后）里的换成链接。
fn linked_runs(inline: &Inline, addresses: &[Range<usize>]) -> Vec<(usize, InlineStyle)> {
    let mut runs = Vec::with_capacity(inline.runs.len() + 2 * addresses.len());
    // 每个网址的两头：到哪为止，到那里为止的是不是网址。
    let ends = addresses
        .iter()
        .flat_map(|address| [(address.start, false), (address.end, true)]);
    let mut ends = ends.peekable();
    for (range, style) in inline.styled_ranges() {
        let mut start = range.start;
        while start < range.end {
            let (end, address) = *ends.peek().unwrap_or(&(range.end, false));
            let end = end.min(range.end);
            if start < end {
                let link = style.link || address;
                runs.push((end, InlineStyle { link, ..style }));
            }
            ends.next_if(|(at, _)| *at <= end);
            start = end;
        }
    }
    runs
}

/// `text` 里直接写着的网址：到空白、尖括号、中文标点为止，句子的标点、多出来的右括号不算。
fn addresses(text: &str) -> Vec<Range<usize>> {
    const SEPARATOR: &str = "://";
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find(SEPARATOR).map(|at| from + at) {
        let before = text[from..at].trim_end_matches(|char: char| char.is_ascii_alphabetic());
        let start = from + before.len();
        from = at + SEPARATOR.len();
        let scheme = &text[start..at];
        if !["http", "https"]
            .iter()
            .any(|web| scheme.eq_ignore_ascii_case(web))
        {
            continue;
        }
        let rest = &text[from..];
        let rest = &rest[..rest.find(ends_address).unwrap_or(rest.len())];
        let address = &rest[..rest.len() - trailing(rest)];
        if !address.is_empty() {
            found.push(start..from + address.len());
        }
        from += rest.len();
    }
    found
}

/// `address` 末尾有几个字节是外面句子的：标点，和里面没有左括号配着的右括号。
fn trailing(address: &str) -> usize {
    let count = |wanted: char| address.matches(wanted).count();
    let mut unpaired = count(')').saturating_sub(count('('));
    let outside = address.chars().rev().take_while(|char| match char {
        ')' if unpaired > 0 => {
            unpaired -= 1;
            true
        }
        char => "?!.,:;*_~'\"".contains(*char),
    });
    outside.map(char::len_utf8).sum()
}

fn ends_address(char: char) -> bool {
    char.is_whitespace()
        || matches!(
            char,
            '<' | '>'
                | '"'
                | '…'
                | PICTURE
                | '\u{2018}'..='\u{201f}'
                | '\u{3000}'..='\u{303f}'
                | '\u{ff00}'..='\u{ffef}'
        )
}

impl Document {
    /// 写成 `#anchor` 的链接跳到第几块：标题的字全小写、空格换成短横、去掉标点就是它的名字，重名的依次加 `-1`、`-2`。
    pub(super) fn heading(&self, anchor: &str) -> Option<usize> {
        let wanted = percent_decode_str(anchor).decode_utf8().ok()?;
        let wanted = wanted.to_lowercase();
        let mut taken: HashMap<String, usize> = HashMap::new();
        self.blocks().iter().position(|block| {
            let Block::Text {
                kind: TextKind::Heading(_),
                content,
                ..
            } = block
            else {
                return false;
            };
            let name = anchor_name(&content.inline.text);
            let earlier = taken.entry(name.clone()).or_default();
            let unique = match *earlier {
                0 => name,
                earlier => format!("{name}-{earlier}"),
            };
            *earlier += 1;
            unique == wanted
        })
    }
}

fn anchor_name(heading: &str) -> String {
    let kept = heading.chars().filter_map(|char| match char {
        ' ' => Some('-'),
        '-' | '_' => Some(char),
        char if char.is_alphanumeric() => Some(char),
        _ => None,
    });
    kept.collect::<String>().to_lowercase()
}

/// `spot` 那里排出来的是文章的哪段字（表格里是哪一格），这段字从那一块排出来的第几个字节开始。代码、分隔线没有链接。
pub(super) fn inline_at<'a>(
    block: &'a Block,
    sheet: &Sheet,
    spot: Spot,
) -> Option<(&'a Inline, usize)> {
    match block {
        Block::Text { content, .. } => Some((&content.inline, 0)),
        Block::Table { header, rows, .. } => {
            let (row, column, _) = sheet.table_cell(spot)?;
            let unit = table_rows(header, rows).nth(row)?.get(column)?;
            let start = sheet.table_spot(spot.block, (row, column, 0)).at;
            Some((&unit.inline, start))
        }
        Block::Code { .. } | Block::Rule => None,
    }
}

/// `(x, y)`（物理像素，相对整篇的左上角）正落在 `links` 里哪个的字上，和它排出来从哪到哪（`spots` 给出）。`near` 是离
/// 这一点最近的位置。
pub(super) fn link_under<'a>(
    sheet: &Sheet,
    links: &'a [InlineLink],
    near: Spot,
    (x, y): (f32, f32),
    spots: impl Fn(&InlineLink) -> [Spot; 2],
) -> Option<(&'a InlineLink, [Spot; 2])> {
    let on = |[from, to]: [Spot; 2]| {
        let rows = sheet.rows(from, to, near.block..near.block + 1, &Still);
        (rows.iter()).any(|row| row.contains(f64::from(x), f64::from(y)))
    };
    // 挨着的两个链接中间那一点两边都算，先看前一个。
    let first = links.partition_point(|link| spots(link)[1] < near);
    (links[first..].iter())
        .map(|link| (link, spots(link)))
        .take_while(|(_, spots)| spots[0] <= near)
        .find(|(_, spots)| on(*spots))
}

#[cfg(test)]
#[path = "links_tests.rs"]
mod tests;
