#[path = "filter_tests.rs"]
mod filter_tests;
#[path = "inaccessible_tests.rs"]
mod inaccessible_tests;
#[path = "regex_tests.rs"]
mod regex_tests;
#[path = "snippet_tests.rs"]
mod snippet_tests;

use file_search::mime::NameType;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use rusqlite::ErrorCode;
use tempfile::tempdir;

use crate::extractor::ExtractionStatus;
use crate::model::{MatchSource, SearchFileKind, SearchQuery, SearchScope, SearchTextScope};
use crate::query_state::QueryState;

use super::{
    DirectorySignature, DirectorySnapshot, EntryObservationState, EntryStageProgress,
    FileSignature, IndexedEntryStageState, IndexedFile, ObservedFile, SearchDatabase,
    READER_PAGE_CACHE_KIB, WAL_AUTOCHECKPOINT_PAGES, WRITER_PAGE_CACHE_KIB,
};

#[test]
fn searches_file_name_and_content() {
    let database = SearchDatabase::in_memory().unwrap();
    database
        .upsert_file(&indexed_file("/tmp/notes.txt", "notes.txt", "alpha body"))
        .unwrap();
    database
        .upsert_file(&indexed_file(
            "/tmp/report.txt",
            "report.txt",
            "quarterly alpha",
        ))
        .unwrap();

    let batch = database
        .search(&SearchQuery::global(1, "alpha"), &QueryState::default())
        .unwrap();

    assert_eq!(batch.hits.len(), 2);
    assert!(batch.finished);
}

#[test]
fn name_only_search_excludes_content_matches_and_marks_name_hits() {
    let database = SearchDatabase::in_memory().unwrap();
    database
        .upsert_file(&indexed_file(
            "/tmp/needle.txt",
            "needle.txt",
            "unrelated body",
        ))
        .unwrap();
    database
        .upsert_file(&indexed_file(
            "/tmp/report.txt",
            "report.txt",
            "needle in content",
        ))
        .unwrap();
    let mut query = SearchQuery::global(1, "needle");
    query.text_scope = SearchTextScope::NameOnly;

    let batch = database.search(&query, &QueryState::default()).unwrap();

    assert_eq!(batch.hits.len(), 1);
    assert_eq!(batch.hits[0].path, Path::new("/tmp/needle.txt"));
    assert_eq!(batch.hits[0].match_source, MatchSource::Name);
    assert!(batch.hits[0].snippet.is_none());
}

/// The FTS MATCH must be the outer loop. Any other order makes SQLite probe the
/// full-text index once per file row (`INDEX 0:=M…`), which turns a 3 ms search
/// into a minute on a 360 000-file index.
fn assert_full_text_drives_the_plan(plan: &[String]) {
    assert!(
        plan.first()
            .is_some_and(|step| step.starts_with("SCAN file_search_fts VIRTUAL TABLE")),
        "the full-text match does not drive the query: {plan:#?}"
    );
    assert!(
        !plan
            .iter()
            .any(|step| step.contains("file_search_fts VIRTUAL TABLE INDEX 0:=")),
        "the full-text index is probed once per file row: {plan:#?}"
    );
}

#[test]
fn full_text_match_drives_every_scope_and_text_scope() {
    let database = SearchDatabase::in_memory().unwrap();
    database
        .upsert_file(&indexed_file(
            "/workspace/notes/needle.txt",
            "needle.txt",
            "needle in content",
        ))
        .unwrap();
    let mut hidden = indexed_file("/workspace/gone.txt", "needle-gone.txt", "needle");
    database.upsert_file(&hidden).unwrap();
    hidden.content = None;
    hidden.extraction_status = ExtractionStatus::ReadFailed {
        message: "permission denied".to_owned(),
    };

    for hidden_rows in [false, true] {
        if hidden_rows {
            database.upsert_inaccessible_file(&hidden).unwrap();
        }
        for scope in [
            SearchScope::Global,
            SearchScope::Directory(PathBuf::from("/workspace")),
        ] {
            for recursive in [true, false] {
                for text_scope in [SearchTextScope::NameOnly, SearchTextScope::NameAndContent] {
                    // 表头排序与相关度用同一条候选语句，只看这一条。
                    let mut query = SearchQuery::global(1, "needle");
                    query.scope = scope.clone();
                    query.recursive = recursive;
                    query.text_scope = text_scope;
                    assert_full_text_drives_the_plan(&database.search_plan(&query).unwrap());
                }
            }
        }
    }
}

