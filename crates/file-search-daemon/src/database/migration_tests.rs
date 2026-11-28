use std::path::Path;

use rusqlite::{params, Connection};
use tempfile::tempdir;

use file_search::mime::MimeDatabase;

use crate::extractor::ExtractionStatus;
use crate::model::{SearchFileKind, SearchQuery};
use crate::query_state::QueryState;

use super::{
    path_to_storage, EntryStageProgress, IndexedEntryStageState, IndexedFile, SearchDatabase,
    SCHEMA_VERSION,
};

#[test]
fn path_migration_failure_rolls_back_every_rebuilt_table() {
    let directory = tempdir().unwrap();
    let database_path = directory.path().join("search.sqlite");
    let connection = Connection::open(&database_path).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE files (
                path TEXT PRIMARY KEY,
                parent_path TEXT NOT NULL,
                display_name TEXT NOT NULL,
                kind TEXT NOT NULL,
                size INTEGER NOT NULL,
                modified_ms INTEGER,
                accessed_ms INTEGER,
                created_ms INTEGER,
                mime_type TEXT,
                content_status TEXT NOT NULL,
                tombstoned INTEGER NOT NULL DEFAULT 0,
                device INTEGER,
                inode INTEGER,
                mtime_ns INTEGER,
                ctime_ns INTEGER,
                observation_state TEXT NOT NULL DEFAULT 'observable'
                    CHECK (observation_state IN ('observable', 'inaccessible')),
                scan_generation INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE file_stage_state (
                path TEXT PRIMARY KEY,
                metadata_stage_state TEXT NOT NULL,
                content_stage_state TEXT NOT NULL
             );
             CREATE TABLE directory_snapshots (
                path TEXT PRIMARY KEY,
                parent_path TEXT NOT NULL,
                root_path TEXT NOT NULL,
                device INTEGER NOT NULL,
                inode INTEGER NOT NULL,
                mtime_ns INTEGER NOT NULL,
                ctime_ns INTEGER NOT NULL,
                observation_state TEXT NOT NULL DEFAULT 'observable'
                    CHECK (observation_state IN ('observable', 'inaccessible'))
             );
             CREATE VIRTUAL TABLE file_search_fts
                USING fts5(path UNINDEXED, name, content);
             CREATE TABLE directory_snapshots_path_migration (sentinel INTEGER);
             PRAGMA user_version = 7;",
        )
        .unwrap();
    let content_status = serde_json::to_string(&ExtractionStatus::Indexed).unwrap();
    connection
        .execute(
            "INSERT INTO files (
                path, parent_path, display_name, kind, size, content_status
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                "/tmp/note.txt",
                "/tmp",
                "note.txt",
                "file",
                4_i64,
                content_status,
            ],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO file_stage_state
                (path, metadata_stage_state, content_stage_state)
             VALUES (?1, 'complete', 'complete')",
            ["/tmp/note.txt"],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO directory_snapshots (
                path, parent_path, root_path, device, inode, mtime_ns, ctime_ns
             ) VALUES (?1, ?2, ?3, 1, 2, 3, 4)",
            ["/tmp", "/", "/tmp"],
        )
        .unwrap();
    drop(connection);

    assert!(SearchDatabase::open(&database_path).is_err());

    let connection = Connection::open(&database_path).unwrap();
    let schema_version: i64 = connection
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(schema_version, 7);
    for (table, expected_path) in [
        ("files", "/tmp/note.txt"),
        ("file_stage_state", "/tmp/note.txt"),
        ("directory_snapshots", "/tmp"),
    ] {
        let (path_type, path): (String, String) = connection
            .query_row(
                &format!("SELECT typeof(path), path FROM {table} LIMIT 1"),
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(path_type, "text", "table {table}");
        assert_eq!(path, expected_path, "table {table}");
    }
    let partial_tables: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master
             WHERE type = 'table'
               AND name IN ('files_path_migration', 'file_stage_state_path_migration')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(partial_tables, 0);
}

