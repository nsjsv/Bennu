//! 搜到的一批换成标签的普通条目，加上条目装不下的详情。本地扫描一批能有几千个：在后台换好再交给界面，界面只管接上。

use std::ops::Range;
use std::path::PathBuf;

use file_core::DirectoryEntry;
use file_search::text_highlight::SearchHighlighter;
use file_search::{MatchSource, SearchHit};

/// 一条结果里条目装不下的信息：正文摘要、命中来源，以及名字和摘要里要高亮的位置
/// （字节区间，按显示的文字算）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SearchHitDetail {
    pub(crate) snippet: Option<String>,
    pub(crate) match_source: MatchSource,
    pub(crate) name_highlights: Vec<Range<usize>>,
    pub(crate) snippet_highlights: Vec<Range<usize>>,
}

impl SearchHitDetail {
    fn new(hit: SearchHit, display_name: &str, highlighter: &mut SearchHighlighter) -> Self {
        let snippet = hit.snippet.filter(|snippet| !snippet.is_empty());
        Self {
            snippet_highlights: snippet
                .as_deref()
                .map(|snippet| highlighter.snippet_ranges(snippet))
                .unwrap_or_default(),
            snippet,
            match_source: hit.match_source,
            name_highlights: highlighter.name_ranges(display_name, hit.match_source),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct FoundEntries {
    pub(in crate::model) entries: Vec<DirectoryEntry>,
    pub(in crate::model) details: Vec<(PathBuf, SearchHitDetail)>,
}

impl FoundEntries {
    pub(crate) fn new(hits: Vec<SearchHit>, highlighter: &mut SearchHighlighter) -> Self {
        let entries: Vec<_> = hits.iter().map(SearchHit::directory_entry).collect();
        let details = hits
            .into_iter()
            .zip(&entries)
            .map(|(hit, entry)| {
                let name = entry.name().to_string_lossy();
                let detail = SearchHitDetail::new(hit, &name, highlighter);
                (entry.path().to_path_buf(), detail)
            })
            .collect();
        Self { entries, details }
    }
}
