//! 一时读不到的文件夹、文件：先藏起来不删，读得到了再接着用。

use std::path::Path;

use file_search::mime::NameType;
use rusqlite::params;

use crate::database::{
    path_to_storage, DirectorySignature, DirectorySnapshot, EntryObservationState,
    EntryStageProgress, FileSignature, IndexedEntryStageState, ObservedFile, SearchDatabase,
};
use crate::extractor::ExtractionStatus;
use crate::model::SearchQuery;
use crate::query_state::QueryState;

use super::indexed_file;

#[test]
fn inaccessible_content_stays_retained_hidden_and_retryable_until_recovery() {
    let database = SearchDatabase::in_memory().unwrap();
    let mut file = indexed_file("/tmp/private.txt", "private.txt", "old needle");
    file.mtime_ns = Some(99);
    database.upsert_file(&file).unwrap();

    let mut inaccessible_file = file.clone();
    inaccessible_file.stage_state = IndexedEntryStageState {
        metadata: EntryStageProgress::Complete,
        content: EntryStageProgress::Pending,
    };
    inaccessible_file.content = None;
    inaccessible_file.extraction_status = ExtractionStatus::ReadFailed {
        message: "permission denied".to_owned(),
    };
    database
        .upsert_inaccessible_file(&inaccessible_file)
        .unwrap();

    assert!(database
        .search(&SearchQuery::global(1, "needle"), &QueryState::default())
        .unwrap()
        .hits
        .is_empty());
    assert_eq!(database.indexed_file_count().unwrap(), 0);
    let retained_fts_rows: i64 = database
        .connection
        .query_row(
            "SELECT COUNT(*)
             FROM file_search_fts
             JOIN files AS f ON f.rowid = file_search_fts.rowid
             WHERE f.path = ?1 AND file_search_fts MATCH 'needle'",
            [path_to_storage(Path::new("/tmp/private.txt"))],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(retained_fts_rows, 1);

    let inaccessible_entry = database
        .classify_observed_files(&[ObservedFile {
            path: file.path.clone(),
            signature: FileSignature {
                mtime_ns: Some(99),
                ctime_ns: Some(99),
                size: file.size,
            },
        }])
        .unwrap()
        .pop()
        .unwrap()
        .known_entry
        .unwrap();
    assert_eq!(
        inaccessible_entry.observation_state,
        EntryObservationState::Inaccessible
    );
    assert!(!inaccessible_entry.allows_signature_skip(
        FileSignature {
            mtime_ns: Some(99),
            ctime_ns: Some(99),
            size: file.size,
        },
        &NameType::Known("text/plain".to_owned()),
    ));
    database.upsert_file(&file).unwrap();
    assert_eq!(
        database
            .search(&SearchQuery::global(2, "needle"), &QueryState::default())
            .unwrap()
            .hits
            .len(),
        1
    );
    assert_eq!(database.indexed_file_count().unwrap(), 1);
    let recovered_entry = database
        .classify_observed_files(&[ObservedFile {
            path: file.path,
            signature: FileSignature {
                mtime_ns: Some(99),
                ctime_ns: Some(99),
                size: file.size,
            },
        }])
        .unwrap()
        .pop()
        .unwrap()
        .known_entry
        .unwrap();
    assert_eq!(
        recovered_entry.observation_state,
        EntryObservationState::Observable
    );
}

#[test]
fn inaccessible_subtree_is_hidden_without_removing_known_rows() {
    let database = SearchDatabase::in_memory().unwrap();
    database
        .upsert_file(&indexed_file(
            "/tmp/private/note.txt",
            "note.txt",
            "private needle",
        ))
        .unwrap();
    database
        .upsert_file(&indexed_file(
            "/tmp/public/note.txt",
            "note.txt",
            "public needle",
        ))
        .unwrap();

    database
        .mark_scope_inaccessible(Path::new("/tmp/private"))
        .unwrap();

    let batch = database
        .search(&SearchQuery::global(1, "needle"), &QueryState::default())
        .unwrap();
    assert_eq!(batch.hits.len(), 1);
    assert_eq!(batch.hits[0].path, Path::new("/tmp/public/note.txt"));
    let retained_rows: i64 = database
        .connection
        .query_row("SELECT COUNT(*) FROM files", [], |row| row.get(0))
        .unwrap();
    assert_eq!(retained_rows, 2);
    let private_state: String = database
        .connection
        .query_row(
            "SELECT observation_state FROM files WHERE path = ?1",
            params![path_to_storage(Path::new("/tmp/private/note.txt"))],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(private_state, "inaccessible");
}

#[test]
fn repeated_inaccessible_observation_does_not_rewrite_the_same_scope() {
    let database = SearchDatabase::in_memory().unwrap();
    database
        .upsert_file(&indexed_file(
            "/tmp/private/note.txt",
            "note.txt",
            "private needle",
        ))
        .unwrap();

    database
        .mark_scope_inaccessible(Path::new("/tmp/private"))
        .unwrap();
    let changes_after_first_observation = database.connection.total_changes();

    database
        .mark_scope_inaccessible(Path::new("/tmp/private"))
        .unwrap();

    assert_eq!(
        database.connection.total_changes(),
        changes_after_first_observation
    );
}

#[test]
fn known_file_pages_skip_inaccessible_directories_without_hiding_retryable_files() {
    let database = SearchDatabase::in_memory().unwrap();
    for path in ["/tmp/root/private/blocked.txt", "/tmp/root/retryable.txt"] {
        database
            .upsert_file(&indexed_file(
                path,
                Path::new(path).file_name().unwrap().to_str().unwrap(),
                "needle",
            ))
            .unwrap();
    }
    for (path, parent_path) in [("/tmp/root", "/tmp"), ("/tmp/root/private", "/tmp/root")] {
        database
            .upsert_directory_snapshot(&DirectorySnapshot {
                path: Path::new(path).to_path_buf(),
                parent_path: Path::new(parent_path).to_path_buf(),
                root_path: Path::new("/tmp/root").to_path_buf(),
                signature: DirectorySignature {
                    mtime_ns: 20,
                    ctime_ns: 30,
                },
                observation_state: EntryObservationState::Observable,
            })
            .unwrap();
    }
    database
        .mark_scope_inaccessible(Path::new("/tmp/root/private"))
        .unwrap();
    database
        .mark_scope_inaccessible(Path::new("/tmp/root/retryable.txt"))
        .unwrap();

    let known_files = database
        .known_files_page(Path::new("/tmp/root"), None, 128)
        .unwrap();

    assert_eq!(known_files.len(), 1);
    assert_eq!(known_files[0].path, Path::new("/tmp/root/retryable.txt"));
    assert_eq!(
        known_files[0].state.observation_state,
        EntryObservationState::Inaccessible
    );
}

#[test]
fn policy_exclusion_deletes_a_previously_inaccessible_scope() {
    let database = SearchDatabase::in_memory().unwrap();
    database
        .upsert_file(&indexed_file(
            "/tmp/private/blocked.txt",
            "blocked.txt",
            "needle",
        ))
        .unwrap();

    database
        .mark_scope_inaccessible(Path::new("/tmp/private"))
        .unwrap();
    database
        .delete_scope(Path::new("/tmp/private"), &[])
        .unwrap();

    let retained_file_rows: i64 = database
        .connection
        .query_row(
            "SELECT COUNT(*) FROM files WHERE path = ?1",
            params![path_to_storage(Path::new("/tmp/private/blocked.txt"))],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(retained_file_rows, 0);
}
