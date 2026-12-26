//! 搜到的字在原文里的位置，给界面高亮用。与匹配同一套规则：名字按规范化后的子串，
//! 正文按词序列（见 `text_matching`），所以高亮的正是让这条结果命中的那几个字。

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

use crate::model::{MatchSource, SearchMatchMode, SearchQuery};
use crate::similar_names::SimilarNames;
use crate::text_matching::{content_tokens, normalize_search_text, pinyin_runs, SearchTerms};

/// 一次搜索的结果里要标出来的字：怎么对上的就怎么标。
pub struct SearchHighlighter {
    terms: SearchTerms,
    name_regex: Option<regex::Regex>,
    similar_names: Option<SimilarNames>,
}

impl SearchHighlighter {
    pub fn for_query(query: &SearchQuery) -> Self {
        let terms = SearchTerms::parse(&query.terms);
        let (name_regex, similar_names) = match query.match_mode {
            SearchMatchMode::Plain => (None, None),
            SearchMatchMode::PlainOrSimilar => (None, SimilarNames::new(&terms)),
            SearchMatchMode::Regex => {
                let regex = query.match_mode.name_regex(&query.terms);
                (Some(regex.expect("写错的正则发不出查询")), None)
            }
        };
        Self {
            terms,
            name_regex,
            similar_names,
        }
    }

    pub fn name_ranges(&mut self, display_name: &str, source: MatchSource) -> Vec<Range<usize>> {
        match (source, &mut self.similar_names, &self.name_regex) {
            (MatchSource::SimilarName, Some(similar), _) => similar.matched_ranges(display_name),
            (_, _, Some(regex)) => regex
                .find_iter(display_name)
                .filter(|found| !found.is_empty())
                .map(|found| found.range())
                .collect(),
            (_, _, None) => name_match_ranges(display_name, &self.terms),
        }
    }

    pub fn snippet_ranges(&self, snippet: &str) -> Vec<Range<usize>> {
        content_match_ranges(snippet, &self.terms)
    }
}

/// 名字里每个词出现的位置（原文字节区间，已排序并合并重叠）；字面上没有的词标出读成它的那几个汉字。
pub fn name_match_ranges(text: &str, terms: &SearchTerms) -> Vec<Range<usize>> {
    // 逐个字素规范化，记下规范化后每个字来自原文的哪个字素：规范化会改变长度
    // （「ß」变「ss」、全角变半角），只能这样把规范化文本里的位置换回原文。
    let mut normalized = String::new();
    let mut sources = Vec::new();
    for (start, grapheme) in text.grapheme_indices(true) {
        let piece = normalize_search_text(grapheme);
        sources.extend(std::iter::repeat_n(
            start..start + grapheme.len(),
            piece.chars().count(),
        ));
        normalized.push_str(&piece);
    }
    let char_index_of = |byte: usize| normalized[..byte].chars().count();
    let mut ranges = Vec::new();
    for term in terms.iter() {
        if !normalized.contains(term) {
            ranges.extend(pinyin_runs(&normalized, term).filter_map(|run| {
                let first = sources.get(char_index_of(run.start))?;
                let last = sources.get(char_index_of(run.start + run.length) - 1)?;
                Some(first.start..last.end)
            }));
            continue;
        }
        let term_chars = term.chars().count();
        // 重叠的出现也要找全（「ababa」里的两个「aba」），每次从上一次的下一个字起找。
        let mut from = 0;
        while let Some(found) = normalized[from..].find(term) {
            let byte = from + found;
            let first = char_index_of(byte);
            if let (Some(first), Some(last)) =
                (sources.get(first), sources.get(first + term_chars - 1))
            {
                ranges.push(first.start..last.end);
            }
            from = byte + normalized[byte..].chars().next().map_or(1, char::len_utf8);
        }
    }
    merge(ranges)
}

/// 正文里每个词按词序列命中的位置（原文字节区间，已排序并合并重叠）。
pub fn content_match_ranges(text: &str, terms: &SearchTerms) -> Vec<Range<usize>> {
    let tokens = content_tokens(text);
    let byte_of_char = |char_index: usize| {
        text.char_indices()
            .nth(char_index)
            .map_or(text.len(), |(byte, _)| byte)
    };
    let mut ranges = Vec::new();
    for term in terms.iter() {
        let wanted = content_tokens(term)
            .into_iter()
            .map(|token| token.text)
            .collect::<Vec<_>>();
        if wanted.is_empty() {
            continue;
        }
        for window in tokens.windows(wanted.len()) {
            if window
                .iter()
                .zip(&wanted)
                .all(|(token, wanted)| token.text == *wanted)
            {
                ranges.push(
                    byte_of_char(window[0].char_start)
                        ..byte_of_char(window[window.len() - 1].char_end),
                );
            }
        }
    }
    merge(ranges)
}

fn merge(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.sort_unstable_by_key(|range| (range.start, range.end));
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for range in ranges {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    merged
}

#[cfg(test)]
#[path = "text_highlight_tests.rs"]
mod tests;
