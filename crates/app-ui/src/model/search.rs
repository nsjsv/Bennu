use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

use file_search::text_highlight::{content_match_ranges, name_match_ranges};
use file_search::text_matching::SearchTerms;
use file_search::{
    MatchSource, SearchCursor, SearchHit, SearchMatchMode, SearchOrder, SearchQuery,
    SearchResultBatch, SearchTextScope,
};
use tokio_util::sync::CancellationToken;

pub(crate) use file_search::filter_presets::{
    same_tag_filter, SearchDateField, SearchDatePreset, SearchEntryTypePreset,
    SearchFilterPresetState, SearchSizePreset,
};
mod history;
pub(crate) use history::{InputHistory, SearchHistory};
mod filter_menu;
pub(crate) use filter_menu::{SearchFilterMenu, SearchFilterPick};
mod order;
mod scope;
pub(crate) use scope::{LastSearchScope, SearchDirectoryScope, SearchRootSnapshot};

pub(crate) const SEARCH_RESULT_WINDOW: usize = 100;
/// 结果总量硬上界：无论翻页多少页，最多保留这么多条，超限丢弃最旧页，
/// 保证长会话滚动加载不会让内存无限增长。
pub(crate) const SEARCH_RESULT_TOTAL_LIMIT: usize = 5000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct SearchWorkspaceSessionId(pub(crate) u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SearchInputStabilizationSubject {
    Terms,
    CustomExtensions,
    CustomSize,
}

/// 稳定化请求携带的原始输入：文本类 subject 用 `Text`，
/// 自定义大小两侧输入是同一概念的两个投影，合并为一个值。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SearchStabilizationInput {
    Text(String),
    SizeRange { min: String, max: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SearchInputStabilizationRequest {
    workspace_session_id: SearchWorkspaceSessionId,
    input_revision: u64,
    pub(crate) input: SearchStabilizationInput,
    pub(crate) subject: SearchInputStabilizationSubject,
}

impl SearchInputStabilizationRequest {
    /// 发出请求的那次搜索：输入停下时标签可能已不是活动的，按它找回。
    pub(crate) fn session_id(&self) -> SearchWorkspaceSessionId {
        self.workspace_session_id
    }
}

/// 搜索框和它下面那一列最近搜索：框拿着焦点、还空着时列出来，打了字就收起，不挡着结果；Esc、搜了一次以后先收起，
/// 清空了、焦点重新来过再出。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum SearchHistoryInteraction {
    #[default]
    Unfocused,
    Focused,
    Dismissed,
}

impl SearchHistoryInteraction {
    pub(crate) fn focus_changed(&mut self, focused: bool) {
        *self = if focused {
            Self::Focused
        } else {
            Self::Unfocused
        };
    }

    pub(crate) fn input_changed(&mut self, input: &str) {
        *self = match (*self, input.is_empty()) {
            (Self::Unfocused, _) => Self::Unfocused,
            (Self::Focused | Self::Dismissed, true) => Self::Focused,
            (Self::Focused | Self::Dismissed, false) => Self::Dismissed,
        };
    }

    pub(crate) fn popup_is_visible(&self, history: &SearchHistory) -> bool {
        *self == Self::Focused && !history.entries().is_empty()
    }

    pub(crate) fn dismiss_popup(&mut self) {
        if *self == Self::Focused {
            *self = Self::Dismissed;
        }
    }

    pub(crate) fn reset(&mut self) {
        *self = Self::Unfocused;
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum IndexedSearchOutcome {
    Batch(SearchResultBatch),
    Cancelled,
    TransportUnavailable(String),
    ProviderUnavailable(String),
    /// 目录范围不在索引里：服务没坏，这个目录要当场遍历。
    ScopeNotIndexed,
    InvalidQuery(String),
    Fatal(String),
    /// 服务里定格的排序结果已释放或服务重启过，这次搜索只能从头再来。
    SnapshotExpired,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DirectoryFallbackOutcome {
    Completed,
    Cancelled,
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SearchProvider {
    Indexed,
    DirectoryFallback,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SearchResultCompletion {
    Complete,
    MoreAvailable,
}

/// 一次查询的身份：哪个标签的哪次搜索（会话号）、第几次发起（代号）。异步回信凭它找回
/// 标签，标签关了、换了搜索或重新发起后旧回信自然对不上。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SearchRunId {
    pub(crate) session_id: SearchWorkspaceSessionId,
    pub(crate) generation: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct IndexedSearchRequest {
    pub(crate) run: SearchRunId,
    pub(crate) cursor: Option<SearchCursor>,
}

#[derive(Debug)]
pub(crate) struct SearchRunState {
    pub(crate) generation: u64,
    pub(crate) active_query: Option<SearchQuery>,
    pub(crate) provider: Option<SearchProvider>,
    pub(crate) next_cursor: Option<SearchCursor>,
    pub(crate) pending_indexed_request: Option<IndexedSearchRequest>,
    cancellation: Option<CancellationToken>,
}

/// 副本不持有在途请求：只有原件能取消它、收它的回信，副本被丢弃时也不会取消原件的查询。
impl Clone for SearchRunState {
    fn clone(&self) -> Self {
        Self {
            generation: self.generation,
            active_query: self.active_query.clone(),
            provider: self.provider,
            next_cursor: self.next_cursor,
            pending_indexed_request: None,
            cancellation: None,
        }
    }
}

impl SearchRunState {
    fn new() -> Self {
        Self {
            generation: 0,
            active_query: None,
            provider: None,
            next_cursor: None,
            pending_indexed_request: None,
            cancellation: None,
        }
    }

    fn cancel(&mut self) {
        if let Some(cancellation) = self.cancellation.take() {
            cancellation.cancel();
        }
    }
}

/// 这次搜索的进度与提示；结果本身是标签的条目（见 `search_results`）。
#[derive(Debug, Clone)]
pub(crate) struct SearchResultWindow {
    pub(crate) is_loading: bool,
    pub(crate) failure: Option<String>,
    pub(crate) completion: Option<SearchResultCompletion>,
    pub(crate) truncated: bool,
}

impl SearchResultWindow {
    fn new() -> Self {
        Self {
            is_loading: false,
            failure: None,
            completion: None,
            truncated: false,
        }
    }

    fn begin_loading(&mut self) {
        self.is_loading = true;
        self.failure = None;
        self.completion = None;
        self.truncated = false;
    }
}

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
struct SearchHighlighter {
    terms: SearchTerms,
    name_regex: Option<regex::Regex>,
}

impl SearchHighlighter {
    fn name_ranges(&self, display_name: &str) -> Vec<Range<usize>> {
        match &self.name_regex {
            Some(regex) => regex
                .find_iter(display_name)
                .filter(|found| !found.is_empty())
                .map(|found| found.range())
                .collect(),
            None => name_match_ranges(display_name, &self.terms),
        }
    }
}

/// 一页结果落到标签上的方式：第一页换掉全部，后续页接在后面。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SearchHitsPlacement {
    Replace,
    Append,
}

/// 后退/前进回到一次搜索所需的全部意图；回去时按它重搜。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SearchRecall {
    pub(crate) origin: PathBuf,
    pub(crate) scope: SearchDirectoryScope,
    pub(crate) last_location: Option<LastSearchScope>,
    pub(crate) input: String,
    pub(crate) filters: SearchFilterPresetState,
    pub(crate) order: SearchOrder,
}

#[derive(Debug, Clone)]
pub(crate) struct SearchWorkspaceState {
    session_id: SearchWorkspaceSessionId,
    input_revision: u64,
    custom_extensions_revision: u64,
    custom_size_revision: u64,
    pub(crate) root: SearchRootSnapshot,
    pub(crate) input: String,
    pub(crate) filters: SearchFilterPresetState,
    /// 点表头选的顺序，见 `order()`。
    chosen_order: Option<order::ChosenSearchOrder>,
    pub(crate) run: SearchRunState,
    pub(crate) window: SearchResultWindow,
    /// 标签上的结果是第几次查询的。新的一次发起时旧结果先留着，它的第一批到了整个换掉，一批都没有才清空：发起时就清的话，
    /// 打一个字列表就空一下，两次都搜到的也没有来处。
    results_generation: u64,
    /// 标签上的结果要的是名字和内容，内容索引用不上，只按名字找了。跟着结果换：按这一次查询现算的话，每打一个字都
    /// 先问索引、再退回遍历，警示就灭一下又亮。
    results_match_names_only: bool,
    /// 已到结果的摘要与高亮，按路径找；与标签条目一一对应。改动只走 `details_mut`：列表里有摘要的行
    /// 高一行，行流按 `details_revision` 判断要不要重排。
    details: HashMap<PathBuf, SearchHitDetail>,
    details_revision: u64,
}

impl SearchWorkspaceState {
    pub(crate) fn new(
        current_folder: PathBuf,
        home: PathBuf,
        last_location: Option<LastSearchScope>,
        session_id: SearchWorkspaceSessionId,
    ) -> Self {
        Self {
            session_id,
            input_revision: 0,
            custom_extensions_revision: 0,
            custom_size_revision: 0,
            root: SearchRootSnapshot::new(current_folder, home, last_location),
            input: String::new(),
            filters: SearchFilterPresetState::default(),
            chosen_order: None,
            run: SearchRunState::new(),
            window: SearchResultWindow::new(),
            results_generation: 0,
            results_match_names_only: false,
            details: HashMap::new(),
            details_revision: 0,
        }
    }

    /// 按历史里记下的意图重建一次搜索（新会话号）；调用方随后重搜。
    pub(crate) fn from_recall(
        recall: SearchRecall,
        home: PathBuf,
        session_id: SearchWorkspaceSessionId,
    ) -> Self {
        let mut state = Self::new(recall.origin, home, recall.last_location, session_id);
        state.root.select_scope(recall.scope);
        state.input = recall.input;
        state.filters = recall.filters;
        state.choose_order(recall.order);
        state
    }

    pub(crate) fn recall(&self) -> SearchRecall {
        SearchRecall {
            origin: self.origin().to_path_buf(),
            scope: self.root.selected_scope(),
            last_location: self.root.last_location.clone(),
            input: self.input.clone(),
            filters: self.filters.clone(),
            order: self.order(),
        }
    }

    /// 发起搜索的文件夹：关闭搜索回到这里，会话恢复也回到这里。
    pub(crate) fn origin(&self) -> &Path {
        &self.root.current_folder
    }

    /// 拆分窗格复制出的副本换一个会话号，与原件分开收回信。
    pub(crate) fn rebind_session(&mut self, session_id: SearchWorkspaceSessionId) {
        self.session_id = session_id;
    }

    pub(crate) fn session_id(&self) -> SearchWorkspaceSessionId {
        self.session_id
    }

    pub(crate) fn next_generation(&self) -> u64 {
        self.run.generation.saturating_add(1)
    }

    pub(crate) fn replace_input(&mut self, input: String) -> SearchInputStabilizationRequest {
        self.input = input;
        self.input_revision = self.input_revision.wrapping_add(1);
        SearchInputStabilizationRequest {
            workspace_session_id: self.session_id,
            input_revision: self.input_revision,
            input: SearchStabilizationInput::Text(self.input.clone()),
            subject: SearchInputStabilizationSubject::Terms,
        }
    }

    pub(crate) fn replace_input_immediately(&mut self, input: String) {
        self.input = input;
        self.invalidate_input_stabilization();
    }

    pub(crate) fn accepts_input_stabilization(
        &self,
        request: &SearchInputStabilizationRequest,
    ) -> bool {
        request.subject == SearchInputStabilizationSubject::Terms
            && self.session_id == request.workspace_session_id
            && self.input_revision == request.input_revision
            && request.input == SearchStabilizationInput::Text(self.input.clone())
    }

    pub(crate) fn replace_custom_extensions(
        &mut self,
        input: String,
    ) -> SearchInputStabilizationRequest {
        self.filters.custom_extensions = input;
        self.custom_extensions_revision = self.custom_extensions_revision.wrapping_add(1);
        SearchInputStabilizationRequest {
            workspace_session_id: self.session_id,
            input_revision: self.custom_extensions_revision,
            input: SearchStabilizationInput::Text(self.filters.custom_extensions.clone()),
            subject: SearchInputStabilizationSubject::CustomExtensions,
        }
    }

    pub(crate) fn accepts_custom_extensions_stabilization(
        &self,
        request: &SearchInputStabilizationRequest,
    ) -> bool {
        request.subject == SearchInputStabilizationSubject::CustomExtensions
            && self.session_id == request.workspace_session_id
            && self.custom_extensions_revision == request.input_revision
            && request.input
                == SearchStabilizationInput::Text(self.filters.custom_extensions.clone())
    }

    /// 自定义大小两侧输入共用一个 revision：任一侧变化都推进它，
    /// 使另一侧的 pending 请求作废，避免两次重查。
    pub(crate) fn replace_custom_size(
        &mut self,
        min: String,
        max: String,
    ) -> SearchInputStabilizationRequest {
        self.filters.custom_size_min = min;
        self.filters.custom_size_max = max;
        self.custom_size_revision = self.custom_size_revision.wrapping_add(1);
        SearchInputStabilizationRequest {
            workspace_session_id: self.session_id,
            input_revision: self.custom_size_revision,
            input: SearchStabilizationInput::SizeRange {
                min: self.filters.custom_size_min.clone(),
                max: self.filters.custom_size_max.clone(),
            },
            subject: SearchInputStabilizationSubject::CustomSize,
        }
    }

    pub(crate) fn accepts_custom_size_stabilization(
        &self,
        request: &SearchInputStabilizationRequest,
    ) -> bool {
        request.subject == SearchInputStabilizationSubject::CustomSize
            && self.session_id == request.workspace_session_id
            && self.custom_size_revision == request.input_revision
            && request.input
                == SearchStabilizationInput::SizeRange {
                    min: self.filters.custom_size_min.clone(),
                    max: self.filters.custom_size_max.clone(),
                }
    }

    pub(crate) fn invalidate_input_stabilization(&mut self) {
        self.input_revision = self.input_revision.wrapping_add(1);
        self.custom_extensions_revision = self.custom_extensions_revision.wrapping_add(1);
        self.custom_size_revision = self.custom_size_revision.wrapping_add(1);
    }

    pub(crate) fn begin_indexed_query(
        &mut self,
        query: SearchQuery,
    ) -> (IndexedSearchRequest, CancellationToken) {
        self.run.cancel();
        let cancellation = CancellationToken::new();
        let request = IndexedSearchRequest {
            run: SearchRunId {
                session_id: self.session_id,
                generation: query.query_id,
            },
            cursor: None,
        };
        self.run.cancellation = Some(cancellation.clone());
        self.run.generation = query.query_id;
        self.run.active_query = Some(query);
        self.run.provider = Some(SearchProvider::Indexed);
        self.run.next_cursor = None;
        self.run.pending_indexed_request = Some(request);
        self.window.begin_loading();
        (request, cancellation)
    }

    pub(crate) fn begin_next_indexed_page(
        &mut self,
    ) -> Option<(IndexedSearchRequest, SearchQuery, CancellationToken)> {
        if self.run.provider != Some(SearchProvider::Indexed)
            || self.run.pending_indexed_request.is_some()
        {
            return None;
        }
        let cursor = self.run.next_cursor?;
        let mut query = self.run.active_query.clone()?;
        query.cursor = Some(cursor);
        let request = IndexedSearchRequest {
            run: self.run_id(),
            cursor: Some(cursor),
        };
        let cancellation = CancellationToken::new();
        self.run.cancellation = Some(cancellation.clone());
        self.run.pending_indexed_request = Some(request);
        self.window.is_loading = true;
        self.window.failure = None;
        Some((request, query, cancellation))
    }

    pub(crate) fn run_id(&self) -> SearchRunId {
        SearchRunId {
            session_id: self.session_id,
            generation: self.run.generation,
        }
    }

    pub(crate) fn accepts_indexed_outcome(&self, request: IndexedSearchRequest) -> bool {
        request.run == self.run_id()
            && self.run.provider == Some(SearchProvider::Indexed)
            && self.run.pending_indexed_request == Some(request)
    }

    /// 收下一页：返回这页的命中和它们落到标签上的方式。
    pub(crate) fn accept_indexed_batch(
        &mut self,
        mut batch: SearchResultBatch,
    ) -> (SearchHitsPlacement, Vec<SearchHit>) {
        self.run.cancellation = None;
        self.run.pending_indexed_request = None;
        batch.hits.truncate(SEARCH_RESULT_WINDOW);
        let placement = self.next_placement();
        self.run.next_cursor = batch.next_cursor;
        self.window.is_loading = false;
        self.window.failure = None;
        self.window.completion = Some(if batch.finished {
            SearchResultCompletion::Complete
        } else {
            SearchResultCompletion::MoreAvailable
        });
        (placement, batch.hits)
    }

    /// 新到的一批落到标签上的方式：标签上还是上一次的结果就换掉。
    fn next_placement(&mut self) -> SearchHitsPlacement {
        self.results_match_names_only = self.run.provider
            == Some(SearchProvider::DirectoryFallback)
            && self
                .run
                .active_query
                .as_ref()
                .is_some_and(|query| query.text_scope == SearchTextScope::NameAndContent);
        match std::mem::replace(&mut self.results_generation, self.run.generation) {
            shown if shown == self.run.generation => SearchHitsPlacement::Append,
            _ => SearchHitsPlacement::Replace,
        }
    }

    /// 在搜，或者打了要搜的、等输入停下来就搜。
    pub(crate) fn awaits_results(&self) -> bool {
        let about_to_search =
            self.run.active_query.is_none() && self.window.failure.is_none() && self.can_run();
        self.window.is_loading || about_to_search
    }

    /// 有东西可搜：打了词，或者选了哪一样会挑掉东西的筛选（「图片」「近 7 天」），不打字也出结果。只说怎么找的（在哪儿、
    /// 找名字还是内容、按哪个时间）不算。比 `searches_without_terms` 宽：那是超级输入框的，写着写着就搜、后面还能接
    /// 命令，类型、时间在那里只缩小范围；这里每一样都是自己点的。
    pub(crate) fn can_run(&self) -> bool {
        let filters = &self.filters;
        !self.input.trim().is_empty()
            || !filters.selected_entry_types.is_empty()
            || filters.date_preset != SearchDatePreset::Any
            || !matches!(
                filters.size_preset,
                SearchSizePreset::Any | SearchSizePreset::Custom
            )
            || filters.searches_without_terms()
    }

    pub(crate) fn results_generation(&self) -> u64 {
        self.results_generation
    }

    /// 这一次搜完了：一批都没来过时标签上还是上一次的结果，返回 true 让标签清空。
    pub(crate) fn ends_without_results(&mut self) -> bool {
        self.next_placement() == SearchHitsPlacement::Replace
    }

    pub(crate) fn apply_indexed_failure(&mut self, message: String) {
        self.run.cancellation = None;
        self.run.pending_indexed_request = None;
        self.window.is_loading = false;
        self.window.failure = Some(message);
    }

    pub(crate) fn apply_indexed_cancellation(&mut self, request: IndexedSearchRequest) {
        self.run.cancellation = None;
        self.run.pending_indexed_request = None;
        self.window.is_loading = false;
        self.window.failure = None;
        if request.cursor.is_none() {
            self.run.next_cursor = None;
        }
    }

    /// `loaded` 是标签上已有的结果数。
    pub(crate) fn indexed_next_page_is_available(&self, loaded: usize) -> bool {
        self.run.provider == Some(SearchProvider::Indexed)
            && self.window.completion == Some(SearchResultCompletion::MoreAvailable)
            && self.run.next_cursor.is_some()
            && self.run.pending_indexed_request.is_none()
            && loaded < SEARCH_RESULT_TOTAL_LIMIT
    }

    pub(crate) fn begin_directory_fallback(&mut self) -> CancellationToken {
        self.run.cancel();
        let cancellation = CancellationToken::new();
        self.run.cancellation = Some(cancellation.clone());
        self.run.provider = Some(SearchProvider::DirectoryFallback);
        self.run.next_cursor = None;
        self.run.pending_indexed_request = None;
        self.window.begin_loading();
        cancellation
    }

    pub(crate) fn accepts_directory_fallback(&self, run: SearchRunId) -> bool {
        run == self.run_id() && self.run.provider == Some(SearchProvider::DirectoryFallback)
    }

    pub(crate) fn accept_directory_batch(&mut self) -> SearchHitsPlacement {
        self.window.failure = None;
        self.next_placement()
    }

    /// 命中转成详情（摘要、高亮）记下；高亮按这次查询的词与匹配方式算。
    pub(crate) fn remember_details(&mut self, hits: &[SearchHit], display_names: &[String]) {
        let highlighter = self.highlighter();
        let details = self.details_mut();
        for (hit, display_name) in hits.iter().zip(display_names) {
            let snippet = hit.snippet.clone().filter(|snippet| !snippet.is_empty());
            let snippet_highlights = snippet
                .as_deref()
                .map(|snippet| content_match_ranges(snippet, &highlighter.terms))
                .unwrap_or_default();
            details.insert(
                hit.path.clone(),
                SearchHitDetail {
                    snippet,
                    match_source: hit.match_source,
                    name_highlights: highlighter.name_ranges(display_name),
                    snippet_highlights,
                },
            );
        }
    }

    /// 结果改名或移动：详情跟到新路径，名字高亮按新名字重算。每项是（旧路径、新路径、
    /// 新的显示名）。
    pub(crate) fn migrate_details(&mut self, moved: Vec<(PathBuf, PathBuf, String)>) {
        let highlighter = self.highlighter();
        let details = self.details_mut();
        let migrated = moved
            .into_iter()
            .filter_map(|(previous, migrated, display_name)| {
                let mut detail = details.remove(&previous)?;
                detail.name_highlights = highlighter.name_ranges(&display_name);
                Some((migrated, detail))
            })
            .collect::<Vec<_>>();
        details.extend(migrated);
    }

    pub(crate) fn details_mut(&mut self) -> &mut HashMap<PathBuf, SearchHitDetail> {
        self.details_revision = super::browser_panes::next_content_revision();
        &mut self.details
    }

    pub(crate) fn details_revision(&self) -> u64 {
        self.details_revision
    }

    #[cfg(test)]
    pub(crate) fn detail_count(&self) -> usize {
        self.details.len()
    }

    fn highlighter(&self) -> SearchHighlighter {
        let (terms, match_mode) = self
            .run
            .active_query
            .as_ref()
            .map(|query| (query.terms.as_str(), query.match_mode))
            .unwrap_or(("", SearchMatchMode::Plain));
        SearchHighlighter {
            terms: SearchTerms::parse(terms),
            name_regex: match match_mode {
                SearchMatchMode::Regex => match_mode.name_regex(terms).ok(),
                SearchMatchMode::Plain => None,
            },
        }
    }

    /// 超出总量上界时丢掉了最旧的若干条。
    pub(crate) fn note_truncated(&mut self) {
        self.window.truncated = true;
    }

    pub(crate) fn finish_directory_fallback(&mut self, outcome: DirectoryFallbackOutcome) {
        self.run.cancellation = None;
        self.window.is_loading = false;
        match outcome {
            DirectoryFallbackOutcome::Completed => {
                self.window.failure = None;
                self.window.completion = Some(SearchResultCompletion::Complete);
            }
            DirectoryFallbackOutcome::Cancelled => {
                self.window.failure = None;
            }
            DirectoryFallbackOutcome::Failed(message) => {
                self.window.failure = Some(message);
            }
        }
    }

    pub(crate) fn clear_query(&mut self) {
        self.run.cancel();
        self.run.generation = self.run.generation.saturating_add(1);
        self.run.active_query = None;
        self.run.provider = None;
        self.run.next_cursor = None;
        self.run.pending_indexed_request = None;
        self.window = SearchResultWindow::new();
        self.results_generation = self.run.generation;
        self.results_match_names_only = false;
        self.details_mut().clear();
    }

    pub(crate) fn reject_query(&mut self, message: String) {
        self.clear_query();
        self.window.failure = Some(message);
    }

    pub(crate) fn detail(&self, path: &Path) -> Option<&SearchHitDetail> {
        self.details.get(path)
    }

    pub(crate) fn content_search_is_degraded(&self) -> bool {
        self.results_match_names_only
    }
}

impl Drop for SearchWorkspaceState {
    fn drop(&mut self) {
        self.run.cancel();
    }
}

#[cfg(test)]
#[path = "search_tests.rs"]
mod tests;
