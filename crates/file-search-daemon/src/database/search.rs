use std::collections::HashMap;

use file_search::filter_semantics::ResolvedFilters;
use file_search::mime::MimeDatabase;
use rusqlite::types::Value;
use rusqlite::{params_from_iter, Connection};

use crate::error::{SearchError, SearchResult};
use crate::model::{
    MatchSource, SearchCursor, SearchFileKind, SearchHit, SearchMatchMode, SearchOrder,
    SearchProviderFailure, SearchQuery, SearchResultBatch, SearchScope, SearchTextScope,
};
use crate::query_state::QueryState;
use crate::result_snapshots::{FoundRows, SnapshotRow};
use crate::text_matching::{locate_content_term, term_finds_name, SearchTerms};

use super::{
    path_from_storage_bytes, path_to_storage, recursive_storage_range, tags_from_storage,
    RecursiveStorageRange, SearchDatabase,
};

#[path = "candidates.rs"]
mod candidates;
#[path = "ordered_search.rs"]
mod ordered_search;
#[path = "scan_start.rs"]
mod scan_start;
#[path = "similar_search.rs"]
mod similar_search;

#[cfg(test)]
use candidates::candidate_sql;
pub(super) use candidates::register_name_search;
use candidates::{ranked_rows, TextPredicates};
use ordered_search::{ordered_rows, ordered_similar_rows, FieldOrder};
use scan_start::ScanStart;
use similar_search::most_similar_rows;

pub(super) const QUERY_VISIBLE_PREDICATE: &str = "f.observation_state = 'observable'
    AND NOT EXISTS (
        SELECT 1
        FROM search_path_root_states unavailable_root
        WHERE unavailable_root.unavailable = 1
          AND (
              f.path = unavailable_root.root_path
              OR (f.path >= unavailable_root.descendant_lower
                  AND f.path < unavailable_root.descendant_upper)
          )
          AND NOT EXISTS (
              SELECT 1
              FROM search_path_root_states available_nested_root
              WHERE available_nested_root.unavailable = 0
                AND available_nested_root.root_path <> unavailable_root.root_path
                AND available_nested_root.root_path >= unavailable_root.descendant_lower
                AND available_nested_root.root_path < unavailable_root.descendant_upper
                AND (
                    f.path = available_nested_root.root_path
                    OR (f.path >= available_nested_root.descendant_lower
                        AND f.path < available_nested_root.descendant_upper)
                )
          )
    )";
/// 命中行的列，顺序固定，后面紧跟预览列；`hit_from_row` 按这个顺序读。
const HIT_COLUMNS: &str = "f.path, f.display_name, f.kind, f.size, f.modified_ms, f.accessed_ms,
    f.created_ms, f.search_name, f.tags";
const SEARCH_SNIPPET_CHARACTER_LIMIT: usize = 240;

impl SearchDatabase {
    pub(crate) fn search(
        &self,
        query: &SearchQuery,
        query_state: &QueryState,
    ) -> SearchResult<SearchResultBatch> {
        let terms = SearchTerms::parse(&query.terms);
        let text = TextPredicates::new(&terms, query.text_scope);
        let types = MimeDatabase::system();
        let filters = query.filters.resolve(&types);
        match query.order {
            SearchOrder::Field {
                field,
                direction,
                directories_first,
            } => {
                let order = FieldOrder {
                    field,
                    direction,
                    directories_first,
                };
                self.search_snapshot(
                    query,
                    &terms,
                    &text,
                    query_state,
                    |connection| ordered_rows(connection, query, &text, &filters, order),
                    |connection| ordered_similar_rows(connection, query, &terms, &filters, order),
                )
            }
            SearchOrder::Relevance if query.match_mode == SearchMatchMode::Regex => {
                self.search_regex(query, &filters)
            }
            SearchOrder::Relevance if text.is_empty() => {
                self.search_by_metadata(query, &terms, &text, &filters)
            }
            // 有搜索词就按相关度排：排序要看每条命中的名字、位置和时间，拿不到「只算前一页」
            // 的捷径。
            SearchOrder::Relevance => self.search_snapshot(
                query,
                &terms,
                &text,
                query_state,
                |connection| {
                    ranked_rows(
                        connection,
                        query,
                        &terms,
                        &text,
                        &filters,
                        &query_state.recent_files.last_used(),
                    )
                },
                |connection| most_similar_rows(connection, query, &terms, &filters),
            ),
        }
    }

