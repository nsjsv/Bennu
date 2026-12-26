//! 词一条都没有对上时，找名字差不多的：全文索引帮不上，在名字索引上逐个比，字母先后都对的再打分。

use std::cmp::Reverse;

use file_search::filter_semantics::ResolvedFilters;
use file_search::similar_names::SimilarNames;
use rusqlite::{Connection, Row};

use crate::error::SearchResult;
use crate::model::SearchQuery;
use crate::result_snapshots::SnapshotRow;
use crate::text_matching::SearchTerms;

use super::candidates::{each_candidate, TextPredicates};

/// 逐条看名字差不多的，和它有多像；列的顺序见 `CANDIDATE_COLUMNS`。
pub(super) fn each_similar(
    connection: &Connection,
    query: &SearchQuery,
    terms: &SearchTerms,
    filters: &ResolvedFilters<'_>,
    mut visit: impl FnMut(&Row<'_>, u32) -> rusqlite::Result<()>,
) -> SearchResult<()> {
    let Some(mut names) = SimilarNames::new(terms) else {
        return Ok(());
    };
    let text = TextPredicates::letters_in_order(terms);
    each_candidate(connection, query, &text, filters, |row| {
        match names.score(row.get_ref(2)?.as_str()?) {
            Some(score) => visit(row, score),
            None => Ok(()),
        }
    })
}

/// 越像越前；一样像的，名字短的（多出来的字少）在前，再是新改过的。
pub(super) fn most_similar_rows(
    connection: &Connection,
    query: &SearchQuery,
    terms: &SearchTerms,
    filters: &ResolvedFilters<'_>,
) -> SearchResult<Vec<SnapshotRow>> {
    let mut similar = Vec::new();
    each_similar(connection, query, terms, filters, |row, score| {
        let rowid: i64 = row.get(0)?;
        let name_length = row.get_ref(2)?.as_str()?.len();
        let modified_ms: Option<i64> = row.get(5)?;
        similar.push((Reverse(score), name_length, Reverse(modified_ms), rowid));
        Ok(())
    })?;
    similar.sort_unstable();
    Ok(similar
        .into_iter()
        .map(|(Reverse(score), _, _, rowid)| SnapshotRow {
            rowid,
            rank: f64::from(score),
        })
        .collect())
}

#[cfg(test)]
#[path = "similar_search_tests.rs"]
mod tests;
