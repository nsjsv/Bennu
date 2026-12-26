use std::path::PathBuf;

use crate::extractor::ExtractionStatus;
use crate::model::{
    MatchSource, SearchFileKind, SearchMatchMode, SearchOrder, SearchQuery, SearchScope,
    SearchSortDirection, SearchSortField,
};
use crate::query_state::QueryState;

use super::super::super::{
    EntryStageProgress, IndexedEntryStageState, IndexedFile, SearchDatabase,
};

fn indexed(path: &str, content: Option<&str>) -> IndexedFile {
    let path = PathBuf::from(path);
    IndexedFile {
        parent_path: path.parent().unwrap().to_path_buf(),
        display_name: path.file_name().unwrap().to_string_lossy().into_owned(),
        path,
        kind: SearchFileKind::File,
        size: 1,
        modified_ms: Some(1),
        accessed_ms: None,
        created_ms: None,
        mime_type: None,
        stage_state: IndexedEntryStageState {
            metadata: EntryStageProgress::Complete,
            content: EntryStageProgress::Complete,
        },
        content: content.map(str::to_owned),
        extraction_status: ExtractionStatus::Indexed,
        mtime_ns: Some(1),
        ctime_ns: Some(1),
        tags: Vec::new(),
    }
}

fn database() -> SearchDatabase {
    let database = SearchDatabase::in_memory().unwrap();
    for path in [
        "/home/a/con_fig.txt",
        "/home/a/config.toml",
        "/home/a/config",
        "/home/b/config",
        "/home/a/notes.txt",
    ] {
        database.upsert_file(&indexed(path, None)).unwrap();
    }
    database
}

fn confg() -> SearchQuery {
    SearchQuery {
        match_mode: SearchMatchMode::PlainOrSimilar,
        scope: SearchScope::Directory(PathBuf::from("/home/a")),
        ..SearchQuery::global(1, "confg")
    }
}

/// 一页一条翻到底。
fn found(database: &SearchDatabase, mut query: SearchQuery) -> Vec<(PathBuf, MatchSource)> {
    let query_state = QueryState::default();
    query.limit = 1;
    let mut found = Vec::new();
    loop {
        let page = database.search(&query, &query_state).unwrap();
        found.extend(
            page.hits
                .into_iter()
                .map(|hit| (hit.path, hit.match_source)),
        );
        query.cursor = page.next_cursor;
        if query.cursor.is_none() {
            return found;
        }
    }
}

fn similar(paths: &[&str]) -> Vec<(PathBuf, MatchSource)> {
    paths
        .iter()
        .map(|path| (PathBuf::from(path), MatchSource::SimilarName))
        .collect()
}

/// 名字、正文都没有时给名字差不多的，最像的在前，范围照旧；没说要猜的不猜。
#[test]
fn similar_names_are_given_when_nothing_matches() {
    let database = database();
    assert_eq!(
        found(&database, confg()),
        similar(&[
            "/home/a/config",
            "/home/a/config.toml",
            "/home/a/con_fig.txt"
        ])
    );
    let plain = SearchQuery {
        match_mode: SearchMatchMode::Plain,
        ..confg()
    };
    assert!(found(&database, plain).is_empty());
}

/// 正文里有就只要正文的那一条。
#[test]
fn a_content_match_leaves_no_room_for_similar_names() {
    let database = database();
    let notes = indexed("/home/a/notes.txt", Some("the confg typo"));
    database.upsert_file(&notes).unwrap();
    assert_eq!(
        found(&database, confg()),
        [(notes.path, MatchSource::Content)]
    );
}

/// 点了表头：差不多的也按那一列排。
#[test]
fn similar_names_follow_the_chosen_order() {
    let order = SearchOrder::Field {
        field: SearchSortField::Name,
        direction: SearchSortDirection::Descending,
        directories_first: true,
    };
    assert_eq!(
        found(&database(), SearchQuery { order, ..confg() }),
        similar(&[
            "/home/a/config.toml",
            "/home/a/config",
            "/home/a/con_fig.txt"
        ])
    );
}