fn create_schema_eight_database(database_path: &Path) -> i64 {
    let database = SearchDatabase::open(database_path).unwrap();
    let content_status = serde_json::to_string(&ExtractionStatus::Indexed).unwrap();
    database
        .connection
        .execute(
            "INSERT INTO files (
                path, parent_path, display_name, kind, size, content_status
             ) VALUES (?1, ?2, 'legacy.txt', 'file', 11, ?3)",
            params![
                path_to_storage(Path::new("/tmp/legacy.txt")),
                path_to_storage(Path::new("/tmp")),
                content_status,
            ],
        )
        .unwrap();
    let file_rowid = database.connection.last_insert_rowid();
    database
        .connection
        .execute_batch(
            "DROP TABLE file_search_fts;
             DROP TABLE file_search_snippets;
             CREATE VIRTUAL TABLE file_search_fts
                USING fts5(path UNINDEXED, name, content);",
        )
        .unwrap();
    database
        .connection
        .execute(
            "INSERT INTO file_search_fts(rowid, path, name, content)
             VALUES(?1, '/tmp/legacy.txt', 'legacy.txt', 'preserved needle body')",
            [file_rowid],
        )
        .unwrap();
    database
        .connection
        .pragma_update(None, "user_version", 8)
        .unwrap();
    file_rowid
}

fn assert_schema_eight_fts_preserved(database_path: &Path, expected_rows: i64) {
    let connection = Connection::open(database_path).unwrap();
    assert_eq!(
        connection
            .query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        8
    );
    assert_eq!(
        connection
            .query_row(
                "SELECT COUNT(*) FROM file_search_fts
                 WHERE file_search_fts MATCH 'needle'",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap(),
        expected_rows
    );
}

fn assert_no_migration_fts_table(database_path: &Path) {
    let connection = Connection::open(database_path).unwrap();
    assert_eq!(
        connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_schema
                 WHERE name = 'file_search_fts_v9'",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap(),
        0
    );
}

#[test]
fn schema_eight_fulltext_migration_preserves_hits_and_builds_bounded_preview() {
    let directory = tempdir().unwrap();
    let database_path = directory.path().join("search.sqlite");
    let expected_rowid = create_schema_eight_database(&database_path);

    let database = SearchDatabase::open(&database_path).unwrap();
    assert_eq!(
        database
            .connection
            .query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        SCHEMA_VERSION
    );
    assert_eq!(
        database
            .connection
            .query_row("SELECT rowid FROM file_search_fts", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap(),
        expected_rowid
    );
    assert_eq!(
        database
            .connection
            .query_row(
                "SELECT preview FROM file_search_snippets WHERE file_rowid = ?1",
                [expected_rowid],
                |row| row.get::<_, String>(0),
            )
            .unwrap(),
        "preserved needle body"
    );
    let hits = database
        .search(&SearchQuery::global(1, "needle"), &QueryState::default())
        .unwrap()
        .hits;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].path, Path::new("/tmp/legacy.txt"));
}

