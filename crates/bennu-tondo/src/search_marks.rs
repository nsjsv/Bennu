//! 搜索结果里怎么标出搜到的：名字里搜到的字加粗；正文摘要里搜到的词深一档、加粗，从第一处匹配往前只留几个字，
//! 窄的名字列里也看得见搜到了什么。主窗口和文件选择门户同一套。

use std::ops::Range;

use tondo::FontWeight;
use tondo_ui::{span, Span, Tone};

/// 摘要从第一处匹配往前留几个字。
pub const SNIPPET_LEAD: usize = 12;

/// 搜到的那几段（字节，从前往后、不重叠）加粗，别的照整行的样子。
pub fn marked(text: &str, highlights: &[Range<usize>]) -> Vec<Span> {
    pieces(text, highlights)
        .map(|(piece, hit)| match hit {
            true => span(piece).weight(FontWeight::Semibold),
            false => span(piece),
        })
        .collect()
}

/// 摘要：搜到的词用深一档的颜色加粗，别的照整行的 `tone`。
pub fn snippet_spans(text: &str, highlights: &[Range<usize>], tone: Tone) -> Vec<Span> {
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

/// `text` 按搜到的几段切开：每块和它是不是搜到的。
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
pub fn led(snippet: &str, highlights: &[Range<usize>]) -> (String, Vec<Range<usize>>) {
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
