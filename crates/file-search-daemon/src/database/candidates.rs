//! 有搜索词的查询先取出全部候选，再排：词怎么落到 SQL、候选从哪些语句来、按相关度打分。

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use file_search::filter_semantics::ResolvedFilters;
use rusqlite::functions::FunctionFlags;
use rusqlite::types::Value;
use rusqlite::{params_from_iter, Connection, Row};

use crate::error::SearchResult;
use crate::model::{SearchQuery, SearchScope, SearchTextScope};
use crate::ranking::{Ranker, RankingFacts};
use crate::result_snapshots::SnapshotRow;
use crate::text_matching::{
    content_term_tokens, fts_phrase, may_be_pinyin, name_term_tokens, term_finds_name, SearchTerms,
};

use super::scan_start::ScanStart;
use super::{append_scope_filter, QUERY_VISIBLE_PREDICATE};

/// 查询词按 `text_matching` 的规则落到 SQL：够 3 个字的词进 FTS 表达式（名称 trigram
/// 短语，`NameAndContent` 时或上内容短语）；不满 3 个字的词作为附加条件，名称直接在
/// 规范化名称上找子串。
pub(super) struct TextPredicates {
    pub(super) match_expression: Option<String>,
    pub(super) short_terms: Vec<TermCondition>,
    /// 名字里有没有某个短词的 SQL 条件，词是它唯一的参数。
    name_has_term: &'static str,
    /// 有的词能当拼音时是全部的词，不然是空的：拼音对上的名字全文索引查不到，另走一句。
    spelled_terms: Vec<TermCondition>,
}

#[derive(Clone)]
pub(super) struct TermCondition {
    term: String,
    content_expression: Option<String>,
}

impl TextPredicates {
    pub(super) fn new(terms: &SearchTerms, text_scope: SearchTextScope) -> Self {
        let mut phrases = Vec::new();
        let mut short_terms = Vec::new();
        let mut spelled_terms = Vec::new();
        for term in terms.iter() {
            let condition = TermCondition {
                term: term.to_owned(),
                content_expression: match text_scope {
                    SearchTextScope::NameAndContent => content_term_tokens(term)
                        .map(|tokens| format!("content : {}", fts_phrase(&tokens))),
                    SearchTextScope::NameOnly => None,
                },
            };
            spelled_terms.push(condition.clone());
            match name_term_tokens(term) {
                Some(tokens) => {
                    let name_expression = format!("name : {}", fts_phrase(&tokens));
                    phrases.push(match condition.content_expression {
                        Some(content_expression) => {
                            format!("({name_expression} OR {content_expression})")
                        }
                        None => name_expression,
                    });
                }
                None => short_terms.push(condition),
            }
        }
        if !terms.iter().any(may_be_pinyin) {
            spelled_terms.clear();
        }
        Self {
            match_expression: (!phrases.is_empty()).then(|| phrases.join(" AND ")),
            short_terms,
            name_has_term: "instr(f.search_name, ?) > 0",
            spelled_terms,
        }
    }

    pub(super) fn none() -> Self {
        Self::new(&SearchTerms::parse(""), SearchTextScope::NameOnly)
    }

    /// 每个词的字母按先后都在名字里：名字差不多的都过得了这一关，过不了的不用打分。
    pub(super) fn letters_in_order(terms: &SearchTerms) -> Self {
        Self {
            match_expression: None,
            short_terms: terms
                .iter()
                .map(|term| TermCondition {
                    term: term.to_owned(),
                    content_expression: None,
                })
                .collect(),
            name_has_term: "letters_in_order(f.search_name, ?)",
            spelled_terms: Vec::new(),
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.match_expression.is_none() && self.short_terms.is_empty()
    }

    pub(super) fn append_short_term_sql(&self, sql: &mut String, values: &mut Vec<Value>) {
        for condition in &self.short_terms {
            condition.append_sql(self.name_has_term, sql, values);
        }
    }
}

impl TermCondition {
    pub(super) fn is_one_letter(&self) -> bool {
        self.term.len() == 1
    }

    fn append_sql(&self, name_condition: &str, sql: &mut String, values: &mut Vec<Value>) {
        sql.push_str(" AND (");
        sql.push_str(name_condition);
        values.push(Value::Text(self.term.clone()));
        if let Some(content_expression) = &self.content_expression {
            sql.push_str(
                " OR f.rowid IN (
                    SELECT rowid FROM file_search_fts WHERE file_search_fts MATCH ?
                 )",
            );
            values.push(Value::Text(content_expression.clone()));
        }
        sql.push(')');
    }
}

