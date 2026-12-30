//! 编辑器里几个键在原文上做什么（只看原文，好单独测）：回车分段、接着列表和引用往下写，空的一项回车结束列表；
//! Ctrl+B、Ctrl+I 加上、去掉粗体、斜体的符号。

use std::ops::Range;

use super::collect::{line_end, line_start};

/// 一次改动：原文 `range` 换成 `text`，改完选中 `select`（两头相等是光标）。
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Rewrite {
    pub(super) range: Range<usize>,
    pub(super) text: String,
    pub(super) select: Range<usize>,
}

impl Rewrite {
    /// 在 `range` 放上 `text`，光标落在它后面。
    fn put(range: Range<usize>, text: String) -> Self {
        let caret = range.start + text.len();
        Self {
            range,
            text,
            select: caret..caret,
        }
    }
}

/// 光标所在的那一块是什么：回车按它分。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Within {
    /// 代码块、HTML：就是换行。
    Code,
    /// 表格：另起一行。
    Table,
    /// 段落、标题、列表、引用、单独显示的行。
    Text,
}

/// 回车：光标在 `caret`，所在那一块到原文 `end` 为止（光标那一行后面还有这一块的行，就是在一段中间分开）。
pub(super) fn enter(source: &str, caret: usize, within: Within, end: usize) -> Rewrite {
    let start = line_start(source, caret);
    let line = &source[start..line_end(source, caret)];
    match within {
        Within::Code => return Rewrite::put(caret..caret, "\n".into()),
        Within::Table => return Rewrite::put(caret..caret, "\n| ".into()),
        Within::Text => {}
    }
    let prefix = Prefix::of(line);
    // 光标在符号里（`- ` 前面）：当它在符号后面，前面空出一项。
    let caret = caret.max(start + prefix.len);
    let empty = line[prefix.len..].trim().is_empty();
    let quote = &line[..prefix.quote];
    match (&prefix.list, prefix.quote) {
        // 空的一项：去掉列表的符号，结束列表（外面的引用还在）。
        (Some(_), _) if empty => {
            Rewrite::put(start + prefix.quote..start + prefix.len, String::new())
        }
        (Some(list), _) => {
            let next = format!("\n{quote}{}{}", &line[list.indent.clone()], list.next());
            Rewrite::put(caret..caret, next)
        }
        (None, 1..) if empty => Rewrite::put(start..start + prefix.quote, String::new()),
        _ => {
            // 光标后面还是这一段的行：那个换行换成两个，后半截成了下一段（它自己的引用符号还在）。
            let line_break = source[caret..].starts_with('\n') && caret < end;
            match line_break {
                true => Rewrite::put(caret..caret + 1, "\n\n".into()),
                false => Rewrite::put(caret..caret, format!("\n\n{quote}")),
            }
        }
    }
}

/// 一行里列表项的符号（引用符号后面的缩进、`-`、`1.`、待办框，连着后面的空格）占的范围；不是列表项是 `None`。
pub(super) fn list_marker(line: &str) -> Option<Range<usize>> {
    let prefix = Prefix::of(line);
    prefix.list.map(|list| list.indent.start..prefix.len)
}

/// 一行开头的符号：引用的 `>`（连着后面的空格），列表项的缩进、符号、待办框。
pub(super) struct Prefix {
    pub(super) quote: usize,
    pub(super) list: Option<List>,
    /// 符号一共多长（字节）。
    len: usize,
}

pub(super) struct List {
    /// 引用符号后面的缩进（行里的范围）。
    pub(super) indent: Range<usize>,
    pub(super) marker: Marker,
    task: bool,
}

pub(super) enum Marker {
    Bullet(char),
    Ordered { number: u64, delimiter: char },
}

impl List {
    /// 下一项的符号：圆点照旧，序号加一，待办框空着。
    fn next(&self) -> String {
        let marker = match self.marker {
            Marker::Bullet(bullet) => format!("{bullet} "),
            Marker::Ordered { number, delimiter } => format!("{}{delimiter} ", number + 1),
        };
        match self.task {
            true => format!("{marker}[ ] "),
            false => marker,
        }
    }
}