    /// 要先看到全部命中才能排的查询：第一页一次排好全部命中并定格，后续页按位置回表，
    /// 不再重新排。
    fn search_snapshot(
        &self,
        query: &SearchQuery,
        terms: &SearchTerms,
        text: &TextPredicates,
        query_state: &QueryState,
        matching_rows: impl FnOnce(&Connection) -> SearchResult<Vec<SnapshotRow>>,
        similar_rows: impl FnOnce(&Connection) -> SearchResult<Vec<SnapshotRow>>,
    ) -> SearchResult<SearchResultBatch> {
        let limit = query.limit.clamp(1, 200);
        let result_snapshots = &query_state.result_snapshots;
        let transaction = self.connection.unchecked_transaction()?;
        let (snapshot_id, found, position) = match query.cursor {
            None => {
                let matching = matching_rows(&transaction)?;
                let only_similar =
                    matching.is_empty() && query.match_mode == SearchMatchMode::PlainOrSimilar;
                let rows = match only_similar {
                    true => similar_rows(&transaction)?,
                    false => matching,
                };
                let found = FoundRows {
                    rows: rows.into(),
                    only_similar,
                };
                (result_snapshots.insert(query, found.clone()), found, 0)
            }
            Some(SearchCursor::Snapshot {
                snapshot_id,
                position,
            }) => {
                let found =
                    result_snapshots
                        .get(snapshot_id, query)
                        .ok_or(SearchError::SearchFailed {
                            query_id: query.query_id,
                            failure: SearchProviderFailure::SnapshotExpired,
                        })?;
                (snapshot_id, found, position)
            }
            Some(SearchCursor::Offset { .. }) => {
                return Err(SearchError::InvalidQuery(
                    "this search pages by snapshot position, not by offset".to_owned(),
                ));
            }
        };
        if position > found.rows.len() {
            return Err(SearchError::InvalidQuery(
                "search cursor is past the end of its results".to_owned(),
            ));
        }
        let (hits, next_position) =
            ranked_page(&transaction, query, terms, text, &found, position, limit)?;
        transaction.commit()?;

        let has_more = next_position < found.rows.len();
        Ok(SearchResultBatch {
            query_id: query.query_id,
            hits,
            next_cursor: has_more.then_some(SearchCursor::Snapshot {
                snapshot_id,
                position: next_position,
            }),
            finished: !has_more,
        })
    }

    fn search_by_metadata(
        &self,
        query: &SearchQuery,
        terms: &SearchTerms,
        text: &TextPredicates,
        filters: &ResolvedFilters<'_>,
    ) -> SearchResult<SearchResultBatch> {
        let limit = query.limit.clamp(1, 200);
        let offset = live_offset(query)?;
        let transaction = self.connection.unchecked_transaction()?;
        let (sql, values) = metadata_sql(
            &transaction,
            query,
            text,
            filters,
            limit.saturating_add(1),
            offset,
        )?;
        let hits = {
            let mut statement = transaction.prepare(&sql)?;
            let rows = statement
                .query_map(params_from_iter(values), |row| {
                    hit_from_row(row, 0, query, terms, 0.0)
                })?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };
        transaction.commit()?;
        Ok(offset_page(query, hits, limit, offset))
    }

