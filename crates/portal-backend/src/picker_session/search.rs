//! 搜索（与主程序同一个索引服务、同一套目录遍历）：顶栏搜索框打字停下就从当前文件夹往下搜，结果是一个
//! 位置（进历史，后退回到原文件夹）；在结果里进文件夹、点侧栏 = 离开搜索。结果当普通条目显示：过滤规则、
//! 转换、预览、框选都照常。默认按相关度排，点列头才按列排。名字和文件内容一起找（与主程序默认同）：
//! 列表里名字中搜到的字加粗，内容命中的在名字下面多一行正文摘要，不然看不出它为什么在这儿。

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

use file_search::find_query::read_find_query;
use file_search::text_highlight::{content_match_ranges, name_match_ranges};
use file_search::text_matching::SearchTerms;
use file_search::{
    search_directory_fallback, SearchError, SearchExcludeRules, SearchFilters, SearchHit,
    SearchMatchMode, SearchOrder, SearchProviderFailure, SearchQuery, SearchScope, SearchTextScope,
};
use tokio_util::sync::CancellationToken;

use super::picker_location::SearchSpec;
use super::scan::DirectoryScanOutcome;
use super::{ListSort, PickerLocation, PickerSession, SessionEffect};

/// 一次最多列这么多：索引服务一次查询给的上限，多要它整个拒绝。选择窗不翻页，要找的东西多半在前面
/// （按相关度排）。
const SEARCH_RESULT_LIMIT: usize = file_search::model::MAX_QUERY_RESULTS;

/// 搜索框和搜索结果的状态。
#[derive(Debug, Default)]
pub(super) struct SearchBox {
    /// 搜索框里的字（还没停下的也在这）。
    input: String,
    /// 打字的代数：防抖回信对得上才搜。
    input_generation: u64,
    /// 搜索结果按哪列排；`None` = 相关度（没点过列头）。
    pub(super) sort: Option<ListSort>,
    /// 正在看的结果里每一条要标出来的字。
    matches: HashMap<PathBuf, SearchMatch>,
}

/// 一条搜索结果里要标出来的：名字里搜到的字、正文摘要和摘要里搜到的字（都是字节区间，按显示的
/// 文字算）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SearchMatch {
    pub(crate) name_highlights: Vec<Range<usize>>,
    pub(crate) snippet: Option<String>,
    pub(crate) snippet_highlights: Vec<Range<usize>>,
}

impl SearchMatch {
    fn of(hit: &SearchHit, name: &str, terms: &SearchTerms) -> Self {
        let snippet = hit.snippet.clone().filter(|snippet| !snippet.is_empty());
        Self {
            name_highlights: name_match_ranges(name, terms),
            snippet_highlights: snippet
                .as_deref()
                .map(|snippet| content_match_ranges(snippet, terms))
                .unwrap_or_default(),
            snippet,
        }
    }
}

impl SearchBox {
    fn next_generation(&mut self) -> u64 {
        self.input_generation = self.input_generation.wrapping_add(1);
        self.input_generation
    }
}

impl PickerSession {
    pub(crate) fn search_input(&self) -> &str {
        &self.search.input
    }

    /// 这个条目是搜索结果时要标出来的字。
    pub(crate) fn search_match(&self, path: &Path) -> Option<&SearchMatch> {
        self.search.matches.get(path)
    }

    /// 有没有哪条结果带正文摘要（那些行高一行）。
    pub(super) fn shows_search_snippets(&self) -> bool {
        self.search
            .matches
            .values()
            .any(|found| found.snippet.is_some())
    }

    /// 读好的列表换上来时，要标的字跟着换（目录、回收站的列表没有）。
    pub(super) fn replace_search_matches(&mut self, matches: HashMap<PathBuf, SearchMatch>) {
        self.search.matches = matches;
    }

    /// 搜索框打字：停下（防抖）再搜。
    pub(super) fn search_input_changed(&mut self, text: String) -> SessionEffect {
        self.search.input = text;
        SessionEffect::StabilizeSearchInput {
            generation: self.search.next_generation(),
        }
    }

