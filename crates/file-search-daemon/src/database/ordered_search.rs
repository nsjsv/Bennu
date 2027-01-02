//! 按字段排的结果顺序。要对全部命中排，所以第一页取出全部候选、排好后定格，翻页按位置
//! 取，与相关度共用定格。顺序规则与界面目录排序一致（见 `SearchOrder`）。

use std::cmp::Ordering;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

use file_core::{FileKind, TypeStanding};
use file_search::filter_semantics::ResolvedFilters;
use rusqlite::Connection;

use crate::error::SearchResult;
use crate::model::{
    SearchFileKind, SearchMatchMode, SearchQuery, SearchSortDirection, SearchSortField,
};
use crate::result_snapshots::SnapshotRow;
use crate::text_matching::SearchTerms;

use super::candidates::{each_candidate, TextPredicates};
use super::path_from_storage_bytes;
use super::similar_search::each_similar;

struct OrderedCandidate {
    rowid: i64,
    path: PathBuf,
    kind: SearchFileKind,
    size: i64,
    modified_ms: Option<i64>,
}

impl OrderedCandidate {
    fn name(&self) -> &[u8] {
        self.path
            .file_name()
            .map_or(self.path.as_os_str(), |name| name)
            .as_bytes()
    }

    fn location(&self) -> &[u8] {
        self.path
            .parent()
            .map_or(&[][..], |parent| parent.as_os_str().as_bytes())
    }
}

/// 按哪个字段排，见 `SearchOrder::Field`。
#[derive(Clone, Copy)]
pub(super) struct FieldOrder {
    pub(super) field: SearchSortField,
    pub(super) direction: SearchSortDirection,
    pub(super) directories_first: bool,
}

/// 全部命中按 `order` 排好的行。
pub(super) fn ordered_rows(
    connection: &Connection,
    query: &SearchQuery,
    text: &TextPredicates,
    filters: &ResolvedFilters<'_>,
    order: FieldOrder,
) -> SearchResult<Vec<SnapshotRow>> {
    let candidates = match query.match_mode {
        SearchMatchMode::Plain | SearchMatchMode::PlainOrSimilar => {
            plain_candidates(connection, query, text, filters)?
        }
        SearchMatchMode::Regex => regex_candidates(connection, query, filters)?,
    };
    Ok(rows_in_order(candidates, order))
}

/// 名字差不多的按 `order` 排好的行。
pub(super) fn ordered_similar_rows(
    connection: &Connection,
    query: &SearchQuery,
    terms: &SearchTerms,
    filters: &ResolvedFilters<'_>,
    order: FieldOrder,
) -> SearchResult<Vec<SnapshotRow>> {
    let mut candidates = Vec::new();
    each_similar(connection, query, terms, filters, |row, _| {
        candidates.push(candidate_from_row(row)?);
        Ok(())
    })?;
    Ok(rows_in_order(candidates, order))
}

/// 同序时按 rowid，翻页顺序因此是确定的。
fn rows_in_order(mut candidates: Vec<OrderedCandidate>, order: FieldOrder) -> Vec<SnapshotRow> {
    candidates.sort_unstable_by(|left, right| {
        compare_candidates(left, right, order).then(left.rowid.cmp(&right.rowid))
    });
    candidates
        .into_iter()
        .map(|candidate| SnapshotRow {
            rowid: candidate.rowid,
            rank: 0.0,
        })
        .collect()
}

fn plain_candidates(
    connection: &Connection,
    query: &SearchQuery,
    text: &TextPredicates,
    filters: &ResolvedFilters<'_>,
) -> SearchResult<Vec<OrderedCandidate>> {
    let mut candidates = Vec::new();
    each_candidate(connection, query, text, filters, |row| {
        candidates.push(candidate_from_row(row)?);
        Ok(())
    })?;
    Ok(candidates)
}

/// 正则不能走全文索引：按范围和过滤取出候选，再按名字过滤。
fn regex_candidates(
    connection: &Connection,
    query: &SearchQuery,
    filters: &ResolvedFilters<'_>,
) -> SearchResult<Vec<OrderedCandidate>> {
    let name_regex = query.match_mode.name_regex(&query.terms)?;
    let mut candidates = Vec::new();
    each_candidate(connection, query, &TextPredicates::none(), filters, |row| {
        if name_regex.is_match(row.get_ref(2)?.as_str()?) {
            candidates.push(candidate_from_row(row)?);
        }
        Ok(())
    })?;
    Ok(candidates)
}

/// 候选列的顺序见 `CANDIDATE_COLUMNS`：rowid、bm25、display_name、search_name、path、
/// modified_ms、kind、size。
fn candidate_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<OrderedCandidate> {
    Ok(OrderedCandidate {
        rowid: row.get(0)?,
        path: path_from_storage_bytes(row.get(4)?),
        modified_ms: row.get(5)?,
        kind: SearchFileKind::from_storage_value(row.get_ref(6)?.as_str()?),
        size: row.get(7)?,
    })
}

fn compare_candidates(
    left: &OrderedCandidate,
    right: &OrderedCandidate,
    order: FieldOrder,
) -> Ordering {
    if order.directories_first {
        let left_is_directory = left.kind == SearchFileKind::Directory;
        let right_is_directory = right.kind == SearchFileKind::Directory;
        if left_is_directory != right_is_directory {
            return right_is_directory.cmp(&left_is_directory);
        }
    }
    let by_name = || left.name().cmp(right.name());
    let ordering = match order.field {
        SearchSortField::Name => by_name(),
        SearchSortField::Location => left.location().cmp(right.location()).then_with(by_name),
        SearchSortField::Size => left.size.cmp(&right.size).then_with(by_name),
        SearchSortField::Kind => {
            let standing = |candidate: &OrderedCandidate| {
                TypeStanding::of(
                    file_kind(candidate.kind),
                    OsStr::from_bytes(candidate.name()),
                )
            };
            standing(left).cmp(&standing(right)).then_with(by_name)
        }
        SearchSortField::Modified => left.modified_ms.cmp(&right.modified_ms).then_with(by_name),
    };
    match order.direction {
        SearchSortDirection::Ascending => ordering,
        SearchSortDirection::Descending => ordering.reverse(),
    }
}

fn file_kind(kind: SearchFileKind) -> FileKind {
    match kind {
        SearchFileKind::Directory => FileKind::Directory,
        SearchFileKind::File => FileKind::File,
        SearchFileKind::Symlink => FileKind::Symlink,
        SearchFileKind::Other => FileKind::Other,
    }
}

#[cfg(test)]
#[path = "ordered_search_tests.rs"]
mod tests;
