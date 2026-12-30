//! 编辑器里按 Tab、Shift+Tab 在原文上做什么（只看原文，好单独测）：列表里的一项连着它底下的往里、往外挪一层；代码往里、
//! 往外缩；表格里去下一格、上一格。别处不动：段落开头的空格在 Markdown 里会把它变成代码。

use std::ops::Range;

use super::collect::{line_end, line_start};
use super::editor_rules::{marker, Marker, Prefix, Rewrite, Within};

/// 往里缩一层，代码里没有别的可照着的时候用它。
const CODE_INDENT: &str = "    ";
/// 一个制表符顶几个空格（Markdown 定的）。
const TAB_COLUMNS: usize = 4;

/// Tab：`within` 是选中的开头在什么里面，那一段到原文 `end` 为止。没有要做的是 `None`。
pub(super) fn tab(
    source: &str,
    selection: Range<usize>,
    within: Within,
    end: usize,
) -> Option<Rewrite> {
    match within {
        Within::Text => nest(source, selection),
        Within::Code => Some(indent_code(source, selection)),
        Within::Table => next_cell(source, selection.end, end),
    }
}

pub(super) fn back_tab(source: &str, selection: Range<usize>, within: Within) -> Option<Rewrite> {
    match within {
        Within::Text => unnest(source, selection),
        Within::Code => Some(unindent_code(source, selection)),
        Within::Table => previous_cell(source, selection.start),
    }
}

/// 列表里的一项。缩进、字从第几列起都从引用符号后面数。
struct Item {
    start: usize,
    indent: usize,
    text: usize,
    /// 有序的是第几。
    number: Option<u64>,
}

impl Item {
    /// 从 `start` 起的这一行是列表项的话。
    fn at(source: &str, start: usize) -> Option<Self> {
        let line = &source[start..line_end(source, start)];
        let list = Prefix::of(line).list?;
        let (_, len) = marker(&line[list.indent.end..]).expect("刚认出来的列表项");
        let sign = line[list.indent.end..][..len].trim_end();
        let indent = columns(&line[list.indent]);
        Some(Self {
            start,
            indent,
            text: indent + sign.len() + 1,
            number: match list.marker {
                Marker::Bullet(_) => None,
                Marker::Ordered { number, .. } => Some(number),
            },
        })
    }

    /// 同一个列表里排在它上面的各项，从近到远。
    fn above<'a>(&self, source: &'a str) -> impl Iterator<Item = Item> + 'a {
        let mut line = self.start;
        std::iter::from_fn(move || {
            // 空行后面顶着头写的不是列表项，列表就到那里为止。
            let mut ends = false;
            loop {
                line = line_start(source, line.checked_sub(1)?);
                let text = &source[line..line_end(source, line)];
                if let Some(item) = Item::at(source, line) {
                    return Some(item);
                }
                let blank = text.trim().is_empty();
                if blank && ends {
                    line = 0;
                    return None;
                }
                ends = !blank && !text.starts_with([' ', '\t']);
            }
        })
    }
}

/// 往里一层：成为上面离得最近、不比它靠里的那一项的下级，和那一项已经有的下级对齐。上面没有能收它的不动。
fn nest(source: &str, selection: Range<usize>) -> Option<Rewrite> {
    let item = Item::at(source, line_start(source, selection.start))?;
    let mut above = item.above(source);
    let mut sibling: Option<Item> = None;
    let parent = loop {
        let each = above.next()?;
        if each.indent <= item.indent {
            break each;
        }
        if sibling
            .as_ref()
            .is_none_or(|last| each.indent < last.indent)
        {
            sibling = Some(each);
        }
    };
    let to = sibling.as_ref().map_or(parent.text, |last| last.indent);
    let number = sibling
        .and_then(|last| last.number)
        .map_or(1, |last| last + 1);
    (to > item.indent).then(|| move_item(source, selection, &item, to, number))
}

/// 往外一层：和收着它的那一项并排，排在它后面。已经在最外面的不动。
fn unnest(source: &str, selection: Range<usize>) -> Option<Rewrite> {
    let item = Item::at(source, line_start(source, selection.start))?;
    if item.indent == 0 {
        return None;
    }
    let parent = item.above(source).find(|each| each.indent < item.indent);
    let to = parent.as_ref().map_or(0, |parent| parent.indent);
    let number = parent
        .and_then(|parent| parent.number)
        .map_or(1, |last| last + 1);
    Some(move_item(source, selection, &item, to, number))
}

/// `item` 连着选中的别的项、它们底下的一起挪到第 `to` 列，有序的改成第 `number`。
fn move_item(
    source: &str,
    selection: Range<usize>,
    item: &Item,
    to: usize,
    number: u64,
) -> Rewrite {
    let mut end = line_end(source, selection.end);
    let mut next = end;
    while next < source.len() {
        let line = next + 1..line_end(source, next + 1);
        let text = &source[line.clone()];
        let quote = Prefix::of(text).quote;
        let below = columns(leading(&text[quote..])) > item.indent;
        next = line.end;
        match text[quote..].trim().is_empty() {
            true => {}
            false if below => end = line.end,
            false => break,
        }
    }
    rewrite_lines(source, item.start..end, selection, |line| {
        let quote = Prefix::of(line).quote;
        let indent = leading(&line[quote..]);
        let body = &line[quote + indent.len()..];
        // 接着上一行写、顶着头的那种行没有缩进可减。
        let moved = (columns(indent) + to).saturating_sub(item.indent);
        let body = match (line.as_ptr() == source[item.start..].as_ptr(), item.number) {
            (true, Some(_)) => {
                let digits = body.trim_start_matches(|c: char| c.is_ascii_digit());
                format!("{number}{digits}")
            }
            _ => body.to_owned(),
        };
        match body.is_empty() {
            true => line.to_owned(),
            false => format!("{}{}{body}", &line[..quote], " ".repeat(moved)),
        }
    })
}