/// 给连接加上比对名字的 SQL 函数：按名字规则（含拼音），和只看字母先后。
pub(in crate::database) fn register_name_search(connection: &Connection) -> rusqlite::Result<()> {
    connection.create_scalar_function(
        "term_finds_name",
        2,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |arguments| {
            let term = arguments.get_raw(0).as_str()?;
            let search_name = arguments.get_raw(1).as_str()?;
            Ok(term_finds_name(term, search_name))
        },
    )?;
    connection.create_scalar_function(
        "letters_in_order",
        2,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |arguments| {
            let mut rest = arguments.get_raw(0).as_str()?;
            let term = arguments.get_raw(1).as_str()?;
            Ok(term.chars().all(|letter| match rest.find(letter) {
                Some(at) => {
                    rest = &rest[at + letter.len_utf8()..];
                    true
                }
                None => false,
            }))
        },
    )
}

/// 排序要用的候选列，顺序固定：rowid、只算正文的 bm25（没有全文表达式时为 NULL）、
/// display_name、search_name、path、modified_ms、kind、size。
const CANDIDATE_COLUMNS: &str =
    "f.display_name, f.search_name, f.path, f.modified_ms, f.kind, f.size";

/// 字面上对得上的全部候选，不在 SQL 里排序（见 `ranked_rows`）。有够 3 个字的词时由 FTS 驱动；
/// 没有时从哪些行开始见 `ScanStart`。
pub(super) fn candidate_sql(
    connection: &Connection,
    query: &SearchQuery,
    text: &TextPredicates,
    filters: &ResolvedFilters<'_>,
) -> SearchResult<(String, Vec<Value>)> {
    let Some(match_expression) = text.match_expression.as_ref() else {
        let start = ScanStart::choose(connection, query, text, filters)?;
        let mut values = Vec::new();
        let mut sql = format!(
            "SELECT f.rowid, NULL, {CANDIDATE_COLUMNS} FROM {}",
            start.source()
        );
        start.append_conditions(&mut sql, &mut values, query, text, filters);
        return Ok((sql, values));
    };
    let mut values = vec![Value::Text(match_expression.clone())];
    // 名字列权重为 0：名字匹配由排序档位决定，bm25 只衡量正文。
    // CROSS JOIN 让 SQLite 按书写顺序把 FTS MATCH 放在外层：可见性、范围、过滤条件
    // 都按主键回表逐条判断。交给规划器时，带可见性条件它可能改从 files 的可见性
    // 索引出发、对每个文件单独跑一次 MATCH，36 万文件的索引上一次搜索从几毫秒变成
    // 一分钟（规划器版本不同选法也不同，不能指望它）。
    let mut sql = format!(
        "SELECT f.rowid, bm25(file_search_fts, 0.0, 1.0), {CANDIDATE_COLUMNS}
         FROM file_search_fts CROSS JOIN files f ON f.rowid = file_search_fts.rowid
         WHERE file_search_fts MATCH ? AND {QUERY_VISIBLE_PREDICATE}"
    );
    append_scope_filter(&mut sql, &mut values, query);
    text.append_short_term_sql(&mut sql, &mut values);
    filters.append_sql(&mut sql, &mut values);
    Ok((sql, values))
}

/// 名字里有汉字、按拼音也算时对得上的候选。索引只放带汉字的名字，比全部名字少得多。
pub(super) fn spelled_candidate_sql(
    query: &SearchQuery,
    text: &TextPredicates,
    filters: &ResolvedFilters<'_>,
) -> (String, Vec<Value>) {
    let mut values = Vec::new();
    let mut sql = format!(
        "SELECT f.rowid, NULL, {CANDIDATE_COLUMNS}
         FROM files f INDEXED BY files_visible_han_name
         WHERE f.search_name GLOB '*[一-鿿]*' AND {QUERY_VISIBLE_PREDICATE}"
    );
    append_scope_filter(&mut sql, &mut values, query);
    for condition in &text.spelled_terms {
        condition.append_sql("term_finds_name(?, f.search_name)", &mut sql, &mut values);
    }
    filters.append_sql(&mut sql, &mut values);
    (sql, values)
}

