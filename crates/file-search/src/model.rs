use std::path::PathBuf;

use bennu_localization::{parse_file_size, FileSizeInputError};
use file_core::{Tag, TagColor};
use serde::{Deserialize, Serialize};

use crate::config::{SearchPathPreferences, VersionedSearchPathPreferences};
use crate::error::{SearchError, SearchResult};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchQuery {
    pub query_id: u64,
    pub terms: String,
    pub text_scope: SearchTextScope,
    // 旧客户端不带该字段：serde default 兜底为普通搜索，保持协议双向兼容。
    #[serde(default)]
    pub match_mode: SearchMatchMode,
    pub scope: SearchScope,
    pub recursive: bool,
    pub filters: SearchFilters,
    // 旧客户端不带该字段：serde default 兜底为按相关度排。
    #[serde(default)]
    pub order: SearchOrder,
    pub limit: usize,
    pub cursor: Option<SearchCursor>,
}

impl SearchQuery {
    pub fn global(query_id: u64, terms: impl Into<String>) -> Self {
        Self {
            query_id,
            terms: terms.into(),
            text_scope: SearchTextScope::NameAndContent,
            match_mode: SearchMatchMode::Plain,
            scope: SearchScope::Global,
            recursive: true,
            filters: SearchFilters::default(),
            order: SearchOrder::Relevance,
            limit: 50,
            cursor: None,
        }
    }
}

