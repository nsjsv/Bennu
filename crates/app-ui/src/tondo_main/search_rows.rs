//! 搜索结果里的一项：名字里搜到的字加粗；搜得到正文时名字下面一行灰的摘要，搜到的词深一些、加粗，从第一处匹配
//! 往前只留几个字，窄的名字列里也看得见搜到了什么。会有摘要的搜索每行都是两行高（一开始就定，结果陆续到时行不跳），
//! 只搜名字的还是一行。

use std::ops::Range;

use file_core::DirectoryEntry;
use file_search::{SearchMatchMode, SearchTextScope};
use tondo::FontWeight;
use tondo_ui::{column, rich_text, span, Align, Element, Span, TextSize, Tone};

use super::files::{renamable, sized_name};
use super::MainShell;
use crate::model::{BrowserLocation, SearchHitDetail};

/// 会有摘要的搜索结果一行多高（逻辑像素，密度 1）：名字一行、摘要一行。
const TWO_LINE_HEIGHT: f32 = 52.0;
/// 摘要从第一处匹配往前留几个字。
const SNIPPET_LEAD: usize = 12;
/// 选中的行里摘要淡一些。
const SELECTED_SNIPPET_OPACITY: f32 = 0.75;

/// 详细列表一行多高（逻辑像素，密度 1）：会有摘要的搜索结果两行高，别的照 `one_line`。
pub(super) fn row_height(location: &BrowserLocation, one_line: f32) -> f32 {
    match location.search().is_some_and(|search| {
        search.filters.text_scope == SearchTextScope::NameAndContent
            && search.filters.match_mode != SearchMatchMode::Regex
    }) {
        true => TWO_LINE_HEIGHT,
        false => one_line,
    }
}

/// 名字那一格图标后面的：不在搜索结果里、什么都没搜到的照常是名字；搜到了标出搜到的字，有摘要的
/// 下面多一行。
pub(super) fn name_lines(
    shell: &MainShell,
    detail: Option<&SearchHitDetail>,
    entry: &DirectoryEntry,
    tone: Tone,
    selected: bool,
) -> Element<MainShell> {
    let Some(detail) = detail else {
        return sized_name(shell, entry, tone, TextSize::Body);
    };
    let label = entry.name().to_string_lossy();
    let title = rich_text(marked(&label, &detail.name_highlights)).tone(tone);
    let title = renamable(shell, entry, Align::Start, title);
    let Some(snippet) = &detail.snippet else {
        return title;
    };
    let (tone, opacity) = match selected {
        true => (Tone::OnAccentSoft, SELECTED_SNIPPET_OPACITY),
        false => (Tone::Muted, 1.0),
    };
    let (shown, highlights) = led(snippet, &detail.snippet_highlights);
    let snippet = rich_text(snippet_spans(&shown, &highlights, tone))
        .size(TextSize::Caption)
        .tone(tone)
        .opacity(opacity);
    column![title, snippet].gap(2.0).into()
}

/// 搜到的那几段加粗，别的照整行的样子。
fn marked(text: &str, highlights: &[Range<usize>]) -> Vec<Span> {
    pieces(text, highlights)
        .map(|(piece, hit)| match hit {
            true => span(piece).weight(FontWeight::Semibold),
            false => span(piece),
        })
        .collect()
}

/// 摘要：搜到的词用深一档的颜色加粗，别的照整行的灰。
fn snippet_spans(text: &str, highlights: &[Range<usize>], tone: Tone) -> Vec<Span> {
    let strong = match tone {
        Tone::Muted => Tone::Text,
        other => other,
    };
    pieces(text, highlights)
        .map(|(piece, hit)| match hit {
            true => span(piece).tone(strong).weight(FontWeight::Semibold),
            false => span(piece),
        })
        .collect()
}

/// `text` 按搜到的几段（字节，从前往后、不重叠）切开：每块和它是不是搜到的。
fn pieces<'t>(
    text: &'t str,
    highlights: &'t [Range<usize>],
) -> impl Iterator<Item = (&'t str, bool)> + 't {
    let mut at = 0;
    let mut hits = highlights.iter().peekable();
    std::iter::from_fn(move || {
        if at == text.len() {
            return None;
        }
        let (end, hit) = match hits.next_if(|range| range.start == at) {
            Some(range) => (range.end, true),
            None => (hits.peek().map_or(text.len(), |range| range.start), false),
        };
        let piece = &text[at..end];
        at = end;
        Some((piece, hit))
    })
    .filter(|(piece, _)| !piece.is_empty())
}

/// 摘要从第一处匹配往前只留 [`SNIPPET_LEAD`] 个字，前面去掉的换成省略号；搜到的几段跟着挪。
fn led(snippet: &str, highlights: &[Range<usize>]) -> (String, Vec<Range<usize>>) {
    let first = highlights.first().map_or(0, |range| range.start);
    let start = snippet[..first]
        .char_indices()
        .rev()
        .nth(SNIPPET_LEAD - 1)
        .map_or(0, |(at, _)| at);
    if start == 0 {
        return (snippet.to_owned(), highlights.to_vec());
    }
    let shown = format!("…{}", &snippet[start..]);
    let shift = |at: usize| at - start + '…'.len_utf8();
    let highlights = highlights
        .iter()
        .map(|range| shift(range.start)..shift(range.end))
        .collect();
    (shown, highlights)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_snippet_keeps_a_few_characters_before_the_first_match() {
        let snippet = "零一二三四五六七八九十甲乙丙丁戊己庚辛壬癸 搜到 后面";
        let hit = snippet.find("搜到").expect("有");
        let found = hit..hit + "搜到".len();
        let (shown, highlights) = led(snippet, std::slice::from_ref(&found));
        assert!(shown.starts_with('…'));
        assert_eq!(&shown[highlights[0].clone()], "搜到");
        let before = shown[..highlights[0].start].chars().count();
        assert_eq!(before, SNIPPET_LEAD + 1, "省略号加 {SNIPPET_LEAD} 个字");
        let short = "开头就搜到";
        let hit = short.find("搜到").expect("有");
        let found = hit..hit + "搜到".len();
        assert_eq!(
            led(short, std::slice::from_ref(&found)).0,
            short,
            "前面不长的不动"
        );
    }

    #[test]
    fn pieces_alternate_between_plain_and_found_text() {
        let text = "abcXYdefXY";
        let pieces: Vec<_> = pieces(text, &[3..5, 8..10]).collect();
        assert_eq!(
            pieces,
            [("abc", false), ("XY", true), ("def", false), ("XY", true)]
        );
    }
}