fn indent_code(source: &str, selection: Range<usize>) -> Rewrite {
    let lines = whole_lines(source, &selection);
    let above = line_start(source, lines.start.saturating_sub(1));
    let tabs = source[above..lines.end]
        .lines()
        .any(|line| line.starts_with('\t'));
    let unit = if tabs { "\t" } else { CODE_INDENT };
    if !source[selection.clone()].contains('\n') {
        let caret = selection.start + unit.len();
        return Rewrite {
            range: selection,
            text: unit.to_owned(),
            select: caret..caret,
        };
    }
    rewrite_lines(source, lines, selection, |line| match line.is_empty() {
        true => String::new(),
        false => format!("{unit}{line}"),
    })
}

fn unindent_code(source: &str, selection: Range<usize>) -> Rewrite {
    let lines = whole_lines(source, &selection);
    rewrite_lines(source, lines, selection, |line| {
        let spaces = line.len() - line.trim_start_matches(' ').len();
        let less = line.strip_prefix('\t');
        less.unwrap_or(&line[spaces.min(CODE_INDENT.len())..])
            .to_owned()
    })
}

fn whole_lines(source: &str, selection: &Range<usize>) -> Range<usize> {
    line_start(source, selection.start)..line_end(source, selection.end)
}

/// `lines`（整行）逐行换成 `rewrite` 给的，选中的还是原来那几个字：行首改了，离行尾多远不变。
fn rewrite_lines(
    source: &str,
    lines: Range<usize>,
    selection: Range<usize>,
    rewrite: impl Fn(&str) -> String,
) -> Rewrite {
    let mut text = String::new();
    let mut select = selection.clone();
    let mut start = lines.start;
    for line in source[lines.clone()].split('\n') {
        if start > lines.start {
            text.push('\n');
        }
        let new_start = lines.start + text.len();
        let written = rewrite(line);
        let moved = |at: usize| new_start + (at - start + written.len()).saturating_sub(line.len());
        let within = start..=start + line.len();
        if within.contains(&selection.start) {
            select.start = moved(selection.start);
        }
        if within.contains(&selection.end) {
            select.end = moved(selection.end);
        }
        text.push_str(&written);
        start += line.len() + 1;
    }
    Rewrite {
        range: lines,
        text,
        select,
    }
}

/// 光标去下一格的字后面；已经是最后一格就不动。
fn next_cell(source: &str, caret: usize, end: usize) -> Option<Rewrite> {
    let mut line = line_start(source, caret);
    while line <= end {
        let found = cells(source, line)
            .into_iter()
            .find(|cell| cell.start > caret);
        if let Some(cell) = found {
            return Some(caret_in(source, cell));
        }
        line = line_end(source, line) + 1;
    }
    None
}

fn previous_cell(source: &str, caret: usize) -> Option<Rewrite> {
    let mut line = line_start(source, caret);
    loop {
        let row = cells(source, line);
        if let Some(cell) = row.into_iter().rev().find(|cell| cell.end < caret) {
            return Some(caret_in(source, cell));
        }
        line = line_start(source, line.checked_sub(1)?);
        if !source[line..line_end(source, line)].contains('|') {
            return None;
        }
    }
}

fn caret_in(source: &str, cell: Range<usize>) -> Rewrite {
    let text = &source[cell.clone()];
    let at = match text.trim().is_empty() {
        true => cell.start + usize::from(text.starts_with(' ')),
        false => cell.start + text.trim_end().len(),
    };
    Rewrite {
        range: at..at,
        text: String::new(),
        select: at..at,
    }
}

/// 从 `start` 起的这一行里各格占的范围，两边的空格也算。表头下面那一行 `|---|` 没有格。
fn cells(source: &str, start: usize) -> Vec<Range<usize>> {
    let end = line_end(source, start);
    let start = start + Prefix::of(&source[start..end]).quote;
    let line = &source[start..end];
    if line.contains('-') && line.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')) {
        return Vec::new();
    }
    let mut cells = Vec::new();
    let mut from = 0;
    for (at, _) in line.match_indices('|') {
        let escaped = line[..at].bytes().rev().take_while(|byte| *byte == b'\\');
        if escaped.count() % 2 == 1 {
            continue;
        }
        // 行首的那一道前面不是格。
        if !line[..at].trim().is_empty() {
            cells.push(start + from..start + at);
        }
        from = at + 1;
    }
    if !line[from..].trim().is_empty() {
        cells.push(start + from..end);
    }
    cells
}

/// 行首的空白。
fn leading(line: &str) -> &str {
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

fn columns(blank: &str) -> usize {
    blank.chars().fold(0, |columns, c| match c {
        '\t' => columns + TAB_COLUMNS - columns % TAB_COLUMNS,
        _ => columns + 1,
    })
}

#[cfg(test)]
#[path = "editor_tab_tests.rs"]
mod tests;
