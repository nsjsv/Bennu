use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use tempfile::tempdir;

use super::migration::OLDEST_UPGRADABLE_SCHEMA;
use super::tests::indexed_file;
use super::{
    DirectorySignature, DirectorySnapshot, EntryObservationState, IndexedEntryStageState,
    IndexedFile, SearchDatabase, SCHEMA_VERSION,
};
use crate::model::{SearchFileKind, SearchQuery};
use crate::query_state::QueryState;

/// 把现在这一版的库改回 `version` 那一版的样子：两个阶段在自己的表里，行号没写明成主键，还有后来不用的列。
pub(crate) fn rewrite_as_schema(database_path: &Path, version: i64) {
    let connection = Connection::open(database_path).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE file_stage_state (
                path BLOB PRIMARY KEY,
                metadata_stage_state TEXT NOT NULL,
                content_stage_state TEXT NOT NULL,
                content_digest INTEGER,
                content_cooldown_until_ms INTEGER
             );
             INSERT INTO file_stage_state
                SELECT path, metadata_stage_state, content_stage_state, content_digest,
                       content_cooldown_until_ms
                FROM files WHERE kind <> 'directory';
             CREATE INDEX file_stage_state_content_refresh_due
                ON file_stage_state(content_cooldown_until_ms)
                WHERE content_stage_state = 'pending' AND content_cooldown_until_ms IS NOT NULL;
             CREATE TABLE search_data_migrations (name TEXT PRIMARY KEY) WITHOUT ROWID;
             INSERT INTO search_data_migrations VALUES ('legacy_tombstone_recovery_v1');
             CREATE TABLE previous_files (
                path BLOB PRIMARY KEY,
                parent_path BLOB NOT NULL,
                display_name TEXT NOT NULL,
                kind TEXT NOT NULL,
                size INTEGER NOT NULL,
                modified_ms INTEGER,
                accessed_ms INTEGER,
                created_ms INTEGER,
                mime_type TEXT,
                content_status TEXT NOT NULL,
                tombstoned INTEGER NOT NULL DEFAULT 0,
                mtime_ns INTEGER,
                ctime_ns INTEGER,
                observation_state TEXT NOT NULL DEFAULT 'observable'
                    CHECK (observation_state IN ('observable', 'inaccessible')),
                scan_generation INTEGER NOT NULL DEFAULT 0,
                search_name TEXT NOT NULL DEFAULT '',
                tags TEXT,
                tag_keys TEXT NOT NULL DEFAULT ''
             );
             INSERT INTO previous_files (
                rowid, path, parent_path, display_name, kind, size, modified_ms, accessed_ms,
                created_ms, mime_type, content_status, mtime_ns, ctime_ns, observation_state,
                search_name, tags, tag_keys
             )
                SELECT id, path, parent_path, display_name, kind, size, modified_ms, accessed_ms,
                       created_ms, mime_type, content_status, mtime_ns, ctime_ns,
                       observation_state, search_name, tags, tag_keys
                FROM files;
             DROP TABLE files;
             ALTER TABLE previous_files RENAME TO files;
             CREATE INDEX files_visible_modified_name
                ON files(tombstoned, observation_state, modified_ms DESC, display_name);
             CREATE INDEX files_visible_search_name
                ON files(search_name)
                WHERE tombstoned = 0 AND observation_state = 'observable';
             CREATE TRIGGER visible_file_count_update
                AFTER UPDATE OF tombstoned, observation_state ON files
             BEGIN
                UPDATE visible_file_count SET visible_files = 0;
             END;",
        )
        .unwrap();
    if version < 21 {
        connection
            .execute_batch("DROP TABLE search_path_root_states;")
            .unwrap();
    }
    if version < 19 {
        connection
            .execute_batch(
                "ALTER TABLE files ADD COLUMN device INTEGER;
                 ALTER TABLE files ADD COLUMN inode INTEGER;
                 UPDATE files SET device = 28, inode = 9999;
                 ALTER TABLE directory_snapshots ADD COLUMN device INTEGER NOT NULL DEFAULT 28;
                 ALTER TABLE directory_snapshots ADD COLUMN inode INTEGER NOT NULL DEFAULT 9999;
                 ALTER TABLE search_root_mounts
                    ADD COLUMN device INTEGER NOT NULL DEFAULT 28 CHECK(device >= 0);",
            )
            .unwrap();
    }
    if version < 18 {
        connection
            .execute_batch("DROP TRIGGER visible_file_count_update; DROP TABLE visible_file_count;")
            .unwrap();
    }
    if version < 16 {
        connection
            .execute_batch(
                "ALTER TABLE files DROP COLUMN tags; ALTER TABLE files DROP COLUMN tag_keys;",
            )
            .unwrap();
    }
    connection
        .pragma_update(None, "user_version", version)
        .unwrap();
}

