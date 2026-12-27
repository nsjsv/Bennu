//! 全文索引帮不上（没有够 3 个字的词）时，候选从哪些行开始比。
//!
//! 不交给 SQLite 挑：带可见性条件时它总从 (observation_state, …) 索引出发，把全部
//! 可见文件过一遍再比范围和名字。2026-12-03 用户主机 53 万行：1559 条的小文件夹也要 33–45 ms，
//! 家目录 450–527 ms；全局逐行比短词读的是整张 189 MB 的 `files`，每次 250 ms。

use file_search::filter_semantics::ResolvedFilters;
use rusqlite::types::Value;
use rusqlite::{params, Connection};

use super::candidates::{TermCondition, TextPredicates};
use super::{append_descendant_path_range, append_scope_filter, QUERY_VISIBLE_PREDICATE};
use crate::database::{recursive_storage_range, RecursiveStorageRange};
use crate::error::SearchResult;
use crate::model::{SearchQuery, SearchScope};

/// 范围里不到这么多条时按范围取行：取一行约 0.5 µs，5 万条约 25 ms，不比翻名字索引（约 35 ms，
/// 再加命中的回表）慢。数到这么多就停，数一次 2–4 ms。
const SCOPE_ROWS_LIMIT: i64 = 50_000;

pub(super) enum ScanStart {
    /// 搜索范围（文件夹）下的行：按路径区间取出来逐条比。
    ScopeRows(RecursiveStorageRange),
    /// 名字索引（只含可见文件的规范化名字）：短词在索引上比，对上了才回表看范围和过滤条件。
    NameIndex,
    /// 要带着某个标签：只有带标签的行，整台机器通常也就几百个。
    TaggedRows,
    /// 整张表，按行号从头读到尾：每一行都是候选，或者只有一个字母——多半名字里都有，按哪个索引的顺序
    /// 回表都要东翻西找，更慢（53 万行里 39 万行对上时 360 ms 对 136 ms）。
    Table,
}

impl ScanStart {
    pub(super) fn choose(
        connection: &Connection,
        query: &SearchQuery,
        text: &TextPredicates,
        filters: &ResolvedFilters<'_>,
    ) -> SearchResult<Self> {
        if filters.finds_only_tagged() {
            return Ok(Self::TaggedRows);
        }
        if let SearchScope::Directory(directory) = &query.scope {
            let range = recursive_storage_range(directory);
            let rows: i64 = connection
                .prepare_cached(
                    "SELECT count(*) FROM (
                        SELECT 1 FROM files WHERE path >= ? AND path < ? LIMIT ?
                     )",
                )?
                .query_row(
                    params![
                        range.descendant_lower,
                        range.descendant_upper,
                        SCOPE_ROWS_LIMIT
                    ],
                    |row| row.get(0),
                )?;
            if rows < SCOPE_ROWS_LIMIT {
                return Ok(Self::ScopeRows(range));
            }
        }
        Ok(
            if text.short_terms.iter().all(TermCondition::is_one_letter) {
                Self::Table
            } else {
                Self::NameIndex
            },
        )
    }

    /// 接在 FROM 后面的那一截。不写明从哪个索引出发，SQLite 又会改从可见性索引开始。
    pub(super) fn source(&self) -> &'static str {
        match self {
            Self::ScopeRows(_) | Self::Table => "files f NOT INDEXED",
            Self::NameIndex => "files f INDEXED BY files_visible_search_name",
            Self::TaggedRows => "files f INDEXED BY files_tagged",
        }
    }

    pub(super) fn append_conditions(
        &self,
        sql: &mut String,
        values: &mut Vec<Value>,
        query: &SearchQuery,
        text: &TextPredicates,
        filters: &ResolvedFilters<'_>,
    ) {
        sql.push_str(" WHERE ");
        if let Self::ScopeRows(range) = self {
            sql.push_str("f.rowid IN (SELECT rowid FROM files WHERE ");
            append_descendant_path_range(sql, values, "path", range);
            sql.push_str(") AND ");
        }
        sql.push_str(QUERY_VISIBLE_PREDICATE);
        // 范围逐行再看一遍：不递归时只要直接子项；不从范围出发时这是第一次看范围。
        append_scope_filter(sql, values, query);
        text.append_short_term_sql(sql, values);
        filters.append_sql(sql, values);
    }
}

#[cfg(test)]
#[path = "scan_start_tests.rs"]
mod tests;