#[test]
fn ranked_pages_stay_consistent_without_temporary_sorting() {
    fn assert_ranked_candidate_plan(plan: &[String]) {
        assert_full_text_drives_the_plan(plan);
        assert!(
            !plan.iter().any(|step| step.contains("USE TEMP B-TREE")),
            "the ranked snapshot query sorted in a temporary b-tree: {plan:#?}"
        );
    }

    fn searched_paths(database: &SearchDatabase, page_size: usize) -> Vec<PathBuf> {
        let mut query = SearchQuery::global(1, "needle");
        query.limit = page_size;
        let query_state = QueryState::default();
        let mut paths = Vec::new();
        loop {
            let batch = database.search(&query, &query_state).unwrap();
            paths.extend(batch.hits.into_iter().map(|hit| hit.path));
            let Some(cursor) = batch.next_cursor else {
                break;
            };
            query.cursor = Some(cursor);
        }
        paths
    }

    let database = SearchDatabase::in_memory().unwrap();
    for (path, name, content) in [
        ("/tmp/name.txt", "needle-name.txt", "brief body"),
        ("/tmp/dense.txt", "dense.txt", "needle needle needle"),
        (
            "/tmp/long.txt",
            "long.txt",
            "needle with a substantially longer document body for ranking",
        ),
        ("/tmp/tie-a.txt", "tie-a.txt", "same needle body"),
        ("/tmp/tie-b.txt", "tie-b.txt", "same needle body"),
    ] {
        database
            .upsert_file(&indexed_file(path, name, content))
            .unwrap();
    }
    let query = SearchQuery::global(1, "needle");
    assert_ranked_candidate_plan(&database.search_plan(&query).unwrap());
    let one_page = searched_paths(&database, 200);
    assert_eq!(one_page[0], PathBuf::from("/tmp/name.txt"));
    assert_eq!(searched_paths(&database, 2), one_page);

    let mut inaccessible = indexed_file(
        "/tmp/inaccessible.txt",
        "needle-inaccessible.txt",
        "needle needle needle needle",
    );
    database.upsert_file(&inaccessible).unwrap();
    inaccessible.content = None;
    inaccessible.extraction_status = ExtractionStatus::ReadFailed {
        message: "permission denied".to_owned(),
    };
    database.upsert_inaccessible_file(&inaccessible).unwrap();
    assert_ranked_candidate_plan(&database.search_plan(&query).unwrap());
    assert_eq!(searched_paths(&database, 2), one_page);
}