    /// 正则无法在 FTS 倒排索引上执行：按 rowid 扫描序流式过滤名称，凑满一页提前退出。
    fn search_regex(
        &self,
        query: &SearchQuery,
        filters: &ResolvedFilters<'_>,
    ) -> SearchResult<SearchResultBatch> {
        let limit = query.limit.clamp(1, 200);
        let fetch_limit = limit.saturating_add(1);
        let offset = live_offset(query)?;
        let name_regex = query.match_mode.name_regex(&query.terms)?;
        let transaction = self.connection.unchecked_transaction()?;
        let (sql, values) = regex_scan_sql(&transaction, query, filters)?;
        let hits = {
            let mut statement = transaction.prepare(&sql)?;
            let mut rows = statement.query(params_from_iter(values))?;
            let mut hits = Vec::with_capacity(fetch_limit);
            let mut skipped = 0_usize;
            while let Some(row) = rows.next()? {
                let display_name: String = row.get(1)?;
                if !name_regex.is_match(&display_name) {
                    continue;
                }
                if skipped < offset {
                    skipped += 1;
                    continue;
                }
                let path_bytes: Vec<u8> = row.get(0)?;
                let kind_value: String = row.get(2)?;
                let kind = SearchFileKind::from_storage_value(&kind_value);
                hits.push(SearchHit {
                    path: path_from_storage_bytes(path_bytes),
                    display_name,
                    kind,
                    size: row.get::<_, i64>(3)? as u64,
                    modified_ms: row.get(4)?,
                    accessed_ms: row.get(5)?,
                    created_ms: row.get(6)?,
                    rank: 0.0,
                    snippet: None,
                    match_source: if query.terms.is_empty() {
                        MatchSource::Metadata
                    } else {
                        MatchSource::Name
                    },
                    tags: row
                        .get::<_, Option<String>>(7)?
                        .as_deref()
                        .map(tags_from_storage)
                        .unwrap_or_default(),
                });
                if hits.len() == fetch_limit {
                    break;
                }
            }
            hits
        };
        transaction.commit()?;
        Ok(offset_page(query, hits, limit, offset))
    }

    /// 第一页实际执行的语句的查询计划。
    #[cfg(test)]
    pub(super) fn search_plan(&self, query: &SearchQuery) -> SearchResult<Vec<String>> {
        let text = TextPredicates::new(&SearchTerms::parse(&query.terms), query.text_scope);
        let types = MimeDatabase::system();
        let filters = query.filters.resolve(&types);
        let (sql, values) = if text.is_empty() {
            metadata_sql(
                &self.connection,
                query,
                &text,
                &filters,
                query.limit.clamp(1, 200).saturating_add(1),
                0,
            )?
        } else {
            candidate_sql(&self.connection, query, &text, &filters)?
        };
        let mut statement = self
            .connection
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
        let plan = statement
            .query_map(params_from_iter(values), |row| row.get(3))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(Into::into);
        plan
    }

    /// 读触发器记下的数（见 `VISIBLE_FILE_COUNT_SCHEMA`），不数全表。
    pub fn indexed_file_count(&self) -> SearchResult<u64> {
        let count: i64 = self
            .connection
            .prepare_cached("SELECT visible_files FROM visible_file_count")?
            .query_row([], |row| row.get(0))?;
        Ok(count.max(0) as u64)
    }
}

fn live_offset(query: &SearchQuery) -> SearchResult<usize> {
    match query.cursor {
        None => Ok(0),
        Some(SearchCursor::Offset { offset }) => Ok(offset),
        Some(SearchCursor::Snapshot { .. }) => Err(SearchError::InvalidQuery(
            "this search pages by offset, not by snapshot position".to_owned(),
        )),
    }
}

/// `hits` 多取了一条，用来判断后面还有没有。
fn offset_page(
    query: &SearchQuery,
    mut hits: Vec<SearchHit>,
    limit: usize,
    offset: usize,
) -> SearchResultBatch {
    let has_more = hits.len() > limit;
    hits.truncate(limit);
    let next_cursor = has_more.then_some(SearchCursor::Offset {
        offset: offset + hits.len(),
    });
    SearchResultBatch {
        query_id: query.query_id,
        hits,
        next_cursor,
        finished: !has_more,
    }
}

fn regex_scan_sql(
    connection: &Connection,
    query: &SearchQuery,
    filters: &ResolvedFilters<'_>,
) -> SearchResult<(String, Vec<Value>)> {
    let no_terms = TextPredicates::none();
    let start = ScanStart::choose(connection, query, &no_terms, filters)?;
    let mut values = Vec::new();
    let mut sql = format!(
        "SELECT f.path, f.display_name, f.kind, f.size, f.modified_ms,
                f.accessed_ms, f.created_ms, f.tags
         FROM {}",
        newest_first(&start)
    );
    start.append_conditions(&mut sql, &mut values, query, &no_terms, filters);
    Ok((sql, values))
}

/// 凑满一页就停的扫描：要看整张表时按修改时间从新到旧走，头一页往往看几百行就够了。
fn newest_first(start: &ScanStart) -> &'static str {
    match start {
        ScanStart::Table => "files f INDEXED BY files_visible_modified_name",
        ScanStart::ScopeRows(_) | ScanStart::NameIndex | ScanStart::TaggedRows => start.source(),
    }
}

