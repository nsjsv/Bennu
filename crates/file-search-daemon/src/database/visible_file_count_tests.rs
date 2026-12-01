use std::path::{Path, PathBuf};

use rusqlite::params;
use tempfile::tempdir;

use crate::extractor::ExtractionStatus;
use crate::model::SearchFileKind;

use super::{
    path_to_storage, DirectorySignature, DirectorySnapshot, EntryObservationState,
    EntryStageProgress, IndexedEntryStageState, IndexedFile, SearchDatabase, SearchError,
    SCHEMA_VERSION,
};

fn entry(path: &str, kind: SearchFileKind) -> IndexedFile {
    let path = PathBuf::from(path);
    IndexedFile {
        parent_path: path.parent().unwrap().to_path_buf(),
        display_name: path.file_name().unwrap().to_string_lossy().into_owned(),
        path,
        kind,
        size: 4,
        modified_ms: Some(1),
        accessed_ms: None,
        created_ms: None,
        mime_type: None,
        stage_state: IndexedEntryStageState {
            metadata: EntryStageProgress::Complete,
            content: EntryStageProgress::Skipped,
        },
        content: None,
        extraction_status: ExtractionStatus::Unsupported,
        device: Some(1),
        inode: Some(2),
        mtime_ns: Some(3),
        ctime_ns: Some(4),
        tags: Vec::new(),
    }
}

fn folder(path: &str) -> DirectorySnapshot {
    DirectorySnapshot {
        path: PathBuf::from(path),
        parent_path: Path::new(path).parent().unwrap().to_path_buf(),
        root_path: PathBuf::from("/p"),
        signature: DirectorySignature {
            device: 1,
            inode: 5,
            mtime_ns: 6,
            ctime_ns: 7,
        },
        observation_state: EntryObservationState::Observable,
    }
}

/// 记下的数，同时核对它等于按可见条件现数的行数。
fn visible_files(database: &SearchDatabase) -> u64 {
    let recorded = database.indexed_file_count().unwrap();
    let counted: i64 = database
        .connection
        .query_row(
            "SELECT COUNT(*) FROM files WHERE tombstoned = 0 AND observation_state = 'observable'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(recorded, counted as u64);
    recorded
}

#[test]
fn the_visible_file_count_follows_every_kind_of_write() {
    let database = SearchDatabase::in_memory().unwrap();
    assert_eq!(visible_files(&database), 0);

    for path in ["/p/a/one.txt", "/p/a/two.txt", "/p/b/three.txt"] {
        database
            .upsert_file(&entry(path, SearchFileKind::File))
            .unwrap();
    }
    database
        .upsert_directory(
            &folder("/p/a"),
            Some(&entry("/p/a", SearchFileKind::Directory)),
        )
        .unwrap();
    assert_eq!(visible_files(&database), 4);

    // 重写已有行、新增一条不可访问的：都不算新的可见行。
    database
        .upsert_file(&entry("/p/a/one.txt", SearchFileKind::File))
        .unwrap();
    database
        .upsert_inaccessible_file(&entry("/p/b/locked.txt", SearchFileKind::File))
        .unwrap();
    assert_eq!(visible_files(&database), 4);

    assert!(database.mark_scope_inaccessible(Path::new("/p/a")).unwrap());
    assert_eq!(visible_files(&database), 1);
    database
        .upsert_file(&entry("/p/a/one.txt", SearchFileKind::File))
        .unwrap();
    database
        .upsert_file(&entry("/p/b/locked.txt", SearchFileKind::File))
        .unwrap();
    assert_eq!(visible_files(&database), 3);

    database
        .connection
        .execute(
            "UPDATE files SET tombstoned = 1 WHERE path = ?1",
            params![path_to_storage(Path::new("/p/a/one.txt"))],
        )
        .unwrap();
    assert_eq!(visible_files(&database), 2);

    database.delete_scope(Path::new("/p/b")).unwrap();
    assert_eq!(visible_files(&database), 0);
}

/// 从 schema 17 升上来：按现有行数一次对齐，之后跟着写入走。
#[test]
fn upgrading_counts_the_rows_already_in_the_index() {
    let directory = tempdir().unwrap();
    let database_path = directory.path().join("search.sqlite");
    let database = SearchDatabase::open(&database_path).unwrap();
    database
        .upsert_file(&entry("/p/seen.txt", SearchFileKind::File))
        .unwrap();
    database
        .upsert_file(&entry("/p/also.txt", SearchFileKind::File))
        .unwrap();
    database
        .upsert_inaccessible_file(&entry("/p/locked.txt", SearchFileKind::File))
        .unwrap();
    database
        .connection
        .execute_batch(
            "DROP TRIGGER visible_file_count_insert;
             DROP TRIGGER visible_file_count_delete;
             DROP TRIGGER visible_file_count_update;
             DROP TABLE visible_file_count;
             PRAGMA user_version = 17;",
        )
        .unwrap();
    drop(database);

    let database = SearchDatabase::open(&database_path).unwrap();
    assert_eq!(
        database
            .connection
            .query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        SCHEMA_VERSION
    );
    assert_eq!(visible_files(&database), 2);
    database
        .upsert_file(&entry("/p/new.txt", SearchFileKind::File))
        .unwrap();
    assert_eq!(visible_files(&database), 3);
}

/// 少了任何一个触发器，数会悄悄漂；打开时就拒绝。
#[test]
fn a_database_missing_a_count_trigger_is_rejected() {
    let directory = tempdir().unwrap();
    let database_path = directory.path().join("search.sqlite");
    let database = SearchDatabase::open(&database_path).unwrap();
    database
        .connection
        .execute_batch("DROP TRIGGER visible_file_count_update;")
        .unwrap();
    drop(database);

    assert!(matches!(
        SearchDatabase::open_read_only(&database_path),
        Err(SearchError::InvalidDatabaseSchema { .. })
    ));
    assert!(matches!(
        SearchDatabase::open(&database_path),
        Err(SearchError::InvalidDatabaseSchema { .. })
    ));
}
