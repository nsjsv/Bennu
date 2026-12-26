//! 在一份真索引的副本上量搜索：
//! `FILE_MANAGER_INDEX_COPY=/dev/shm/…/search.sqlite cargo test --profile fast -p file-search-daemon --lib a_real_index_answers -- --ignored --nocapture`

use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::SearchDatabase;
use crate::model::{
    SearchMatchMode, SearchOrder, SearchQuery, SearchScope, SearchSortDirection, SearchSortField,
    SearchTextScope,
};
use crate::query_state::QueryState;

#[test]
#[ignore = "要一份真索引的副本"]
fn a_real_index_answers() {
    let database_path = PathBuf::from(std::env::var_os("FILE_MANAGER_INDEX_COPY").unwrap());
    drop(SearchDatabase::open(&database_path).unwrap());
    let database = SearchDatabase::open_read_only(&database_path).unwrap();
    let query_state = QueryState::default();
    let home = SearchScope::Directory(PathBuf::from(std::env::var_os("HOME").unwrap()));
    for (scope_name, scope) in [("全局", SearchScope::Global), ("家目录", home)] {
        for text_scope in [SearchTextScope::NameOnly, SearchTextScope::NameAndContent] {
            println!("{scope_name} {text_scope:?}");
            for terms in [
                "a", "ab", "图", "报告", "rep", "json", "config", "src", "readme", "main rs", "xz",
                "xiazai", "baogao", "zzzqqq", "confg", "tdmain", "pkgbld", "qxz",
            ] {
                let query = SearchQuery {
                    match_mode: SearchMatchMode::PlainOrSimilar,
                    text_scope,
                    scope: scope.clone(),
                    limit: 100,
                    ..SearchQuery::global(1, terms)
                };
                let mut fastest = Duration::MAX;
                let mut hits = 0;
                for _ in 0..3 {
                    let started = Instant::now();
                    let batch = database.search(&query, &query_state).unwrap();
                    fastest = fastest.min(started.elapsed());
                    hits = match batch.next_cursor {
                        Some(crate::model::SearchCursor::Snapshot { snapshot_id, .. }) => {
                            query_state
                                .result_snapshots
                                .get(snapshot_id, &query)
                                .unwrap()
                                .rows
                                .len()
                        }
                        _ => batch.hits.len(),
                    };
                }
                println!("  {terms:<10} {hits:>7} 条 {fastest:>9.1?}");
            }
        }
        for extension in ["rs", "xlsx"] {
            for order in [
                SearchOrder::Relevance,
                SearchOrder::Field {
                    field: SearchSortField::Name,
                    direction: SearchSortDirection::Ascending,
                    directories_first: true,
                },
            ] {
                let mut query = SearchQuery {
                    scope: scope.clone(),
                    limit: 100,
                    order,
                    ..SearchQuery::global(1, "")
                };
                query.filters.extensions = vec![extension.to_owned()];
                let started = Instant::now();
                let batch = database.search(&query, &query_state).unwrap();
                println!(
                    "  只有后缀 {extension} {order:?}：头一页 {} 条 {:.1?}",
                    batch.hits.len(),
                    started.elapsed()
                );
            }
        }
    }
}