fn preview_columns(query: &SearchQuery, text: &TextPredicates) -> (&'static str, &'static str) {
    if query.text_scope == SearchTextScope::NameAndContent && !text.is_empty() {
        (
            "file_search_snippets.preview",
            " LEFT JOIN file_search_snippets ON file_search_snippets.file_rowid = f.rowid",
        )
    } else {
        ("NULL", "")
    }
}

/// 从定格的 `position` 起凑一页。定格之后文件可能被删除或隐藏，回表时带上可见性
/// 条件，查不到的跳过、继续往后取。返回这一页和下一页的起点。
fn ranked_page(
    connection: &Connection,
    query: &SearchQuery,
    terms: &SearchTerms,
    text: &TextPredicates,
    found: &FoundRows,
    mut position: usize,
    limit: usize,
) -> SearchResult<(Vec<SearchHit>, usize)> {
    let (preview_projection, preview_join) = preview_columns(query, text);
    let rows = &found.rows;
    let mut hits = Vec::with_capacity(limit);
    while hits.len() < limit && position < rows.len() {
        let chunk = &rows[position..rows.len().min(position + limit - hits.len())];
        let placeholders = vec!["?"; chunk.len()].join(", ");
        // NOT INDEXED：可见性条件会让规划器改走 (observation_state, …) 索引，
        // 把全部可见文件扫一遍再比 rowid；这里只要按主键取这几行。
        let sql = format!(
            "SELECT f.rowid, {HIT_COLUMNS}, {preview_projection}
             FROM files f NOT INDEXED{preview_join}
             WHERE f.rowid IN ({placeholders}) AND {QUERY_VISIBLE_PREDICATE}"
        );
        let mut statement = connection.prepare(&sql)?;
        let mut visible = statement
            .query_map(params_from_iter(chunk.iter().map(|row| row.rowid)), |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    hit_from_row(row, 1, query, terms, 0.0)?,
                ))
            })?
            .collect::<Result<HashMap<_, _>, _>>()?;
        hits.extend(chunk.iter().filter_map(|row| {
            visible.remove(&row.rowid).map(|hit| SearchHit {
                rank: row.rank,
                match_source: match found.only_similar {
                    true => MatchSource::SimilarName,
                    false => hit.match_source,
                },
                ..hit
            })
        }));
        position += chunk.len();
    }
    Ok((hits, position))
}

/// 没有词时按修改时间从新到旧扫描，凑满一页即停；范围小或者按标签找时行不多，取出来再排。
fn metadata_sql(
    connection: &Connection,
    query: &SearchQuery,
    text: &TextPredicates,
    filters: &ResolvedFilters<'_>,
    limit: usize,
    offset: usize,
) -> SearchResult<(String, Vec<Value>)> {
    let (preview_projection, preview_join) = preview_columns(query, text);
    let start = ScanStart::choose(connection, query, text, filters)?;
    let source = newest_first(&start);
    let mut values = Vec::new();
    let mut sql = format!("SELECT {HIT_COLUMNS}, {preview_projection} FROM {source}{preview_join}");
    start.append_conditions(&mut sql, &mut values, query, text, filters);
    sql.push_str(" ORDER BY f.modified_ms DESC, f.display_name ASC LIMIT ? OFFSET ?");
    values.push(Value::Integer(limit as i64));
    values.push(Value::Integer(offset as i64));
    Ok((sql, values))
}

/// 从第 `first_column` 列起按 `HIT_COLUMNS` 加预览列的顺序读一条命中。
fn hit_from_row(
    row: &rusqlite::Row<'_>,
    first_column: usize,
    query: &SearchQuery,
    terms: &SearchTerms,
    rank: f64,
) -> rusqlite::Result<SearchHit> {
    let path_bytes: Vec<u8> = row.get(first_column)?;
    let display_name: String = row.get(first_column + 1)?;
    let kind = SearchFileKind::from_storage_value(row.get_ref(first_column + 2)?.as_str()?);
    let search_name: String = row.get(first_column + 7)?;
    let tags: Option<String> = row.get(first_column + 8)?;
    let preview: Option<String> = row.get(first_column + 9)?;
    let match_source = match_source_for_hit(query.text_scope, terms, &search_name);
    let snippet = match (match_source, preview) {
        (MatchSource::Content, Some(preview)) => {
            content_snippet_from_preview(&search_name, &preview, terms)
        }
        _ => None,
    };
    Ok(SearchHit {
        path: path_from_storage_bytes(path_bytes),
        display_name,
        kind,
        size: row.get::<_, i64>(first_column + 3)? as u64,
        modified_ms: row.get(first_column + 4)?,
        accessed_ms: row.get(first_column + 5)?,
        created_ms: row.get(first_column + 6)?,
        rank,
        snippet,
        match_source,
        tags: tags.as_deref().map(tags_from_storage).unwrap_or_default(),
    })
}