#[test]
fn schema_ten_migration_adds_path_configuration_without_losing_search_rows() {
    let directory = tempdir().unwrap();
    let database_path = directory.path().join("search.sqlite");
    let database = SearchDatabase::open(&database_path).unwrap();
    database
        .upsert_file(&IndexedFile {
            path: Path::new("/tmp/preserved.txt").to_path_buf(),
            parent_path: Path::new("/tmp").to_path_buf(),
            display_name: "preserved.txt".to_owned(),
            kind: SearchFileKind::File,
            size: 9,
            modified_ms: None,
            accessed_ms: None,
            created_ms: None,
            mime_type: Some("text/plain".to_owned()),
            stage_state: IndexedEntryStageState {
                metadata: EntryStageProgress::Complete,
                content: EntryStageProgress::Complete,
            },
            content: Some("schema ten needle".to_owned()),
            extraction_status: ExtractionStatus::Indexed,
            device: Some(1),
            inode: Some(2),
            mtime_ns: Some(3),
            ctime_ns: Some(4),
            tags: Vec::new(),
        })
        .unwrap();
    database
        .connection
        .execute_batch(
            "DROP TABLE search_root_mounts;
             DROP TABLE search_path_configuration;
             PRAGMA user_version = 9;",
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
    // 途经 schema 12：名称立即可搜，内容等服务后台重新提取。
    assert_eq!(
        database
            .search(&SearchQuery::global(1, "preserved"), &QueryState::default())
            .unwrap()
            .hits
            .len(),
        1
    );
    assert_eq!(
        database
            .entry_stage_state(Path::new("/tmp/preserved.txt"))
            .unwrap()
            .unwrap()
            .content,
        EntryStageProgress::Pending
    );
    assert!(database.read_search_path_configuration().unwrap().is_none());
    assert!(database.read_search_root_mounts().unwrap().is_empty());
}

#[test]
fn schema_twelve_migration_indexes_names_by_any_part_and_queues_content_again() {
    let directory = tempdir().unwrap();
    let database_path = directory.path().join("search.sqlite");
    let database = SearchDatabase::open(&database_path).unwrap();
    for (path, name, status) in [
        (
            "/tmp/年度报告.pdf",
            "年度报告.pdf",
            ExtractionStatus::Indexed,
        ),
        ("/tmp/Ärger.md", "Ärger.md", ExtractionStatus::Unsupported),
    ] {
        database
            .upsert_file(&IndexedFile {
                path: Path::new(path).to_path_buf(),
                parent_path: Path::new("/tmp").to_path_buf(),
                display_name: name.to_owned(),
                kind: SearchFileKind::File,
                size: 9,
                modified_ms: None,
                accessed_ms: None,
                created_ms: None,
                mime_type: None,
                stage_state: IndexedEntryStageState {
                    metadata: EntryStageProgress::Complete,
                    content: EntryStageProgress::Complete,
                },
                content: Some("body".to_owned()),
                extraction_status: status,
                device: Some(1),
                inode: Some(2),
                mtime_ns: Some(3),
                ctime_ns: Some(4),
                tags: Vec::new(),
            })
            .unwrap();
    }
    // 退回 schema 11 的样子：没有规范化名称列，FTS 是默认分词、原样写名称。
    database
        .connection
        .execute_batch(
            "DROP TABLE file_search_fts;
             CREATE VIRTUAL TABLE file_search_fts USING fts5(
                name, content, content = '', contentless_delete = 1, detail = full
             );
             INSERT INTO file_search_fts(rowid, name, content)
                SELECT rowid, display_name, 'body' FROM files;
             ALTER TABLE files DROP COLUMN search_name;
             PRAGMA user_version = 11;",
        )
        .unwrap();
    drop(database);

    let database = SearchDatabase::open(&database_path).unwrap();

    let names = |terms: &str| {
        database
            .search(&SearchQuery::global(1, terms), &QueryState::default())
            .unwrap()
            .hits
            .into_iter()
            .map(|hit| hit.display_name)
            .collect::<Vec<_>>()
    };
    assert_eq!(names("报告"), ["年度报告.pdf"]);
    assert_eq!(names("arger"), ["Ärger.md"]);
    // 已提取内容的文件重新排队；没有内容的不动。
    assert_eq!(
        database
            .entry_stage_state(Path::new("/tmp/年度报告.pdf"))
            .unwrap()
            .unwrap()
            .content,
        EntryStageProgress::Pending
    );
    assert_eq!(
        database
            .entry_stage_state(Path::new("/tmp/Ärger.md"))
            .unwrap()
            .unwrap()
            .content,
        EntryStageProgress::Complete
    );
}

/// 每一步只记自己到达的版本：后面一步失败时，重来会从失败的那一步继续，而不是被跳过。
#[test]
fn an_interrupted_migration_resumes_at_the_failed_step() {
    let directory = tempdir().unwrap();
    let database_path = directory.path().join("search.sqlite");
    let database = SearchDatabase::open(&database_path).unwrap();
    let user_version = |database: &SearchDatabase| {
        database
            .connection
            .query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
            .unwrap()
    };
    // 回到 schema 9，并让 schema 12 那一步读不到 FTS 表而失败。
    database
        .connection
        .execute_batch(
            "DROP TABLE search_root_mounts;
             DROP TABLE search_path_configuration;
             DROP TABLE file_search_fts;
             ALTER TABLE files DROP COLUMN search_name;
             PRAGMA user_version = 9;",
        )
        .unwrap();

    assert!(database.migrate().is_err());
    assert_eq!(user_version(&database), 11);

    database
        .connection
        .execute_batch(
            "CREATE VIRTUAL TABLE file_search_fts USING fts5(
                name, content, content = '', contentless_delete = 1, detail = full
             );",
        )
        .unwrap();
    database.migrate().unwrap();
    assert_eq!(user_version(&database), SCHEMA_VERSION);
}