fn folder(path: &str) -> (DirectorySnapshot, IndexedFile) {
    let row = IndexedFile {
        kind: SearchFileKind::Directory,
        content: None,
        ..indexed_file(path, "Clients", "")
    };
    let snapshot = DirectorySnapshot {
        path: row.path.clone(),
        parent_path: row.parent_path.clone(),
        root_path: PathBuf::from("/p"),
        signature: DirectorySignature {
            mtime_ns: 3,
            ctime_ns: 4,
        },
        observation_state: EntryObservationState::Observable,
    };
    (snapshot, row)
}

/// 三个文件、一个文件夹：读过正文的，正文还欠着的，看不到的。
fn sample_index(database_path: &Path) {
    let database = SearchDatabase::open(database_path).unwrap();
    // 行号和插入的先后错开：升级要照搬行号，不是重新编一遍。
    for number in 0..40 {
        let path = format!("/p/gone/{number}.txt");
        database
            .upsert_file(&indexed_file(&path, "gone.txt", "gone"))
            .unwrap();
    }
    let (snapshot, row) = folder("/p/Clients");
    database.upsert_directory(&snapshot, Some(&row)).unwrap();
    database
        .upsert_file(&indexed_file("/p/note.txt", "note.txt", "signed needle"))
        .unwrap();
    database
        .upsert_file(&IndexedFile {
            stage_state: IndexedEntryStageState::pending(),
            ..indexed_file("/p/owed.txt", "owed.txt", "owed words")
        })
        .unwrap();
    database
        .upsert_inaccessible_file(&indexed_file("/p/locked.txt", "locked.txt", "hidden"))
        .unwrap();
    database.delete_scope(Path::new("/p/gone"), &[]).unwrap();
}

type StoredFile = (i64, Vec<u8>, String, [Option<String>; 4], Option<i64>);

fn stored_files(database: &SearchDatabase) -> Vec<StoredFile> {
    database
        .connection
        .prepare(
            "SELECT id, path, observation_state, metadata_stage_state, content_stage_state,
                    content_digest, content_status, mtime_ns
             FROM files ORDER BY id",
        )
        .unwrap()
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                [
                    row.get(3)?,
                    row.get(4)?,
                    row.get::<_, Option<i64>>(5)?
                        .map(|digest| digest.to_string()),
                    row.get(6)?,
                ],
                row.get(7)?,
            ))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn found(database: &SearchDatabase, terms: &str) -> Vec<PathBuf> {
    database
        .search(&SearchQuery::global(1, terms), &QueryState::default())
        .unwrap()
        .hits
        .into_iter()
        .map(|hit| hit.path)
        .collect()
}

#[test]
fn every_version_that_can_be_upgraded_keeps_its_rows_and_hits() {
    for version in OLDEST_UPGRADABLE_SCHEMA..SCHEMA_VERSION {
        let directory = tempdir().unwrap();
        let database_path = directory.path().join("search.sqlite");
        sample_index(&database_path);
        let before = stored_files(&SearchDatabase::open(&database_path).unwrap());
        rewrite_as_schema(&database_path, version);

        let upgraded = SearchDatabase::open(&database_path).unwrap();
        assert_eq!(stored_files(&upgraded), before, "schema {version}");
        assert_eq!(found(&upgraded, "needle"), [Path::new("/p/note.txt")]);
        assert_eq!(found(&upgraded, "clients"), [Path::new("/p/Clients")]);
        assert!(found(&upgraded, "locked").is_empty());
        assert_eq!(upgraded.indexed_file_count().unwrap(), 3);
        assert_eq!(upgraded.directory_snapshot_count().unwrap(), 1);
        SearchDatabase::open_read_only(&database_path).unwrap();
    }
}