#[test]
fn sqlite_connections_apply_the_fixed_memory_budget() {
    let directory = tempdir().unwrap();
    let database_path = directory.path().join("search.sqlite");
    let writer = SearchDatabase::open(&database_path).unwrap();
    assert_eq!(
        writer
            .connection
            .query_row("PRAGMA cache_size", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        -WRITER_PAGE_CACHE_KIB
    );
    assert_eq!(
        writer
            .connection
            .query_row("PRAGMA mmap_size", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        writer
            .connection
            .query_row("PRAGMA temp_store", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert_eq!(
        writer
            .connection
            .query_row("PRAGMA wal_autocheckpoint", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        WAL_AUTOCHECKPOINT_PAGES
    );

    let reader = SearchDatabase::open_read_only(&database_path).unwrap();
    assert_eq!(
        reader
            .connection
            .query_row("PRAGMA cache_size", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        -READER_PAGE_CACHE_KIB
    );
    assert_eq!(
        reader
            .connection
            .query_row("PRAGMA mmap_size", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        reader
            .connection
            .query_row("PRAGMA temp_store", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        1
    );
}

#[test]
fn names_match_by_any_part_and_short_queries_scan_names() {
    let database = SearchDatabase::in_memory().unwrap();
    for (path, name, content) in [
        ("/tmp/annual.pdf", "年度报告.pdf", ""),
        ("/tmp/report.pdf", "report_2024.pdf", ""),
        ("/tmp/my.docx", "MyReport.docx", ""),
        ("/tmp/notes.txt", "notes.txt", "季度报告摘要"),
    ] {
        database
            .upsert_file(&indexed_file(path, name, content))
            .unwrap();
    }
    let paths = |terms: &str| {
        let mut paths = database
            .search(&SearchQuery::global(1, terms), &QueryState::default())
            .unwrap()
            .hits
            .into_iter()
            .map(|hit| (hit.path, hit.match_source))
            .collect::<Vec<_>>();
        paths.sort_by(|left, right| left.0.cmp(&right.0));
        paths
    };

    assert_eq!(
        paths("报告"),
        [
            (PathBuf::from("/tmp/annual.pdf"), MatchSource::Name),
            (PathBuf::from("/tmp/notes.txt"), MatchSource::Content),
        ]
    );
    assert_eq!(
        paths("repo"),
        [
            (PathBuf::from("/tmp/my.docx"), MatchSource::Name),
            (PathBuf::from("/tmp/report.pdf"), MatchSource::Name),
        ]
    );
    assert_eq!(
        paths("report"),
        [
            (PathBuf::from("/tmp/my.docx"), MatchSource::Name),
            (PathBuf::from("/tmp/report.pdf"), MatchSource::Name),
        ]
    );
    // 1 个字：名称按子串扫，内容按逐字。
    assert_eq!(
        paths("报"),
        [
            (PathBuf::from("/tmp/annual.pdf"), MatchSource::Name),
            (PathBuf::from("/tmp/notes.txt"), MatchSource::Content),
        ]
    );
    // 长词走 FTS、短词作附加条件。
    assert_eq!(
        paths("report 24"),
        [(PathBuf::from("/tmp/report.pdf"), MatchSource::Name)]
    );
}

#[test]
fn content_matches_whole_words_and_each_unsegmented_character() {
    let database = SearchDatabase::in_memory().unwrap();
    database
        .upsert_file(&indexed_file(
            "/tmp/plan.txt",
            "plan.txt",
            "Quarterly REPORT: 年度报告摘要",
        ))
        .unwrap();
    let hit_count = |terms: &str| {
        database
            .search(&SearchQuery::global(1, terms), &QueryState::default())
            .unwrap()
            .hits
            .len()
    };

    assert_eq!(hit_count("report"), 1);
    assert_eq!(hit_count("度报"), 1);
    // 内容按词：词的一部分不算（名称才按子串）。
    assert_eq!(hit_count("quarter"), 0);
    let hit = database
        .search(&SearchQuery::global(2, "报告"), &QueryState::default())
        .unwrap()
        .hits
        .remove(0);
    assert_eq!(hit.match_source, MatchSource::Content);
    assert!(hit.snippet.is_some_and(|snippet| snippet.contains("报告")));
}

#[test]
fn sqlite_interrupt_stops_a_long_statement_and_leaves_the_reader_reusable() {
    let database = SearchDatabase::in_memory().unwrap();
    let interrupt = database.interrupt_handle();
    let (statement_started_sender, statement_started_receiver) = mpsc::channel();
    let query_thread = thread::spawn(move || {
        statement_started_sender.send(()).unwrap();
        let query_outcome = database.connection.query_row(
            "WITH RECURSIVE counter(value) AS (
                VALUES(0)
                UNION ALL
                SELECT value + 1 FROM counter WHERE value < 1000000000
             )
             SELECT sum(value) FROM counter",
            [],
            |row| row.get::<_, i64>(0),
        );
        (database, query_outcome)
    });

    statement_started_receiver.recv().unwrap();
    thread::sleep(Duration::from_millis(10));
    interrupt.interrupt();
    let (database, query_outcome) = query_thread.join().unwrap();

    assert!(matches!(
        query_outcome,
        Err(rusqlite::Error::SqliteFailure(error, _))
            if error.code == ErrorCode::OperationInterrupted
    ));
    assert_eq!(
        database
            .connection
            .query_row("SELECT 1", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        1
    );
}

#[test]
fn search_window_reports_more_rows_only_when_an_extra_row_exists() {
    fn search_count(file_count: usize) -> crate::model::SearchResultBatch {
        let database = SearchDatabase::in_memory().unwrap();
        for index in 0..file_count {
            database
                .upsert_file(&indexed_file(
                    &format!("/tmp/needle-{index:03}.txt"),
                    &format!("needle-{index:03}.txt"),
                    "needle",
                ))
                .unwrap();
        }
        let mut query = SearchQuery::global(1, "needle");
        query.limit = 100;
        database.search(&query, &QueryState::default()).unwrap()
    }

    let below_window = search_count(99);
    assert_eq!(below_window.hits.len(), 99);
    assert!(below_window.finished);
    assert!(below_window.next_cursor.is_none());

    let exact_window = search_count(100);
    assert_eq!(exact_window.hits.len(), 100);
    assert!(exact_window.finished);
    assert!(exact_window.next_cursor.is_none());

    let above_window = search_count(101);
    assert_eq!(above_window.hits.len(), 100);
    assert!(!above_window.finished);
    assert!(matches!(
        above_window.next_cursor,
        Some(crate::model::SearchCursor::Snapshot { position: 100, .. })
    ));
}

pub(super) fn indexed_file(path: &str, display_name: &str, content: &str) -> IndexedFile {
    let path = Path::new(path).to_path_buf();
    IndexedFile {
        parent_path: path.parent().unwrap().to_path_buf(),
        path,
        display_name: display_name.to_owned(),
        kind: SearchFileKind::File,
        size: content.len() as u64,
        modified_ms: Some(1),
        accessed_ms: None,
        created_ms: None,
        mime_type: Some("text/plain".to_owned()),
        stage_state: IndexedEntryStageState {
            metadata: EntryStageProgress::Complete,
            content: EntryStageProgress::Complete,
        },
        content: Some(content.to_owned()),
        extraction_status: ExtractionStatus::Indexed,
        mtime_ns: Some(1),
        ctime_ns: Some(1),
        tags: Vec::new(),
    }
}

#[test]
fn stage_state_round_trips_separately_from_content_status() {
    let database = SearchDatabase::in_memory().unwrap();
    let mut file = indexed_file("/tmp/too-large.txt", "too-large.txt", "");
    file.stage_state = IndexedEntryStageState {
        metadata: EntryStageProgress::Complete,
        content: EntryStageProgress::Skipped,
    };
    file.content = None;
    file.extraction_status = ExtractionStatus::TooLarge;

    database.upsert_file(&file).unwrap();

    assert_eq!(
        database
            .content_status(Path::new("/tmp/too-large.txt"))
            .unwrap(),
        Some(ExtractionStatus::TooLarge)
    );
    assert_eq!(
        database
            .entry_stage_state(Path::new("/tmp/too-large.txt"))
            .unwrap(),
        Some(file.stage_state)
    );
}

#[test]
fn signatures_round_trip_and_detect_changes() {
    let database = SearchDatabase::in_memory().unwrap();
    let mut file = indexed_file("/tmp/a.txt", "a.txt", "body");
    file.mtime_ns = Some(1_000);
    file.ctime_ns = Some(1_000);
    database.upsert_file(&file).unwrap();

    let changes_before = database.connection.total_changes();
    let stored = database
        .classify_observed_files(&[ObservedFile {
            path: file.path.clone(),
            signature: FileSignature {
                mtime_ns: Some(1_000),
                ctime_ns: Some(1_000),
                size: file.size,
            },
        }])
        .unwrap()
        .pop()
        .unwrap()
        .known_entry
        .expect("signature stored");
    assert_eq!(database.connection.total_changes(), changes_before);
    assert_eq!(
        stored.stage_state,
        IndexedEntryStageState {
            metadata: EntryStageProgress::Complete,
            content: EntryStageProgress::Complete,
        }
    );
    let signature = stored.signature;

    assert!(stored.allows_signature_skip(
        FileSignature {
            mtime_ns: Some(1_000),
            ctime_ns: Some(1_000),
            size: file.size,
        },
        &NameType::Known("text/plain".to_owned()),
    ));
    assert!(!stored.allows_signature_skip(
        FileSignature {
            mtime_ns: Some(2_000),
            ctime_ns: Some(1_000),
            size: file.size,
        },
        &NameType::Known("text/plain".to_owned()),
    ));
    assert!(!stored.allows_signature_skip(
        FileSignature {
            mtime_ns: Some(1_000),
            ctime_ns: Some(2_000),
            size: file.size,
        },
        &NameType::Known("text/plain".to_owned()),
    ));
    assert!(!stored.allows_signature_skip(
        FileSignature {
            mtime_ns: Some(1_000),
            ctime_ns: Some(1_000),
            size: file.size + 1,
        },
        &NameType::Known("text/plain".to_owned()),
    ));
    assert!(!stored.allows_signature_skip(
        FileSignature {
            mtime_ns: Some(1_000),
            ctime_ns: Some(1_000),
            size: file.size,
        },
        &NameType::Known("image/png".to_owned()),
    ));
    // 名字定不下类型时类型来自内容，签名没变就可以跳过。
    assert!(stored.allows_signature_skip(
        FileSignature {
            mtime_ns: Some(1_000),
            ctime_ns: Some(1_000),
            size: file.size,
        },
        &NameType::Unknown,
    ));
    assert_eq!(
        signature,
        FileSignature {
            mtime_ns: Some(1_000),
            ctime_ns: Some(1_000),
            size: file.size,
        }
    );
}

#[test]
fn recursive_root_pages_return_each_exact_path_once() {
    let database = SearchDatabase::in_memory().unwrap();
    let mut root_file = indexed_file("/root-placeholder", "/", "root");
    root_file.path = Path::new("/").to_path_buf();
    root_file.parent_path = Path::new("/").to_path_buf();
    database.upsert_file(&root_file).unwrap();
    database
        .upsert_file(&indexed_file("/child.txt", "child.txt", "child"))
        .unwrap();
    for (path, parent_path) in [("/", "/"), ("/child", "/")] {
        database
            .upsert_directory_snapshot(&DirectorySnapshot {
                path: Path::new(path).to_path_buf(),
                parent_path: Path::new(parent_path).to_path_buf(),
                root_path: Path::new("/").to_path_buf(),
                signature: DirectorySignature {
                    mtime_ns: 20,
                    ctime_ns: 30,
                },
                observation_state: EntryObservationState::Observable,
            })
            .unwrap();
    }

    let first_file_page = database.known_files_page(Path::new("/"), None, 1).unwrap();
    let second_file_page = database
        .known_files_page(Path::new("/"), Some(&first_file_page[0].path), 1)
        .unwrap();
    let final_file_page = database
        .known_files_page(Path::new("/"), Some(&second_file_page[0].path), 1)
        .unwrap();
    assert_eq!(first_file_page[0].path, Path::new("/"));
    assert_eq!(second_file_page[0].path, Path::new("/child.txt"));
    assert!(final_file_page.is_empty());

    let first_snapshot_page = database
        .directory_snapshots_page(Path::new("/"), None, 1)
        .unwrap();
    let second_snapshot_page = database
        .directory_snapshots_page(
            Path::new("/"),
            Some(&first_snapshot_page[0].snapshot.path),
            1,
        )
        .unwrap();
    let final_snapshot_page = database
        .directory_snapshots_page(
            Path::new("/"),
            Some(&second_snapshot_page[0].snapshot.path),
            1,
        )
        .unwrap();
    assert_eq!(first_snapshot_page[0].snapshot.path, Path::new("/"));
    assert_eq!(second_snapshot_page[0].snapshot.path, Path::new("/child"));
    assert!(final_snapshot_page.is_empty());
}

#[test]
fn directory_snapshots_page_stably_and_local_delete_cleans_all_rows() {
    let database = SearchDatabase::in_memory().unwrap();
    database
        .upsert_file(&indexed_file(
            "/tmp/root/removed/note.txt",
            "note.txt",
            "needle",
        ))
        .unwrap();
    database
        .upsert_directory_snapshot(&DirectorySnapshot {
            path: Path::new("/tmp/root").to_path_buf(),
            parent_path: Path::new("/tmp").to_path_buf(),
            root_path: Path::new("/tmp/root").to_path_buf(),
            signature: DirectorySignature {
                mtime_ns: 20,
                ctime_ns: 30,
            },
            observation_state: EntryObservationState::Observable,
        })
        .unwrap();
    database
        .upsert_directory_snapshot(&DirectorySnapshot {
            path: Path::new("/tmp/root/removed").to_path_buf(),
            parent_path: Path::new("/tmp/root").to_path_buf(),
            root_path: Path::new("/tmp/root").to_path_buf(),
            signature: DirectorySignature {
                mtime_ns: 21,
                ctime_ns: 31,
            },
            observation_state: EntryObservationState::Observable,
        })
        .unwrap();

    let first_page = database
        .directory_snapshots_page(Path::new("/tmp/root"), None, 1)
        .unwrap();
    assert_eq!(first_page.len(), 1);
    let second_page = database
        .directory_snapshots_page(
            Path::new("/tmp/root"),
            Some(&first_page[0].snapshot.path),
            1,
        )
        .unwrap();
    assert_eq!(second_page.len(), 1);

    database
        .delete_scope(Path::new("/tmp/root/removed"), &[])
        .unwrap();

    assert!(database
        .search(&SearchQuery::global(1, "needle"), &QueryState::default())
        .unwrap()
        .hits
        .is_empty());
    assert_eq!(database.directory_snapshot_count().unwrap(), 1);
}

#[test]
fn classification_rejects_batches_above_the_fixed_capacity() {
    let database = SearchDatabase::in_memory().unwrap();
    let observations = (0..=super::MAX_CLASSIFICATION_BATCH_ENTRIES)
        .map(|index| ObservedFile {
            path: Path::new("/tmp").join(format!("file-{index}.txt")),
            signature: FileSignature {
                mtime_ns: Some(index as i64),
                ctime_ns: Some(index as i64),
                size: 0,
            },
        })
        .collect::<Vec<_>>();

    let error = database.classify_observed_files(&observations).unwrap_err();
    assert!(matches!(error, crate::error::SearchError::InvalidQuery(_)));
}