#[test]
fn schema_nine_create_failure_rolls_back_to_schema_eight() {
    let directory = tempdir().unwrap();
    let database_path = directory.path().join("search.sqlite");
    create_schema_eight_database(&database_path);
    let connection = Connection::open(&database_path).unwrap();
    connection
        .execute_batch("CREATE TABLE file_search_fts_v9(sentinel INTEGER);")
        .unwrap();
    drop(connection);

    assert!(SearchDatabase::open(&database_path).is_err());
    assert_schema_eight_fts_preserved(&database_path, 1);
    let connection = Connection::open(&database_path).unwrap();
    assert_eq!(
        connection
            .query_row(
                "SELECT sql FROM sqlite_schema WHERE name = 'file_search_fts_v9'",
                [],
                |row| row.get::<_, String>(0),
            )
            .unwrap(),
        "CREATE TABLE file_search_fts_v9(sentinel INTEGER)"
    );
}

#[test]
fn schema_nine_validation_failure_rolls_back_to_schema_eight() {
    let directory = tempdir().unwrap();
    let database_path = directory.path().join("search.sqlite");
    create_schema_eight_database(&database_path);
    let connection = Connection::open(&database_path).unwrap();
    connection
        .execute(
            "INSERT INTO file_search_fts(rowid, path, name, content)
             VALUES(999, '/tmp/orphan.txt', 'orphan.txt', 'needle orphan')",
            [],
        )
        .unwrap();
    drop(connection);

    assert!(SearchDatabase::open(&database_path).is_err());
    assert_schema_eight_fts_preserved(&database_path, 2);
    assert_no_migration_fts_table(&database_path);
}

#[test]
fn schema_nine_copy_failure_rolls_back_to_schema_eight() {
    let directory = tempdir().unwrap();
    let database_path = directory.path().join("search.sqlite");
    let file_rowid = create_schema_eight_database(&database_path);
    let connection = Connection::open(&database_path).unwrap();
    connection
        .execute_batch(
            "DROP TABLE file_search_fts;
             CREATE VIRTUAL TABLE file_search_fts
                USING fts5(path UNINDEXED, name, body);",
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO file_search_fts(rowid, path, name, body)
             VALUES(?1, '/tmp/legacy.txt', 'legacy.txt', 'preserved needle body')",
            [file_rowid],
        )
        .unwrap();
    drop(connection);

    assert!(SearchDatabase::open(&database_path).is_err());
    let connection = Connection::open(&database_path).unwrap();
    assert_eq!(
        connection
            .query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        8
    );
    assert_eq!(
        connection
            .query_row("SELECT body FROM file_search_fts", [], |row| {
                row.get::<_, String>(0)
            })
            .unwrap(),
        "preserved needle body"
    );
    assert_eq!(
        connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_schema WHERE name = 'file_search_fts_v9'",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap(),
        0
    );
}

#[test]
fn schema_nine_replace_failure_rolls_back_to_schema_eight() {
    let directory = tempdir().unwrap();
    let database_path = directory.path().join("search.sqlite");
    create_schema_eight_database(&database_path);
    let connection = Connection::open(&database_path).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE file_search_snippets(
                file_rowid INTEGER PRIMARY KEY,
                preview TEXT NOT NULL
             );
             INSERT INTO file_search_snippets VALUES(77, 'sentinel');",
        )
        .unwrap();
    drop(connection);

    assert!(SearchDatabase::open(&database_path).is_err());
    assert_schema_eight_fts_preserved(&database_path, 1);
    assert_no_migration_fts_table(&database_path);
    let connection = Connection::open(&database_path).unwrap();
    assert_eq!(
        connection
            .query_row(
                "SELECT preview FROM file_search_snippets WHERE file_rowid = 77",
                [],
                |row| row.get::<_, String>(0),
            )
            .unwrap(),
        "sentinel"
    );
}