    /// 防抖回信：期间又打了字的旧回信不算。
    pub(super) fn search_input_stabilized(&mut self, generation: u64) -> SessionEffect {
        if generation != self.search.input_generation {
            return SessionEffect::None;
        }
        self.run_search()
    }

    /// 回车：马上搜（排着的防抖回信作废）。
    pub(super) fn search_submitted(&mut self) -> SessionEffect {
        self.search.next_generation();
        self.run_search()
    }

    /// 清空（× 按钮、Esc）：回到搜的那个文件夹；侧栏点开的没有这个文件夹，回到点它之前在的地方。
    pub(super) fn search_cleared(&mut self) -> SessionEffect {
        self.search.input.clear();
        self.search.next_generation();
        match self.location.search() {
            Some(SearchSpec::Typed { root, .. }) => {
                let root = root.clone();
                self.begin_navigation(PickerLocation::Directory(root))
            }
            Some(SearchSpec::Tag(_) | SearchSpec::SmartFolder(_)) => self.navigate_back(),
            None => SessionEffect::None,
        }
    }

    /// 关键词空了就离开搜索；在搜索框的搜索里改关键词换掉这一条历史，别处新开一条（侧栏点开的
    /// 搜索后退还回得去）。
    fn run_search(&mut self) -> SessionEffect {
        let terms = self.search.input.trim().to_owned();
        if terms.is_empty() {
            return self.search_cleared();
        }
        // 回收站、侧栏的标签和智能文件夹不是文件夹，搜家目录。
        let root = self
            .breadcrumb_directory()
            .map_or_else(|| self.home_dir.clone(), Path::to_path_buf);
        let target = PickerLocation::Search(SearchSpec::Typed { root, terms });
        if target == self.location {
            return SessionEffect::None;
        }
        if matches!(self.location.search(), Some(SearchSpec::Typed { .. })) {
            self.history[self.history_position] = target.clone();
            return self.enter_location(target);
        }
        self.begin_navigation(target)
    }

    /// 进入一个位置时搜索框跟着它：进搜索框的搜索（含后退回来）显示它的关键词，进别处清空。
    pub(super) fn sync_search_with_location(&mut self) {
        self.search.sort = None;
        self.search.matches.clear();
        self.search.input = self
            .location
            .search()
            .and_then(SearchSpec::typed_terms)
            .unwrap_or_default()
            .to_owned();
    }

    /// 面包屑、地址编辑用的文件夹：搜索框的搜索是搜的那个文件夹。
    pub(crate) fn breadcrumb_directory(&self) -> Option<&Path> {
        self.target_directory()
            .or_else(|| self.location.base_directory())
    }
}

/// 搜：先问索引服务；它不在（没启动、连不上、还没建好索引）就自己遍历目录。整个索引里找的（侧栏的
/// 标签、智能文件夹）没有目录可遍历，与主程序同，直接说搜不了。
pub(crate) async fn search_entries(
    spec: SearchSpec,
    cancellation: CancellationToken,
) -> Result<DirectoryScanOutcome, String> {
    let Some(query) = search_query(spec)? else {
        return Ok(DirectoryScanOutcome::default());
    };
    let terms = SearchTerms::parse(&query.terms);
    let indexed = match file_search::default_socket_path() {
        Ok(socket) => {
            file_search::search_via_socket_with_cancellation(
                &socket,
                query.clone(),
                cancellation.clone(),
            )
            .await
        }
        Err(error) => Err(error),
    };
    let hits = match indexed {
        Ok(batch) => batch.hits,
        Err(error)
            if index_unavailable(&error) && matches!(query.scope, SearchScope::Directory(_)) =>
        {
            directory_walk(query, cancellation).await?
        }
        Err(error) => return Err(error.to_string()),
    };
    let mut entries = Vec::with_capacity(hits.len());
    let mut search_matches = HashMap::with_capacity(hits.len());
    for (rank, hit) in hits.iter().enumerate() {
        // 记下先后：点列头排过再点回来时按它回到相关度顺序。
        let entry = hit.directory_entry().with_discovery_index(rank);
        let found = SearchMatch::of(hit, &entry.name().to_string_lossy(), &terms);
        search_matches.insert(hit.path.clone(), found);
        entries.push(entry);
    }
    Ok(DirectoryScanOutcome {
        entries,
        search_matches,
    })
}

