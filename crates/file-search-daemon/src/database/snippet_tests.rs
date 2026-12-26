//! 正文里命中时附的那一小段字。

use std::path::Path;

use crate::database::SearchDatabase;
use crate::model::{MatchSource, SearchQuery, SearchTextScope};
use crate::query_state::QueryState;

use super::indexed_file;

#[test]
fn search_hits_expose_only_content_snippets() {
    let database = SearchDatabase::in_memory().unwrap();
    database
        .upsert_file(&indexed_file(
            "/tmp/alpha-beta-name.txt",
            "alpha-beta-name.txt",
            "other content",
        ))
        .unwrap();
    database
        .upsert_file(&indexed_file(
            "/tmp/content-match.txt",
            "content-match.txt",
            "prefix alpha\nneedle <tag> suffix",
        ))
        .unwrap();
    database
        .upsert_file(&indexed_file(
            "/tmp/alpha-mixed.txt",
            "alpha-mixed.txt",
            "beta body",
        ))
        .unwrap();

    let name_hit = database
        .search(
            &SearchQuery::global(1, "alpha beta"),
            &QueryState::default(),
        )
        .unwrap()
        .hits
        .into_iter()
        .find(|hit| hit.path == Path::new("/tmp/alpha-beta-name.txt"))
        .unwrap();
    assert_eq!(name_hit.match_source, MatchSource::Name);
    assert!(name_hit.snippet.is_none());

    let content_hit = database
        .search(&SearchQuery::global(2, "needle"), &QueryState::default())
        .unwrap()
        .hits
        .into_iter()
        .find(|hit| hit.path == Path::new("/tmp/content-match.txt"))
        .unwrap();
    assert_eq!(content_hit.match_source, MatchSource::Content);
    let snippet = content_hit.snippet.unwrap();
    assert!(snippet.contains("needle"));
    assert!(!snippet.chars().any(char::is_control));
    assert!(snippet.chars().count() <= 240);

    let mixed_hit = database
        .search(
            &SearchQuery::global(3, "alpha beta"),
            &QueryState::default(),
        )
        .unwrap()
        .hits
        .into_iter()
        .find(|hit| hit.path == Path::new("/tmp/alpha-mixed.txt"))
        .unwrap();
    assert_eq!(mixed_hit.match_source, MatchSource::Content);
    assert!(mixed_hit
        .snippet
        .as_deref()
        .is_some_and(|snippet| snippet.contains("beta")));

    let metadata_hit = database
        .search(&SearchQuery::global(4, ""), &QueryState::default())
        .unwrap()
        .hits
        .into_iter()
        .find(|hit| hit.path == Path::new("/tmp/content-match.txt"))
        .unwrap();
    assert_eq!(metadata_hit.match_source, MatchSource::Metadata);
    assert!(metadata_hit.snippet.is_none());
}

