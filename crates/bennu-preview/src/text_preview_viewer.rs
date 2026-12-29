//! 文本查看器里和界面框架无关的部分：选区拼字、双击选词（Tondo 的查看器用），和把键盘交回预览内容。

use crate::task::Task;
use crate::text_document::{TextPosition, TextPreviewDocument, TextRow};

/// 把键盘交给预览内容：文本原文模式是查看器，Markdown 渲染模式和音频/视频是包住内容的
/// 键盘壳。独立预览窗口打开时、关掉搜索条或跳行之后用。
pub fn focus_preview_keyboard<T: Send + 'static>() -> Task<T> {
    Task::request(crate::task::PreviewRequest::FocusContentKeyboard)
}

fn prev_boundary(text: &str, column: usize) -> usize {
    let column = text.floor_char_boundary(column);
    text[..column]
        .chars()
        .next_back()
        .map(|c| column - c.len_utf8())
        .unwrap_or(0)
}

fn next_boundary(text: &str, column: usize) -> usize {
    text[column.min(text.len())..]
        .chars()
        .next()
        .map(|c| column + c.len_utf8())
        .unwrap_or(text.len())
}

/// 双击选词：与点击处同类（词/空白/标点）字符的连续段。
pub(crate) fn word_range(text: &str, column: usize) -> (usize, usize) {
    if text.is_empty() {
        return (0, 0);
    }
    let mut start = text.floor_char_boundary(column);
    let class_at = |index: usize| {
        text[index..]
            .chars()
            .next()
            .map(|c| {
                if c.is_alphanumeric() || c == '_' {
                    1u8
                } else if c.is_whitespace() {
                    2
                } else {
                    3
                }
            })
            .unwrap_or(0)
    };
    // 点击落在两类字符的边界上时以右侧字符为准（双击标点选标点、
    // 双击词首选词）；同类内部则沿用左侧字符类。
    let class = if start > 0 && class_at(start) != class_at(prev_boundary(text, start)) {
        class_at(start)
    } else if start > 0 {
        class_at(prev_boundary(text, start))
    } else {
        class_at(0)
    };
    let mut end = start;
    while start > 0 && class_at(prev_boundary(text, start)) == class {
        start = prev_boundary(text, start);
    }
    while end < text.len() && class_at(end) == class {
        end = next_boundary(text, end);
    }
    (start, end)
}

/// 选区全在窗口里时直接拼出文字：同一原始行的各段直接相连，原始行之间补 `\n`。
/// 有一端在窗口外时 None（交给引擎后台读）。
pub(crate) fn selection_text(
    document: &TextPreviewDocument,
    anchor: TextPosition,
    cursor: TextPosition,
) -> Option<String> {
    let (start, end) = ordered(anchor, cursor);
    let rows = document.rows();
    let first = document.row_index(start.row).ok()?;
    let last = match document.row_index(end.row) {
        Ok(index) => index,
        // 选到文件尾：窗口到达文件尾时就是最后一行之后。
        Err(index) if end.row == document.len() && document.at_end() => index,
        Err(_) => return None,
    };
    let mut out = String::new();
    let last = last.min(rows.len().saturating_sub(1));
    for (index, row) in rows.iter().enumerate().take(last + 1).skip(first) {
        if row.start == end.row && end.column == 0 && index != first {
            if row.is_line_start() {
                out.push('\n');
            }
            break;
        }
        if index != first && row.is_line_start() {
            out.push('\n');
        }
        let low = if index == first {
            row.text.floor_char_boundary(start.column)
        } else {
            0
        };
        let high = if row.start == end.row {
            row.text.floor_char_boundary(end.column)
        } else {
            row.text.len()
        };
        if low < high {
            out.push_str(&row.text[low..high]);
        }
        if row.start == end.row {
            break;
        }
    }
    Some(out)
}

pub(crate) fn ordered(a: TextPosition, b: TextPosition) -> (TextPosition, TextPosition) {
    if a <= b {
        (a, b)
    } else {
        (b, a)
    }
}

/// `[start, end)` 落在这一显示行里的行内字节范围；不沾这一行时 None。
pub(crate) fn columns_in_row(
    row: &TextRow,
    start: TextPosition,
    end: TextPosition,
) -> Option<(usize, usize)> {
    if row.start < start.row && row.end <= start.row
        || row.start > end.row
        || row.start == end.row && end.column == 0 && start.row != end.row
    {
        return None;
    }
    let from = if start.row == row.start {
        start.column
    } else {
        0
    };
    let to = if end.row == row.start {
        end.column
    } else {
        row.text.len()
    };
    Some((from, to))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text_document::{document_from_bytes, TextJump};

    fn lines(count: usize) -> Vec<u8> {
        (0..count)
            .map(|index| format!("line {index}\n"))
            .collect::<String>()
            .into_bytes()
    }

    #[test]
    fn selection_text_joins_segments_without_breaks_and_lines_with_newlines() {
        let long = "x".repeat(25_000);
        let text = format!("first\n{long}\nlast\n");
        let document = document_from_bytes(text.into_bytes(), TextJump::Start);
        let rows = document.rows();
        assert!(rows.len() >= 5);
        let from = TextPosition {
            row: rows[0].start,
            column: 2,
        };
        let to = TextPosition {
            row: document.len(),
            column: 0,
        };
        assert_eq!(
            selection_text(&document, from, to).as_deref(),
            Some(format!("rst\n{long}\nlast").as_str())
        );
        // 反向选择结果相同。
        assert_eq!(
            selection_text(&document, to, from),
            selection_text(&document, from, to)
        );
    }

    #[test]
    fn selections_reaching_outside_the_window_are_left_to_the_engine() {
        let document = document_from_bytes(lines(200_000), TextJump::Start);
        let from = TextPosition { row: 0, column: 0 };
        let to = TextPosition {
            row: document.len(),
            column: 0,
        };
        assert_eq!(selection_text(&document, from, to), None);
    }

    #[test]
    fn word_range_covers_same_class_run() {
        assert_eq!(word_range("hello world", 2), (0, 5));
        assert_eq!(word_range("hello world", 5), (5, 6));
        assert_eq!(word_range("a.b", 1), (1, 2));
    }
}