/// 要问的查询。智能文件夹按「现在」读它的写法（写法读不懂是错）；它只有缩小范围的筛选、没有要找的
/// 东西时（同主程序的空闲态）不查，没有结果。
fn search_query(spec: SearchSpec) -> Result<Option<SearchQuery>, String> {
    let (terms, text_scope, scope, filters) = match spec {
        SearchSpec::Typed { root, terms } => (
            terms,
            SearchTextScope::NameAndContent,
            SearchScope::Directory(root),
            SearchFilters::default(),
        ),
        SearchSpec::Tag(tag) => (
            String::new(),
            SearchTextScope::NameAndContent,
            SearchScope::Global,
            SearchFilters {
                required_tags: vec![tag],
                ..SearchFilters::default()
            },
        ),
        SearchSpec::SmartFolder(text) => {
            let found = read_find_query(&text)?;
            if !found.finds_something() {
                return Ok(None);
            }
            (
                found.terms,
                found.filters.text_scope,
                SearchScope::Global,
                found.search_filters,
            )
        }
    };
    Ok(Some(SearchQuery {
        query_id: 1,
        terms,
        text_scope,
        match_mode: SearchMatchMode::Plain,
        scope,
        recursive: true,
        filters,
        order: SearchOrder::Relevance,
        limit: SEARCH_RESULT_LIMIT,
        cursor: None,
    }))
}

/// 索引答不了（服务用不了、目录不在索引里：换目录遍历），还是这次搜索本身不成（关键词不对、被取消）。
fn index_unavailable(error: &SearchError) -> bool {
    match error {
        SearchError::Cancelled | SearchError::InvalidQuery(_) => false,
        SearchError::SearchFailed { failure, .. } => matches!(
            failure,
            SearchProviderFailure::Unavailable { .. }
                | SearchProviderFailure::SnapshotExpired
                | SearchProviderFailure::ScopeNotIndexed
        ),
        _ => true,
    }
}

