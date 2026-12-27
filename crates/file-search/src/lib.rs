//! 搜索的客户端与两端共享的约定：模型、线协议、目录回退搜索、路径配置与运行身份。
//! 数据库、爬虫、内容提取、socket 服务端和 `bennu-searchd` 在 file-search-daemon，主程序不链接它们。
//!
//! 目录遍历（`filesystem`）、文本匹配（`text_matching`）、路径编码、过滤语义、配置与错误类型以
//! `pub mod` 公开给守护进程：回退搜索与索引查询必须按同一套规则判定，守护进程要直接引用这份实现，
//! 而不是复制一份。

pub mod config;
pub mod error;
mod fallback;
pub mod filesystem;
pub mod filter_presets;
pub mod filter_semantics;
pub mod find_query;
mod hit_entry;
mod index_files;
mod index_switch;
#[cfg(test)]
mod index_coverage_tests;
pub use file_core::mime;
pub mod model;
pub mod path_encoding;
pub mod protocol;
mod runtime_identity;
pub mod search_path_store;
pub mod similar_names;
pub mod text_highlight;
pub mod text_matching;

pub use config::{
    SearchExcludeRules, SearchIndexConfig, SearchPathDecision, SearchPathPolicy,
    SearchPathPreferences, VersionedSearchPathPreferences,
};
pub use error::{SearchError, SearchResult};
pub use fallback::search_directory_fallback;
pub use index_files::{
    existing_search_index_files, remove_search_index, search_index_database_in, search_index_files,
};
pub use index_switch::{
    search_index_enabled_in, SEARCH_INDEX_ENABLED_BY_DEFAULT, SEARCH_INDEX_ENABLED_KEY,
};
pub use model::{
    daemon_build_id, normalize_extension_tokens, normalize_size_range, BusiestDirectories,
    BusyDirectory, ExtractorCapability, FilterInputError, IndexHealth, IndexPhase, IndexStatus,
    IndexedQueryAvailability, KnownTags, MatchSource, MimePattern, SearchCursor,
    SearchEntryTypeRule, SearchFileKind, SearchFilters, SearchHit, SearchMatchMode, SearchOrder,
    SearchPathConfigurationPhase, SearchPathConfigurationStatus, SearchProviderFailure,
    SearchQuery, SearchResultBatch, SearchRootAvailability, SearchRootStatus, SearchScope,
    SearchServiceEvent, SearchServicePhase, SearchServiceRequest, SearchServiceStatus,
    SearchSortDirection, SearchSortField, SearchTextScope, SizeRange, TagBranchFiles, TagFilter,
    TagFilters, TagJoin, TimeRange, MAX_EXTENSION_TOKEN_BYTES, MAX_QUERY_EXTENSIONS,
    MAX_QUERY_RESULTS, PROTOCOL_VERSION,
};
pub use protocol::{
    busiest_directories_via_socket, configure_path_preferences_via_socket, default_socket_path,
    path_configuration_via_socket, read_service_event, read_service_request,
    report_changed_paths_via_socket, search_via_socket, search_via_socket_with_cancellation,
    shutdown_connected_service, shutdown_via_socket, status_via_socket, tagged_paths_via_socket,
    version_via_socket, write_service_event, write_service_request, KnownTagsWatch,
};
pub use runtime_identity::{SearchRuntimeIdentity, SEARCH_RUNTIME_IDENTITY_ENV};
pub use search_path_store::{load_search_path_preferences, search_path_file_in};