#[test]
fn schema_eleven_migration_resets_skipped_office_content_for_reextraction() {
    let directory = tempdir().unwrap();
    let database_path = directory.path().join("search.sqlite");
    let database = SearchDatabase::open(&database_path).unwrap();
    let skipped_office_file = IndexedFile {
        path: Path::new("/tmp/report.docx").to_path_buf(),
        parent_path: Path::new("/tmp").to_path_buf(),
        display_name: "report.docx".to_owned(),
        kind: SearchFileKind::File,
        size: 9,
        modified_ms: None,
        accessed_ms: None,
        created_ms: None,
        mime_type: Some(
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document".to_owned(),
        ),
        stage_state: IndexedEntryStageState {
            metadata: EntryStageProgress::Complete,
            content: EntryStageProgress::Skipped,
        },
        content: None,
        extraction_status: ExtractionStatus::ResourceBudgetExceeded {
            tool: "pandoc".to_owned(),
        },
        device: Some(1),
        inode: Some(2),
        mtime_ns: Some(3),
        ctime_ns: Some(4),
        tags: Vec::new(),
    };
    let skipped_plain_text_file = IndexedFile {
        path: Path::new("/tmp/legacy.txt").to_path_buf(),
        parent_path: Path::new("/tmp").to_path_buf(),
        display_name: "legacy.txt".to_owned(),
        kind: SearchFileKind::File,
        size: 4,
        modified_ms: None,
        accessed_ms: None,
        created_ms: None,
        mime_type: Some("text/plain".to_owned()),
        stage_state: IndexedEntryStageState {
            metadata: EntryStageProgress::Complete,
            content: EntryStageProgress::Skipped,
        },
        content: None,
        extraction_status: ExtractionStatus::NonUtf8,
        device: Some(5),
        inode: Some(6),
        mtime_ns: Some(7),
        ctime_ns: Some(8),
        tags: Vec::new(),
    };
    database.upsert_file(&skipped_office_file).unwrap();
    database.upsert_file(&skipped_plain_text_file).unwrap();
    database
        .connection
        .execute_batch("PRAGMA user_version = 10;")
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
    assert_eq!(
        database
            .entry_stage_state(Path::new("/tmp/report.docx"))
            .unwrap()
            .expect("migrated office row must stay present")
            .content,
        EntryStageProgress::Pending,
        "office documents skipped by the old extractor must be re-extracted"
    );
    assert_eq!(
        database
            .entry_stage_state(Path::new("/tmp/legacy.txt"))
            .unwrap()
            .expect("control row must stay present")
            .content,
        EntryStageProgress::Pending,
        "schema 13 reads every previously skipped file again"
    );
}

fn indexed_file(path: &str, mime_type: Option<&str>, content: EntryStageProgress) -> IndexedFile {
    let path = Path::new(path).to_path_buf();
    IndexedFile {
        display_name: path.file_name().unwrap().to_string_lossy().into_owned(),
        parent_path: path.parent().unwrap().to_path_buf(),
        path,
        kind: SearchFileKind::File,
        size: 4,
        modified_ms: None,
        accessed_ms: None,
        created_ms: None,
        mime_type: mime_type.map(str::to_owned),
        stage_state: IndexedEntryStageState {
            metadata: EntryStageProgress::Complete,
            content,
        },
        content: (content == EntryStageProgress::Complete).then(|| "body".to_owned()),
        extraction_status: match content {
            EntryStageProgress::Complete => ExtractionStatus::Indexed,
            _ => ExtractionStatus::Unsupported,
        },
        device: Some(1),
        inode: Some(2),
        mtime_ns: Some(3),
        ctime_ns: Some(4),
        tags: Vec::new(),
    }
}