async fn directory_walk(
    query: SearchQuery,
    cancellation: CancellationToken,
) -> Result<Vec<SearchHit>, String> {
    // 找够了自己停：用子令牌，不去动换位置用的那个。
    let walk = cancellation.child_token();
    tokio::task::spawn_blocking(move || {
        let home: PathBuf = file_core::app_dirs::home_dir();
        // 用户在主程序里排除的文件夹照样不进；设置读不了就不排除。
        let rules =
            file_search::load_search_path_preferences(&file_core::app_dirs::user_config_dir())
                .ok()
                .and_then(|preferences| {
                    SearchExcludeRules::for_directory_fallback(home, preferences).ok()
                })
                .unwrap_or_else(|| SearchExcludeRules::new(Vec::new()));
        let mut hits = Vec::new();
        search_directory_fallback(&query, &rules, &walk, |batch| {
            hits.extend(batch);
            if hits.len() >= SEARCH_RESULT_LIMIT {
                walk.cancel();
            }
        })
        .map(|_| hits.clone())
        .or_else(|error| match error {
            // 够数了自己停的：已经找到的照样交出去。
            SearchError::Cancelled if hits.len() >= SEARCH_RESULT_LIMIT => Ok(hits.clone()),
            error => Err(error.to_string()),
        })
        .map(|mut hits| {
            hits.truncate(SEARCH_RESULT_LIMIT);
            hits
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use file_search::{MatchSource, SearchFileKind};

    /// 侧栏的标签、智能文件夹在整个索引里找；智能文件夹的写法同主程序：词加筛选，只有缩小范围的
    /// 筛选时不查，写错的说出来。
    #[test]
    fn sidebar_searches_ask_the_whole_index() {
        let tag = file_search::TagFilter {
            name: "工作".to_owned(),
            color: None,
        };
        let query = search_query(SearchSpec::Tag(tag.clone())).unwrap().unwrap();
        assert_eq!(query.scope, SearchScope::Global);
        assert_eq!(query.terms, "");
        assert_eq!(query.filters.required_tags, [tag]);

        let query = search_query(SearchSpec::SmartFolder("会议 类型:文档".to_owned()))
            .unwrap()
            .unwrap();
        assert_eq!(query.scope, SearchScope::Global);
        assert_eq!(query.terms, "会议");
        assert!(!query.filters.entry_type_rules.is_empty());

        assert_eq!(
            search_query(SearchSpec::SmartFolder("类型:文档".to_owned())).unwrap(),
            None
        );
        assert!(search_query(SearchSpec::SmartFolder("时间:明年 会议".to_owned())).is_err());
    }

    /// 服务连不上、报不可用、或说这个目录不在索引里，都改去遍历目录；关键词不对、被取消不换。
    #[test]
    fn folders_the_index_cannot_answer_are_walked_instead() {
        let failed = |failure| SearchError::SearchFailed {
            query_id: 1,
            failure,
        };
        let unavailable = SearchProviderFailure::Unavailable {
            message: "index is starting".to_owned(),
        };
        let invalid = SearchProviderFailure::InvalidQuery {
            message: "bad".to_owned(),
        };
        let not_indexed = SearchProviderFailure::ScopeNotIndexed;
        assert!(index_unavailable(&failed(not_indexed)));
        assert!(index_unavailable(&failed(unavailable)));
        assert!(!index_unavailable(&failed(invalid)));
        assert!(!index_unavailable(&SearchError::Cancelled));
    }

    /// 名字里、摘要里搜到的字都标出来（与主程序同一套规则）；空摘要当没有。
    #[test]
    #[allow(clippy::single_range_in_vec_init)]
    fn a_hit_marks_the_words_found_in_its_name_and_snippet() {
        let hit = |snippet: &str| SearchHit {
            path: PathBuf::from("/docs/Invoice 2026.pdf"),
            display_name: "Invoice 2026.pdf".to_owned(),
            kind: SearchFileKind::File,
            size: 1,
            modified_ms: None,
            accessed_ms: None,
            created_ms: None,
            rank: 1.0,
            snippet: Some(snippet.to_owned()),
            match_source: MatchSource::Content,
            tags: Vec::new(),
        };
        let terms = SearchTerms::parse("invoice");

        let found = SearchMatch::of(
            &hit("pay the invoice by Friday"),
            "Invoice 2026.pdf",
            &terms,
        );
        assert_eq!(found.name_highlights, [0..7]);
        assert_eq!(found.snippet.as_deref(), Some("pay the invoice by Friday"));
        assert_eq!(found.snippet_highlights, [8..15]);

        let found = SearchMatch::of(&hit(""), "Invoice 2026.pdf", &terms);
        assert_eq!(found.snippet, None);
        assert!(found.snippet_highlights.is_empty());
    }

    /// 没有索引服务时自己遍历：子文件夹里的也找得到，名字不对的不算。
    #[tokio::test]
    async fn the_directory_walk_finds_matching_names_below_the_root() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("deep")).unwrap();
        std::fs::write(root.path().join("deep").join("report-2026.txt"), b"x").unwrap();
        std::fs::write(root.path().join("notes.txt"), b"x").unwrap();
        let query = SearchQuery {
            query_id: 1,
            terms: "report".to_owned(),
            text_scope: SearchTextScope::NameOnly,
            match_mode: SearchMatchMode::Plain,
            scope: SearchScope::Directory(root.path().to_path_buf()),
            recursive: true,
            filters: SearchFilters::default(),
            order: SearchOrder::Relevance,
            limit: SEARCH_RESULT_LIMIT,
            cursor: None,
        };
        let hits = directory_walk(query, CancellationToken::new())
            .await
            .unwrap();
        let names: Vec<_> = hits.iter().map(|hit| hit.display_name.clone()).collect();
        assert_eq!(names, ["report-2026.txt"]);
    }
}