#[test]
fn content_hit_outside_bounded_preview_has_no_snippet() {
    let database = SearchDatabase::in_memory().unwrap();
    let content = format!("{}deepneedle", "prefix ".repeat(200));
    database
        .upsert_file(&indexed_file(
            "/tmp/deep-content.txt",
            "deep-content.txt",
            &content,
        ))
        .unwrap();

    let hit = database
        .search(
            &SearchQuery::global(1, "deepneedle"),
            &QueryState::default(),
        )
        .unwrap()
        .hits
        .into_iter()
        .find(|hit| hit.path == Path::new("/tmp/deep-content.txt"))
        .unwrap();
    assert_eq!(hit.match_source, MatchSource::Content);
    assert!(hit.snippet.is_none());
    assert_eq!(
        database
            .connection
            .query_row(
                "SELECT length(preview) FROM file_search_snippets",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap(),
        1_024
    );
}

#[test]
fn preview_substrings_do_not_masquerade_as_fulltext_tokens() {
    let database = SearchDatabase::in_memory().unwrap();
    let content = format!("cart {} art", "filler ".repeat(200));
    database
        .upsert_file(&indexed_file(
            "/tmp/token-boundary.txt",
            "token-boundary.txt",
            &content,
        ))
        .unwrap();

    let hit = database
        .search(&SearchQuery::global(1, "art"), &QueryState::default())
        .unwrap()
        .hits
        .into_iter()
        .find(|hit| hit.path == Path::new("/tmp/token-boundary.txt"))
        .unwrap();
    assert_eq!(hit.match_source, MatchSource::Content);
    assert!(hit.snippet.is_none());
}

#[test]
fn fulltext_replacement_and_scope_delete_keep_snippets_aligned() {
    let database = SearchDatabase::in_memory().unwrap();
    database
        .upsert_file(&indexed_file(
            "/tmp/replaced.txt",
            "replaced.txt",
            "legacytoken body",
        ))
        .unwrap();
    database
        .upsert_file(&indexed_file(
            "/tmp/replaced.txt",
            "replaced.txt",
            "replacementtoken body",
        ))
        .unwrap();

    assert_eq!(
        database
            .connection
            .query_row(
                "SELECT COUNT(*) FROM file_search_fts WHERE file_search_fts MATCH 'legacytoken'",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap(),
        0
    );
    assert_eq!(
        database
            .connection
            .query_row(
                "SELECT COUNT(*) FROM file_search_fts WHERE file_search_fts MATCH 'replacementtoken'",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap(),
        1
    );
    assert_eq!(
        database
            .connection
            .query_row("SELECT preview FROM file_search_snippets", [], |row| row
                .get::<_, String>(
                0
            ),)
            .unwrap(),
        "replacementtoken body"
    );

    database
        .delete_scope(Path::new("/tmp/replaced.txt"), &[])
        .unwrap();
    for table in ["files", "file_search_fts", "file_search_snippets"] {
        assert_eq!(
            database
                .connection
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                    row.get::<_, i64>(0)
                })
                .unwrap(),
            0,
            "table {table}"
        );
    }
}

#[test]
fn snippets_follow_the_same_name_rule_as_match_sources() {
    let database = SearchDatabase::in_memory().unwrap();
    for (path, name, content) in [
        ("/tmp/name.txt", "ALPHA-beta-name.txt", "unrelated content"),
        ("/tmp/content.txt", "content.txt", "alpha BETA body"),
        ("/tmp/mixed.txt", "alpha-mixed.txt", "BETA body"),
        ("/tmp/umlaut.txt", "Ärger.md", "unrelated"),
    ] {
        database
            .upsert_file(&indexed_file(path, name, content))
            .unwrap();
    }

    let batch = database
        .search(
            &SearchQuery::global(1, "alpha beta"),
            &QueryState::default(),
        )
        .unwrap();
    for (path, expected_source) in [
        (Path::new("/tmp/name.txt"), MatchSource::Name),
        (Path::new("/tmp/content.txt"), MatchSource::Content),
        (Path::new("/tmp/mixed.txt"), MatchSource::Content),
    ] {
        let hit = batch.hits.iter().find(|hit| hit.path == path).unwrap();
        assert_eq!(hit.match_source, expected_source);
        assert_eq!(
            hit.snippet.is_some(),
            expected_source == MatchSource::Content
        );
    }

    // 旧实现用 SQLite lower()（只折叠 ASCII）判名称，"Ärger" 会被误标成内容命中。
    let umlaut = database
        .search(&SearchQuery::global(2, "ärger"), &QueryState::default())
        .unwrap();
    assert_eq!(umlaut.hits.len(), 1);
    assert_eq!(umlaut.hits[0].match_source, MatchSource::Name);
    assert!(umlaut.hits[0].snippet.is_none());

    let mut name_only_query = SearchQuery::global(3, "alpha BETA");
    name_only_query.text_scope = SearchTextScope::NameOnly;
    let batch = database
        .search(&name_only_query, &QueryState::default())
        .unwrap();
    assert_eq!(batch.hits.len(), 1);
    assert_eq!(batch.hits[0].path, Path::new("/tmp/name.txt"));
    assert_eq!(batch.hits[0].match_source, MatchSource::Name);
    assert!(batch.hits[0].snippet.is_none());
}