/// 结果顺序。按字段排时与界面目录里的排序一致：名字按文件名字节比，类型按
/// 文件夹、文件、链接、其他再按名字，大小与时间相同再按名字，位置按所在文件夹
/// 路径再按名字；`directories_first` 时文件夹总在前，不随方向翻转。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SearchOrder {
    #[default]
    Relevance,
    Field {
        field: SearchSortField,
        direction: SearchSortDirection,
        directories_first: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SearchSortField {
    Name,
    Location,
    Size,
    Kind,
    Modified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SearchSortDirection {
    Ascending,
    Descending,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SearchMatchMode {
    /// 词要原样在名字（和正文）里，汉字的拼音也算。
    #[default]
    Plain,
    /// 同上，一条都没有时换成名字差不多的（`MatchSource::SimilarName`）。结果要接着当成命令的参数时不能用它：
    /// 那是猜的。
    PlainOrSimilar,
    Regex,
}

impl SearchMatchMode {
    /// 正则匹配名称的唯一编译入口：索引路径、fallback 路径与 UI 预校验共用同一语义。
    pub fn name_regex(self, terms: &str) -> SearchResult<regex::Regex> {
        regex::RegexBuilder::new(terms)
            .case_insensitive(true)
            .build()
            .map_err(|error| SearchError::InvalidQuery(format!("invalid regex: {error}")))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SearchTextScope {
    NameAndContent,
    NameOnly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SearchScope {
    Global,
    Directory(#[serde(with = "crate::path_encoding::serde_path")] PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchFilters {
    pub entry_type_rules: Vec<SearchEntryTypeRule>,
    pub modified: Option<TimeRange>,
    pub accessed: Option<TimeRange>,
    pub created: Option<TimeRange>,
    // 旧客户端不带该字段：serde default 兜底为空，保持协议双向兼容。
    #[serde(default)]
    pub extensions: Vec<String>,
    // 旧客户端不带该字段：serde default 兜底为不过滤大小，保持协议双向兼容。
    #[serde(default)]
    pub size: Option<SizeRange>,
    /// 这些标签都要有。
    #[serde(default)]
    pub required_tags: Vec<TagFilter>,
}

/// 按标签筛：名字不分大小写；没写颜色时哪种颜色都算（`标签:工作`），写了就要同色（侧栏点的那一个）。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TagFilter {
    pub name: String,
    #[serde(default)]
    pub color: Option<TagColor>,
}

/// 文件大小区间，语义统一为 `[min_bytes, max_bytes)`（上界排他）。
/// 「空 (0 B)」档位即 `{ min: 0, max: Some(1) }`，不引入任何特判。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SizeRange {
    /// 含下界。
    pub min_bytes: u64,
    /// 排他上界；None = 不限。
    pub max_bytes: Option<u64>,
}

/// 自定义大小、后缀输入被拒绝的原因。只带用户输入的原文，
/// 提示句由界面层按界面语言给出：本 crate 也被守护进程使用，不依赖文案表。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterInputError {
    InvalidSizeRange { min: String, max: String },
    Size(FileSizeInputError),
    InvalidExtension(String),
    TooManyExtensions { limit: usize },
}

/// 自定义大小范围的唯一归一化入口：两侧全空 = 不限；单侧空按缺省
/// （min 缺省 0，max 缺省 None）；最小值大于最大值非法。
pub fn normalize_size_range(
    min_text: &str,
    max_text: &str,
) -> Result<Option<SizeRange>, FilterInputError> {
    let min_text = min_text.trim();
    let max_text = max_text.trim();
    if min_text.is_empty() && max_text.is_empty() {
        return Ok(None);
    }
    let min_bytes = if min_text.is_empty() {
        0
    } else {
        parse_file_size(min_text).map_err(FilterInputError::Size)?
    };
    let max_bytes = if max_text.is_empty() {
        None
    } else {
        Some(parse_file_size(max_text).map_err(FilterInputError::Size)?)
    };
    if max_bytes.is_some_and(|max_bytes| min_bytes > max_bytes) {
        return Err(FilterInputError::InvalidSizeRange {
            min: min_text.to_owned(),
            max: max_text.to_owned(),
        });
    }
    Ok(Some(SizeRange {
        min_bytes,
        max_bytes,
    }))
}

/// 单个扩展名 token 的最大字节数；超长输入视为误输入而非合法后缀。
pub const MAX_EXTENSION_TOKEN_BYTES: usize = 63;

/// 单次查询允许的自定义扩展名数量上限，与 entry_type_rules 的量级约束一致。
pub const MAX_QUERY_EXTENSIONS: usize = 16;

/// 单次查询最多要多少条结果；要更多就按 `next_cursor` 翻页。
pub const MAX_QUERY_RESULTS: usize = 200;

/// 扩展名 token 的唯一字符白名单：字母数字与 `. - +`。
/// 拒绝空白与 `%` `_` 等通配符，使 SQL 端 LIKE 拼接无需转义。
pub fn extension_token_is_valid(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= MAX_EXTENSION_TOKEN_BYTES
        && token
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '+'))
}

/// 自定义后缀的唯一解析入口：UI 预检与两条执行路径共用同一语义。
/// 容错规则：逗号/空白分隔、前后点号可省略、按搜索文本规则规范化（大小写、变音不敏感）、
/// 按序去重。
pub fn normalize_extension_tokens(input: &str) -> Result<Vec<String>, FilterInputError> {
    let mut tokens = Vec::new();
    for raw in input.split(|c: char| c == ',' || c.is_whitespace()) {
        let normalized = crate::text_matching::normalize_search_text(raw);
        let token = normalized.trim_matches('.').to_owned();
        if token.is_empty() {
            continue;
        }
        if !extension_token_is_valid(&token) {
            return Err(FilterInputError::InvalidExtension(raw.to_owned()));
        }
        if !tokens.contains(&token) {
            tokens.push(token);
        }
    }
    if tokens.len() > MAX_QUERY_EXTENSIONS {
        return Err(FilterInputError::TooManyExtensions {
            limit: MAX_QUERY_EXTENSIONS,
        });
    }
    Ok(tokens)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SearchEntryTypeRule {
    Kind(SearchFileKind),
    Mime(MimePattern),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MimePattern {
    Exact(String),
    Prefix(String),
    /// 这个类型和它的全部子类（按服务端的类型库），如 text/plain 包括 csv、xml、各种源码。
    Inheriting(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeRange {
    pub start_ms: i64,
    pub end_ms: i64,
}

/// 翻页游标由服务生成，客户端原样回传。两种翻页是不同的概念：
/// 要先看到全部命中才能排的查询（有词按相关度、或按字段排）在第一页把全部命中的
/// 顺序定格在服务里，后续页按位置取；其他查询每页现场查询、按偏移跳过前面的行。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SearchCursor {
    Offset { offset: usize },
    Snapshot { snapshot_id: u64, position: usize },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchResultBatch {
    pub query_id: u64,
    pub hits: Vec<SearchHit>,
    pub next_cursor: Option<SearchCursor>,
    pub finished: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchHit {
    #[serde(with = "crate::path_encoding::serde_path")]
    pub path: PathBuf,
    pub display_name: String,
    pub kind: SearchFileKind,
    pub size: u64,
    pub modified_ms: Option<i64>,
    pub accessed_ms: Option<i64>,
    pub created_ms: Option<i64>,
    pub rank: f64,
    pub snippet: Option<String>,
    pub match_source: MatchSource,
    /// 这个条目的标签（名字和颜色，见 `file_core::tags`），没有就是空的。
    #[serde(default)]
    pub tags: Vec<Tag>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SearchFileKind {
    Directory,
    File,
    Symlink,
    Other,
}

impl SearchFileKind {
    pub fn as_storage_value(self) -> &'static str {
        match self {
            Self::Directory => "directory",
            Self::File => "file",
            Self::Symlink => "symlink",
            Self::Other => "other",
        }
    }

    pub fn from_storage_value(value: &str) -> Self {
        match value {
            "directory" => Self::Directory,
            "file" => Self::File,
            "symlink" => Self::Symlink,
            _ => Self::Other,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MatchSource {
    Name,
    SimilarName,
    Content,
    Metadata,
}

/// 索引阶段、查询可见计数与维护健康度必须正交，避免瞬时状态互相覆盖。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexStatus {
    pub phase: IndexPhase,
    pub visible_indexed_files: u64,
    pub health: IndexHealth,
    pub capabilities: Vec<ExtractorCapability>,
    pub path_configuration: SearchPathConfigurationStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchPathConfigurationStatus {
    pub desired_revision: u64,
    pub effective_revision: u64,
    pub effective_preferences: SearchPathPreferences,
    pub phase: SearchPathConfigurationPhase,
    pub roots: Vec<SearchRootStatus>,
}

impl Default for SearchPathConfigurationStatus {
    fn default() -> Self {
        Self {
            desired_revision: 0,
            effective_revision: 0,
            effective_preferences: SearchPathPreferences::default(),
            phase: SearchPathConfigurationPhase::Ready,
            roots: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SearchPathConfigurationPhase {
    Ready,
    Applying,
    Failed { message: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchRootStatus {
    #[serde(with = "crate::path_encoding::serde_path")]
    pub path: PathBuf,
    pub availability: SearchRootAvailability,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SearchRootAvailability {
    Available,
    Unavailable { message: String },
    MountChanged { message: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum IndexPhase {
    Starting,
    /// 一件维护工作做了超过一会儿（不到一秒的小更新不报，免得改一个文件设置页就闪一下）。
    /// 核对、列目录、写库在一件工作里交替进行，对外只是一个阶段；`examined_entries` 是这件工作
    /// 到现在看过的条目数，只增不减。流式扫描前没有可靠总量，所以没有百分比。
    Updating {
        examined_entries: u64,
        /// 正在处理的目录。
        #[serde(with = "crate::path_encoding::serde_path")]
        current_directory: PathBuf,
    },
    /// 空闲，且没有检查失败、等着重查的搜索位置。
    Complete,
    /// 空闲，但有搜索位置检查失败、正在退避重查，索引对它不完整；之后别的工作成功也不会变回 `Complete`。
    Failed {
        message: String,
    },
}

/// 持续监听与维护链路的健康度；检查失败导致的索引不完整由 `IndexPhase::Failed` 承载。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum IndexHealth {
    Healthy,
    Degraded { message: String },
    Error { message: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractorCapability {
    pub extension: String,
    pub tool: String,
    pub available: bool,
}

/// 服务阶段、查询可用性和索引进度必须正交，避免客户端用索引进度猜测端点是否可查询。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchServiceStatus {
    pub phase: SearchServicePhase,
    pub query_availability: IndexedQueryAvailability,
    pub index_status: Option<IndexStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SearchServicePhase {
    Starting,
    Ready,
    Degraded { message: String },
    Failed { message: String },
    ShuttingDown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum IndexedQueryAvailability {
    Unavailable { message: String },
    Available,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum SearchProviderFailure {
    #[error("search provider unavailable: {message}")]
    Unavailable { message: String },
    #[error("invalid search query: {message}")]
    InvalidQuery { message: String },
    #[error("search provider failed: {message}")]
    Fatal { message: String },
    /// 定格的结果顺序已被释放（或服务重启过），这次搜索要从头重新查。
    #[error("search result snapshot expired")]
    SnapshotExpired,
    /// 目录范围不在索引里（索引根外、被排除、所在的根没挂上）：索引对它一无所知，查了也只会是空的，
    /// 调用方应当改去当场遍历这个目录。和 `Unavailable` 分开：服务本身好好的，不是故障。
    #[error("search scope is outside the indexed locations")]
    ScopeNotIndexed,
}

/// 协议 payload 含义变化时提升版本，让新客户端能退休仍在运行的旧 daemon。
pub const PROTOCOL_VERSION: u32 = 23;

/// app 更新后用构建标识识别遗留 daemon；本任务保留现有包版本策略。
pub fn daemon_build_id() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SearchServiceRequest {
    Status,
    GetPathConfiguration,
    ConfigurePathPreferences {
        expected_revision: u64,
        preferences: SearchPathPreferences,
    },
    // 装箱：查询比其余请求大好几倍，整个枚举不该跟着变大。
    Search(Box<SearchQuery>),
    Cancel {
        query_id: u64,
    },
    /// 查询 daemon 的协议版本和构建标识。
    Version,
    /// 请求 daemon 完成待处理写入后退出，用于退休不兼容的旧进程。
    Shutdown,
    /// 订阅已知标签：先回一次 `KnownTags`，之后标签集合变了再发。这条连接从此只用于订阅。
    WatchTags,
    /// 客户端自己刚改了这些路径（比如写了标签）。监听到的变化要等写完、常变的还要退避，那是
    /// 防一直在写的文件；用户在界面上做的改动该马上反映到搜索和侧栏。服务按文件系统现在的
    /// 样子核对，不在索引范围里的照常不收。没有回复。
    PathsChanged {
        #[serde(with = "crate::path_encoding::serde_path_vec")]
        paths: Vec<PathBuf>,
    },
    /// 服务这次启动以来，文件变化交给索引处理最多的几个文件夹。回 `BusiestDirectories`。
    BusiestDirectories,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SearchServiceEvent {
    Status(SearchServiceStatus),
    PathConfiguration {
        configuration: VersionedSearchPathPreferences,
        status: SearchPathConfigurationStatus,
    },
    PathConfigurationFailed {
        failure: SearchProviderFailure,
        status: Option<SearchPathConfigurationStatus>,
    },
    Results(SearchResultBatch),
    SearchFailed {
        query_id: u64,
        failure: SearchProviderFailure,
    },
    Cancelled {
        query_id: u64,
    },
    /// `Version` 的响应同时携带协议版本和 daemon 构建标识。
    Version {
        protocol: u32,
        build: String,
    },
    /// 索引里出现过的全部标签名，按名字排好；同一个标签不同大小写只留一种写法（按字节最小的）。
    KnownTags(Vec<Tag>),
    BusiestDirectories(BusiestDirectories),
}

/// 变化最多的文件夹：从 `since_unix_seconds`（服务启动）起，每个文件夹里交给索引维护的变化次数，
/// 多的在前。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BusiestDirectories {
    pub since_unix_seconds: u64,
    pub directories: Vec<BusyDirectory>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BusyDirectory {
    #[serde(with = "crate::path_encoding::serde_path")]
    pub path: PathBuf,
    pub changes: u64,
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{
        normalize_extension_tokens, normalize_size_range, IndexHealth, IndexPhase, IndexStatus,
        IndexedQueryAvailability, SearchError, SearchMatchMode, SearchOrder, SearchQuery,
        SearchServiceEvent, SearchServicePhase, SearchServiceStatus, SearchSortDirection,
        SearchSortField, MAX_QUERY_EXTENSIONS,
    };
    use bennu_localization::BYTES_PER_KIB;

    #[test]
    fn service_phase_and_query_availability_round_trip_independently() {
        let event = SearchServiceEvent::Status(SearchServiceStatus {
            phase: SearchServicePhase::Degraded {
                message: "watcher unavailable".to_owned(),
            },
            query_availability: IndexedQueryAvailability::Available,
            index_status: Some(IndexStatus {
                phase: IndexPhase::Updating {
                    examined_entries: 128,
                    current_directory: PathBuf::from("/home/user/Documents"),
                },
                visible_indexed_files: 64,
                health: IndexHealth::Degraded {
                    message: "watcher unavailable".to_owned(),
                },
                capabilities: Vec::new(),
                path_configuration: Default::default(),
            }),
        });

        let encoded = serde_json::to_vec(&event).unwrap();
        let decoded: SearchServiceEvent = serde_json::from_slice(&encoded).unwrap();

        assert_eq!(decoded, event);
    }
    #[test]
    fn query_without_match_mode_field_defaults_to_plain_search() {
        // 旧客户端查询不含 match_mode：serde default 保证新 daemon 按普通搜索处理。
        let legacy = serde_json::json!({
            "query_id": 7,
            "terms": "needle",
            "text_scope": "NameOnly",
            "scope": "Global",
            "recursive": true,
            "filters": { "entry_type_rules": [] },
            "limit": 50,
            "cursor": null,
        });
        let query: SearchQuery = serde_json::from_value(legacy).unwrap();
        assert_eq!(query.match_mode, SearchMatchMode::Plain);
        assert_eq!(query.order, SearchOrder::Relevance);
    }

    #[test]
    fn a_field_order_survives_the_wire() {
        let mut query = SearchQuery::global(7, "needle");
        query.order = SearchOrder::Field {
            field: SearchSortField::Location,
            direction: SearchSortDirection::Descending,
            directories_first: true,
        };
        let decoded: SearchQuery =
            serde_json::from_str(&serde_json::to_string(&query).unwrap()).unwrap();
        assert_eq!(decoded, query);
    }

    #[test]
    fn unknown_wire_fields_are_rejected_instead_of_silently_dropped() {
        // 版本错配必须响亮失败：旧 daemon 收到新客户端字段时拒绝整条查询，
        // 而不是静默丢弃过滤条件后返回错误结果。
        let mut query = serde_json::json!({
            "query_id": 7,
            "terms": "needle",
            "text_scope": "NameOnly",
            "scope": "Global",
            "recursive": true,
            "filters": { "entry_type_rules": [], "future_filter": 1 },
            "limit": 50,
            "cursor": null,
        });
        assert!(serde_json::from_value::<SearchQuery>(query.clone()).is_err());

        query["filters"] = serde_json::json!({ "entry_type_rules": [] });
        query["future_query_field"] = serde_json::json!(true);
        assert!(serde_json::from_value::<SearchQuery>(query).is_err());
    }

    #[test]
    fn invalid_name_regex_is_rejected_as_invalid_query() {
        assert!(matches!(
            SearchMatchMode::Regex.name_regex("foo("),
            Err(SearchError::InvalidQuery(_))
        ));
    }

    #[test]
    fn query_without_extensions_field_defaults_to_empty_filter() {
        // 旧客户端查询不含 extensions：serde default 保证新 daemon 按无后缀过滤处理。
        let legacy = serde_json::json!({
            "query_id": 7,
            "terms": "needle",
            "text_scope": "NameOnly",
            "scope": "Global",
            "recursive": true,
            "filters": { "entry_type_rules": [] },
            "limit": 50,
            "cursor": null,
        });
        let query: SearchQuery = serde_json::from_value(legacy).unwrap();

        assert!(query.filters.extensions.is_empty());
    }

    #[test]
    fn normalize_extension_tokens_tolerates_separators_dots_and_case() {
        assert_eq!(
            normalize_extension_tokens(".PDF, docx  tar.gz,, .md").unwrap(),
            vec![
                "pdf".to_owned(),
                "docx".to_owned(),
                "tar.gz".to_owned(),
                "md".to_owned()
            ]
        );
        assert!(normalize_extension_tokens("  ,,, .. ").unwrap().is_empty());
    }

    #[test]
    fn normalize_extension_tokens_rejects_invalid_and_excess_tokens() {
        assert!(normalize_extension_tokens("pd*f").is_err());
        assert!(normalize_extension_tokens("pdf %_").is_err());
        let overflow = (0..=MAX_QUERY_EXTENSIONS)
            .map(|index| format!("x{index}"))
            .collect::<Vec<_>>()
            .join(" ");
        assert!(normalize_extension_tokens(&overflow).is_err());
    }

    #[test]
    fn normalize_size_range_defaults_missing_sides_and_rejects_inversion() {
        // 两侧全空 = 不限。
        assert_eq!(normalize_size_range("", "  ").unwrap(), None);

        // 单侧空按缺省：min 缺省 0，max 缺省不限。
        assert_eq!(
            normalize_size_range("", "10KB").unwrap(),
            Some(super::SizeRange {
                min_bytes: 0,
                max_bytes: Some(10 * BYTES_PER_KIB),
            })
        );
        assert_eq!(
            normalize_size_range("10KB", "").unwrap(),
            Some(super::SizeRange {
                min_bytes: 10 * BYTES_PER_KIB,
                max_bytes: None,
            })
        );

        // 最小值大于最大值非法。
        assert!(normalize_size_range("2MB", "1MB").is_err());
        // 相等仍合法（空区间在执行路径按 [min, max) 恒 false 处理，无特判）。
        assert_eq!(
            normalize_size_range("1MB", "1MB").unwrap(),
            Some(super::SizeRange {
                min_bytes: BYTES_PER_KIB * BYTES_PER_KIB,
                max_bytes: Some(BYTES_PER_KIB * BYTES_PER_KIB),
            })
        );
    }

    #[test]
    fn query_without_size_field_defaults_to_no_size_filter() {
        // 旧客户端查询不含 size：serde default 保证新 daemon 按不过滤大小处理。
        let legacy = serde_json::json!({
            "query_id": 7,
            "terms": "needle",
            "text_scope": "NameOnly",
            "scope": "Global",
            "recursive": true,
            "filters": { "entry_type_rules": [] },
            "limit": 50,
            "cursor": null,
        });
        let query: SearchQuery = serde_json::from_value(legacy).unwrap();

        assert!(query.filters.size.is_none());
    }
}