/// 类型改由系统类型库判断后：类型列按名字重算；跳过的、名字定不下类型的、按原文入索引
/// 的网页重新排队，其余不动。
#[test]
fn schema_thirteen_migration_retypes_files_and_queues_what_reads_differently() {
    if !Path::new("/usr/share/mime/mime.cache").exists() {
        return;
    }
    let directory = tempdir().unwrap();
    let database_path = directory.path().join("search.sqlite");
    let database = SearchDatabase::open(&database_path).unwrap();
    for file in [
        indexed_file("/tmp/notes.csv", None, EntryStageProgress::Skipped),
        indexed_file(
            "/tmp/page.html",
            Some("text/html"),
            EntryStageProgress::Complete,
        ),
        indexed_file(
            "/tmp/plain.txt",
            Some("text/plain"),
            EntryStageProgress::Complete,
        ),
        indexed_file("/tmp/runme", None, EntryStageProgress::Complete),
    ] {
        database.upsert_file(&file).unwrap();
    }
    // 只跑第 13 步：打开旧库会一路迁到最新，schema 14 会把按文字读过的文件也排队。
    database
        .migrate_content_types(&MimeDatabase::system())
        .unwrap();

    let state = |path: &str| {
        database
            .entry_stage_state(Path::new(path))
            .unwrap()
            .unwrap()
            .content
    };
    let mime_type = |path: &str| -> Option<String> {
        database
            .connection
            .query_row(
                "SELECT mime_type FROM files WHERE path = ?1",
                [path_to_storage(Path::new(path))],
                |row| row.get(0),
            )
            .unwrap()
    };
    assert_eq!(state("/tmp/notes.csv"), EntryStageProgress::Pending);
    assert_eq!(mime_type("/tmp/notes.csv").as_deref(), Some("text/csv"));
    assert_eq!(state("/tmp/page.html"), EntryStageProgress::Pending);
    assert_eq!(state("/tmp/plain.txt"), EntryStageProgress::Complete);
    assert_eq!(mime_type("/tmp/plain.txt").as_deref(), Some("text/plain"));
    assert_eq!(state("/tmp/runme"), EntryStageProgress::Pending);
    assert_eq!(mime_type("/tmp/runme"), None);
}

/// 文字类正文改成「转出来不像文字的不存、按字节截断」后：按文字读过正文的文件（纯文本、
/// 网页）重新排队；pdf 不是按文字读的，没存正文的也不受影响，都不动。
#[test]
fn schema_fourteen_migration_queues_content_read_as_text_again() {
    if !Path::new("/usr/share/mime/mime.cache").exists() {
        return;
    }
    let directory = tempdir().unwrap();
    let database_path = directory.path().join("search.sqlite");
    let database = SearchDatabase::open(&database_path).unwrap();
    for file in [
        indexed_file(
            "/tmp/game.resS",
            Some("text/plain"),
            EntryStageProgress::Complete,
        ),
        indexed_file(
            "/tmp/page.html",
            Some("text/html"),
            EntryStageProgress::Complete,
        ),
        indexed_file(
            "/tmp/report.pdf",
            Some("application/pdf"),
            EntryStageProgress::Complete,
        ),
        indexed_file(
            "/tmp/binary.txt",
            Some("text/plain"),
            EntryStageProgress::Skipped,
        ),
    ] {
        database.upsert_file(&file).unwrap();
    }
    database
        .connection
        .execute_batch("PRAGMA user_version = 13;")
        .unwrap();
    drop(database);

    let database = SearchDatabase::open(&database_path).unwrap();

    let state = |path: &str| {
        database
            .entry_stage_state(Path::new(path))
            .unwrap()
            .unwrap()
            .content
    };
    assert_eq!(state("/tmp/game.resS"), EntryStageProgress::Pending);
    assert_eq!(state("/tmp/page.html"), EntryStageProgress::Pending);
    assert_eq!(state("/tmp/report.pdf"), EntryStageProgress::Complete);
    assert_eq!(state("/tmp/binary.txt"), EntryStageProgress::Skipped);
    assert_eq!(
        database
            .connection
            .query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        SCHEMA_VERSION
    );
}
