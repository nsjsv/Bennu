//! 搜到的一批换成标签的普通条目，加上条目装不下的详情。本地扫描一批能有几千个：在后台换好再交给界面，界面只管接上。

use std::ops::Range;
use std::path::PathBuf;

use file_core::DirectoryEntry;
use file_search::text_highlight::{content_match_ranges, name_match_ranges};
use file_search::text_matching::SearchTerms;
use file_search::{MatchSource, SearchHit, SearchMatchMode, SearchQuery};

/// 一条结果里条目装不下的信息：正文摘要、命中来源，以及名字和摘要里要高亮的位置
/// （字节区间，按显示的文字算）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SearchHitDetail {
    pub(crate) snippet: Option<String>,
    pub(crate) match_source: MatchSource,
    pub(crate) name_highlights: Vec<Range<usize>>,
    pub(crate) snippet_highlights: Vec<Range<usize>>,
}

/// 名字高亮与匹配同一规则：正则模式按正则命中的位置，否则按规范化后的子串。
pub(crate) struct SearchHighlighter {
    terms: SearchTerms,
    name_regex: Option<regex::Regex>,
}

impl SearchHighlighter {
    pub(crate) fn for_query(query: &SearchQuery) -> Self {
        let name_regex = match query.match_mode {
            SearchMatchMode::Regex => Some(
                query
                    .match_mode
                    .name_regex(&query.terms)
                    .expect("写错的正则发不出查询"),
            ),
            SearchMatchMode::Plain => None,
        };
        Self {
            terms: SearchTerms::parse(&query.terms),
            name_regex,
        }
    }

    pub(super) fn name_ranges(&self, display_name: &str) -> Vec<Range<usize>> {
        match &self.name_regex {
            Some(regex) => regex
                .find_iter(display_name)
                .filter(|found| !found.is_empty())
                .map(|found| found.range())
                .collect(),
            None => name_match_ranges(display_name, &self.terms),
        }
    }

    fn detail(&self, hit: SearchHit, display_name: &str) -> SearchHitDetail {
        let snippet = hit.snippet.filter(|snippet| !snippet.is_empty());
        let snippet_highlights = snippet
            .as_deref()
            .map(|snippet| content_match_ranges(snippet, &self.terms))
            .unwrap_or_default();
        SearchHitDetail {
            snippet,
            match_source: hit.match_source,
            name_highlights: self.name_ranges(display_name),
            snippet_highlights,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct FoundEntries {
    pub(in crate::model) entries: Vec<DirectoryEntry>,
    pub(in crate::model) details: Vec<(PathBuf, SearchHitDetail)>,
}

impl FoundEntries {
    pub(crate) fn new(hits: Vec<SearchHit>, highlighter: &SearchHighlighter) -> Self {
        let entries: Vec<_> = hits.iter().map(SearchHit::directory_entry).collect();
        let details = hits
            .into_iter()
            .zip(&entries)
            .map(|(hit, entry)| {
                let detail = highlighter.detail(hit, &entry.name().to_string_lossy());
                (entry.path().to_path_buf(), detail)
            })
            .collect();
        Self { entries, details }
    }
}