fn append_scope_filter(sql: &mut String, values: &mut Vec<Value>, query: &SearchQuery) {
    let SearchScope::Directory(directory) = &query.scope else {
        return;
    };
    if query.recursive {
        sql.push_str(" AND ");
        append_descendant_path_range(sql, values, "f.path", &recursive_storage_range(directory));
    } else {
        sql.push_str(" AND f.parent_path = ?");
        values.push(Value::Blob(path_to_storage(directory)));
    }
}

/// 在某个文件夹里搜只要它下面的条目，不含它自己（它自己也有一行），和逐个读目录的回退一致。
fn append_descendant_path_range(
    sql: &mut String,
    values: &mut Vec<Value>,
    column: &str,
    range: &RecursiveStorageRange,
) {
    sql.push('(');
    sql.push_str(column);
    sql.push_str(" >= ? AND ");
    sql.push_str(column);
    sql.push_str(" < ?)");
    values.push(Value::Blob(range.descendant_lower.clone()));
    values.push(Value::Blob(range.descendant_upper.clone()));
}

/// 所有词都在规范化名称里（或是它的拼音）→ 名称命中；否则至少有一个词只在内容里。
fn match_source_for_hit(
    text_scope: SearchTextScope,
    terms: &SearchTerms,
    search_name: &str,
) -> MatchSource {
    if terms.is_empty() {
        return MatchSource::Metadata;
    }
    if text_scope == SearchTextScope::NameOnly || terms.find_name(search_name) {
        MatchSource::Name
    } else {
        MatchSource::Content
    }
}

/// 只为不在名称里的词在预览里按内容规则定位；命中位置在预览之外时没有摘要。
fn content_snippet_from_preview(
    search_name: &str,
    preview: &str,
    terms: &SearchTerms,
) -> Option<String> {
    let normalized = collapse_preview_whitespace(preview)?;
    let match_character_index = terms
        .iter()
        .filter(|term| !term_finds_name(term, search_name))
        .find_map(|term| locate_content_term(&normalized, term))?;
    Some(snippet_around_character(&normalized, match_character_index))
}

fn collapse_preview_whitespace(preview: &str) -> Option<String> {
    let mut normalized = String::with_capacity(preview.len());
    let mut pending_space = false;
    for character in preview.chars() {
        if character.is_whitespace() || character.is_control() {
            pending_space = !normalized.is_empty();
            continue;
        }
        if pending_space {
            normalized.push(' ');
            pending_space = false;
        }
        normalized.push(character);
    }
    if normalized.is_empty() {
        return None;
    }
    Some(normalized)
}

fn snippet_around_character(content: &str, match_character_index: usize) -> String {
    let characters = content.chars().collect::<Vec<_>>();
    if characters.len() <= SEARCH_SNIPPET_CHARACTER_LIMIT {
        return content.to_owned();
    }

    let mut start = match_character_index
        .min(characters.len().saturating_sub(1))
        .saturating_sub(60);
    let prefix_characters = usize::from(start > 0) * 3;
    let mut end = (start
        + SEARCH_SNIPPET_CHARACTER_LIMIT
            .saturating_sub(prefix_characters)
            .saturating_sub(3))
    .min(characters.len());
    if end == characters.len() {
        start = characters
            .len()
            .saturating_sub(SEARCH_SNIPPET_CHARACTER_LIMIT.saturating_sub(3));
        end = characters.len();
    }

    let mut snippet = String::new();
    if start > 0 {
        snippet.push_str("...");
    }
    snippet.extend(characters[start..end].iter());
    if end < characters.len() {
        snippet.push_str("...");
    }
    snippet
}