/// 库里并掉的表、换掉的行空出来的页还给盘；正文在里面，新文件一样只有自己能看。
#[test]
fn an_upgraded_index_holds_no_empty_pages_and_stays_private() {
    let directory = tempdir().unwrap();
    let database_path = directory.path().join("search.sqlite");
    sample_index(&database_path);
    rewrite_as_schema(&database_path, SCHEMA_VERSION - 1);
    fs::write(directory.path().join("search.sqlite.compact"), "半截的").unwrap();

    let database = SearchDatabase::open(&database_path).unwrap();
    let free: i64 = database
        .connection
        .query_row("PRAGMA freelist_count", [], |row| row.get(0))
        .unwrap();
    assert_eq!(free, 0);
    let mode = fs::metadata(&database_path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    assert!(!directory.path().join("search.sqlite.compact").exists());
}

/// 升到一半出错，旧库一行没动，下次再来。
#[test]
fn a_failed_upgrade_leaves_the_old_index_as_it_was() {
    let directory = tempdir().unwrap();
    let database_path = directory.path().join("search.sqlite");
    sample_index(&database_path);
    rewrite_as_schema(&database_path, 21);
    let connection = Connection::open(&database_path).unwrap();
    connection
        .execute_batch("ALTER TABLE file_stage_state RENAME TO elsewhere;")
        .unwrap();

    assert!(SearchDatabase::open(&database_path).is_err());
    let left: (i64, i64) = connection
        .query_row(
            "SELECT (SELECT user_version FROM pragma_user_version),
                    (SELECT COUNT(*) FROM files WHERE tombstoned = 0)",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(left, (21, 4));

    connection
        .execute_batch("ALTER TABLE elsewhere RENAME TO file_stage_state;")
        .unwrap();
    drop(connection);
    let upgraded = SearchDatabase::open(&database_path).unwrap();
    assert_eq!(found(&upgraded, "needle"), [Path::new("/p/note.txt")]);
}

/// 关了正文以后空出一大块：下次打开就还给盘。有人正看着库时先不动，照常能用。
#[test]
fn an_index_left_mostly_empty_shrinks_the_next_time_it_opens() {
    let directory = tempdir().unwrap();
    let database_path = directory.path().join("search.sqlite");
    let database = SearchDatabase::open(&database_path).unwrap();
    database
        .upsert_file(&indexed_file("/p/note.txt", "note.txt", "signed needle"))
        .unwrap();
    database
        .connection
        .execute_batch(
            "CREATE TABLE ballast (bytes BLOB);
             INSERT INTO ballast VALUES (zeroblob(40000000));
             DROP TABLE ballast;",
        )
        .unwrap();
    drop(database);
    let size = || fs::metadata(&database_path).unwrap().len();
    assert!(size() > 40_000_000);

    let reader = Connection::open(&database_path).unwrap();
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM files;")
        .unwrap();
    let database = SearchDatabase::open(&database_path).unwrap();
    assert!(size() > 40_000_000);
    assert_eq!(found(&database, "needle"), [Path::new("/p/note.txt")]);
    drop((database, reader));

    let database = SearchDatabase::open(&database_path).unwrap();
    assert!(size() < 1_000_000, "{}", size());
    assert_eq!(found(&database, "needle"), [Path::new("/p/note.txt")]);
}

/// 拿一份真索引的副本升：报多久、多大，核对行数、全文还对得上。
/// `FILE_MANAGER_INDEX_COPY=/dev/shm/…/search.sqlite cargo test --profile fast -p file-search-daemon --lib a_real_index -- --ignored --nocapture`
#[test]
#[ignore = "要一份真索引的副本，会改它"]
fn a_real_index_copy_upgrades() {
    let database_path = PathBuf::from(std::env::var_os("FILE_MANAGER_INDEX_COPY").unwrap());
    let summary = |connection: &Connection| {
        connection
            .query_row(
                "SELECT (SELECT COUNT(*) FROM files), (SELECT SUM(rowid) FROM files),
                        (SELECT COUNT(*) FROM file_search_snippets),
                        (SELECT COUNT(*) FROM file_search_fts
                         WHERE file_search_fts MATCH 'content: readme'),
                        (SELECT visible_files FROM visible_file_count)",
                [],
                |row| {
                    (0..5)
                        .map(|column| row.get::<_, i64>(column))
                        .collect::<Result<Vec<_>, _>>()
                },
            )
            .unwrap()
    };
    let before = summary(&Connection::open(&database_path).unwrap());
    let size = || fs::metadata(&database_path).unwrap().len() / 1_000_000;
    let (old_size, started) = (size(), std::time::Instant::now());
    let database = SearchDatabase::open(&database_path).unwrap();
    println!("{old_size} → {} MB，{:?}", size(), started.elapsed());
    assert_eq!(summary(&database.connection), before);
    let check: String = database
        .connection
        .query_row("PRAGMA quick_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(check, "ok");
    database
        .connection
        .execute_batch("INSERT INTO file_search_fts(file_search_fts) VALUES('integrity-check');")
        .unwrap();
    let started = std::time::Instant::now();
    drop(database);
    drop(SearchDatabase::open(&database_path).unwrap());
    println!("再打开 {:?}", started.elapsed());
}