/// 逐条看全部候选，每行只来一次，列的顺序见 `CANDIDATE_COLUMNS`。
pub(super) fn each_candidate(
    connection: &Connection,
    query: &SearchQuery,
    text: &TextPredicates,
    filters: &ResolvedFilters<'_>,
    mut visit: impl FnMut(&Row<'_>) -> rusqlite::Result<()>,
) -> SearchResult<()> {
    let (sql, values) = candidate_sql(connection, query, text, filters)?;
    let mut statement = connection.prepare(&sql)?;
    let mut rows = statement.query(params_from_iter(values))?;
    if text.spelled_terms.is_empty() {
        while let Some(row) = rows.next()? {
            visit(row)?;
        }
        return Ok(());
    }
    let mut literal = HashSet::new();
    while let Some(row) = rows.next()? {
        visit(row)?;
        let search_name = row.get_ref(3)?.as_str().map_err(rusqlite::Error::from)?;
        if !search_name.is_ascii() {
            literal.insert(row.get::<_, i64>(0)?);
        }
    }
    let (sql, values) = spelled_candidate_sql(query, text, filters);
    let mut statement = connection.prepare(&sql)?;
    let mut rows = statement.query(params_from_iter(values))?;
    while let Some(row) = rows.next()? {
        if !literal.contains(&row.get(0)?) {
            visit(row)?;
        }
    }
    Ok(())
}

/// 给全部候选打分，按相关度从高到低排，同分按 rowid 排，翻页顺序因此是确定的。
/// 排序在这里而不是 SQL 里做：全部命中都要排时，SQL 排序比读出来排慢一倍。
pub(super) fn ranked_rows(
    connection: &Connection,
    query: &SearchQuery,
    terms: &SearchTerms,
    text: &TextPredicates,
    filters: &ResolvedFilters<'_>,
    last_used: &HashMap<PathBuf, i64>,
) -> SearchResult<Vec<SnapshotRow>> {
    let short_term_content = short_term_content_scores(connection, text)?;
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64);
    let mut ranker = Ranker::new(terms, now_ms);
    let mut ranked = Vec::new();
    each_candidate(connection, query, text, filters, |row| {
        let rowid: i64 = row.get(0)?;
        let content_bm25: Option<f64> = row.get(1)?;
        let path = row.get_ref(4)?.as_blob()?;
        let rank = ranker.relevance(&RankingFacts {
            display_name: row.get_ref(2)?.as_str()?,
            search_name: row.get_ref(3)?.as_str()?,
            depth: depth_below_scope(query, path),
            modified_ms: row.get(5)?,
            last_used_ms: last_used.get(Path::new(OsStr::from_bytes(path))).copied(),
            content_bm25: content_bm25.or_else(|| short_term_content.get(&rowid).copied()),
        });
        ranked.push(SnapshotRow { rowid, rank });
        Ok(())
    })?;
    ranked.sort_unstable_by(|left, right| {
        right
            .rank
            .total_cmp(&left.rank)
            .then(left.rowid.cmp(&right.rowid))
    });
    Ok(ranked)
}

/// 只有短词时没有驱动查询的全文表达式，正文相关度要按每个短词的正文短语另查一次。
fn short_term_content_scores(
    connection: &Connection,
    text: &TextPredicates,
) -> SearchResult<HashMap<i64, f64>> {
    let mut scores = HashMap::new();
    if text.match_expression.is_some() {
        return Ok(scores);
    }
    for content_expression in text
        .short_terms
        .iter()
        .filter_map(|short_term| short_term.content_expression.as_ref())
    {
        let mut statement = connection.prepare_cached(
            "SELECT rowid, bm25(file_search_fts, 0.0, 1.0) FROM file_search_fts
             WHERE file_search_fts MATCH ?",
        )?;
        let term_scores = statement.query_map([content_expression], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, f64>(1)?))
        })?;
        for term_score in term_scores {
            let (rowid, score) = term_score?;
            *scores.entry(rowid).or_insert(0.0) += score;
        }
    }
    Ok(scores)
}

/// 相对搜索目录的层数，直接子项为 0；不递归时都算直接子项；全局搜索没有层数。
fn depth_below_scope(query: &SearchQuery, path: &[u8]) -> Option<usize> {
    let SearchScope::Directory(directory) = &query.scope else {
        return None;
    };
    // 候选都在这个文件夹下面，存的路径又没有多余的 `/`：数它后面的 `/` 就行，不必逐段拆开。范围是 `/`
    // 时中间那个 `/` 已经算在范围里了。
    let below = path.strip_prefix(directory.as_os_str().as_bytes())?;
    let below = below.strip_prefix(b"/").unwrap_or(below);
    Some(if query.recursive {
        memchr::memchr_iter(b'/', below).count()
    } else {
        0
    })
}