impl Prefix {
    pub(super) fn of(line: &str) -> Self {
        let mut quote = 0;
        loop {
            let rest = &line[quote..];
            let spaces = rest.len() - rest.trim_start_matches(' ').len();
            if spaces > 3 || !rest[spaces..].starts_with('>') {
                break;
            }
            quote += spaces + 1;
            if line[quote..].starts_with(' ') {
                quote += 1;
            }
        }
        let rest = &line[quote..];
        let indent = rest.len() - rest.trim_start_matches([' ', '\t']).len();
        let body = &rest[indent..];
        let Some((marker, marker_len)) = marker(body) else {
            return Self {
                quote,
                list: None,
                len: quote,
            };
        };
        let mut len = quote + indent + marker_len;
        let after = &line[len..];
        let task = ["[ ]", "[x]", "[X]"].iter().any(|task| {
            after.starts_with(task) && after[3..].chars().next().is_none_or(|c| c == ' ')
        });
        if task {
            len += after[3..].starts_with(' ') as usize + 3;
        }
        Self {
            quote,
            list: Some(List {
                indent: quote..quote + indent,
                marker,
                task,
            }),
            len,
        }
    }
}

/// 列表项的符号和它连着后面一个空格一共多长：`-`、`*`、`+`，或者一到九位数字跟着 `.`、`)`；后面得是空格或行尾。
pub(super) fn marker(body: &str) -> Option<(Marker, usize)> {
    let digits = body.len() - body.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let (marker, len) = match body.chars().next()? {
        bullet @ ('-' | '*' | '+') => (Marker::Bullet(bullet), 1),
        _ if (1..=9).contains(&digits) => {
            let delimiter = body[digits..]
                .chars()
                .next()
                .filter(|c| matches!(c, '.' | ')'))?;
            let number = body[..digits].parse().ok()?;
            (Marker::Ordered { number, delimiter }, digits + 1)
        }
        _ => return None,
    };
    match body[len..].chars().next() {
        None => Some((marker, len)),
        Some(' ') => Some((marker, len + 1)),
        Some(_) => None,
    }
}

/// Ctrl+B（`mark` 是 `**`）、Ctrl+I（`*`）：选中的两头加上符号；已经有了（紧挨着选中的外面，或选中的两头就是）就
/// 去掉。没选中在光标处插一对、光标放中间；光标正夹在空的一对中间就去掉这一对。
pub(super) fn toggle(source: &str, selection: Range<usize>, mark: &str) -> Rewrite {
    let size = mark.len();
    // 连着几个星号里有没有这一种：粗体要两个，斜体是单独一个或三个（粗斜体）。
    let has = |stars: usize| match size {
        2 => stars >= 2,
        _ => stars == 1 || stars >= 3,
    };
    let stars = |text: &str, from_end: bool| match from_end {
        true => text.bytes().rev().take_while(|byte| *byte == b'*').count(),
        false => text.bytes().take_while(|byte| *byte == b'*').count(),
    };
    let (start, end) = (selection.start, selection.end);
    let inner = &source[start..end];
    if has(stars(&source[..start], true)) && has(stars(&source[end..], false)) {
        return Rewrite {
            range: start - size..end + size,
            text: inner.to_owned(),
            select: start - size..end - size,
        };
    }
    if inner.len() >= 2 * size && has(stars(inner, false)) && has(stars(inner, true)) {
        return Rewrite {
            range: start..end,
            text: inner[size..inner.len() - size].to_owned(),
            select: start..end - 2 * size,
        };
    }
    Rewrite {
        range: start..end,
        text: format!("{mark}{inner}{mark}"),
        select: start + size..end + size,
    }
}

#[cfg(test)]
#[path = "editor_rules_tests.rs"]
mod tests;
