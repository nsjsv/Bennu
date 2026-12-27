//! SQLite 预览经真 `bennu-decoder` 进程（锁死以后）：SQLite 用到的系统调用都在允许表里，库是只读的，
//! 开不了别的文件。

use std::path::PathBuf;

use rusqlite::Connection;
use sandboxed_decoding::protocol::SqliteCell;
use sandboxed_decoding::{DecodeError, DecoderPool, SourceFile};

fn pool() -> DecoderPool {
    DecoderPool::with_program(Ok(PathBuf::from(env!("CARGO_BIN_EXE_bennu-decoder"))))
}

#[tokio::test(flavor = "multi_thread")]
async fn databases_are_read_in_the_locked_down_process() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sample.db");
    let other = directory.path().join("other.db");
    Connection::open(&path)
        .unwrap()
        .execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT);
             INSERT INTO users (name) VALUES ('alice'), ('bob');
             CREATE TABLE logs (id INTEGER);
             PRAGMA wal_checkpoint(TRUNCATE);",
        )
        .unwrap();
    Connection::open(&other)
        .unwrap()
        .execute_batch("CREATE TABLE secrets (id INTEGER);")
        .unwrap();
    let before = std::fs::read(&path).unwrap();
    let pool = pool();
    let database = SourceFile::open(&path).unwrap();

    let tables = pool.sqlite_tables(&database).await.unwrap();
    let summary: Vec<(&str, Option<u64>)> = tables
        .iter()
        .map(|table| (table.name.as_str(), table.row_count))
        .collect();
    assert_eq!(summary, [("logs", Some(0)), ("users", Some(2))]);

    let users = pool
        .sqlite_table(&database, "users".to_owned())
        .await
        .unwrap();
    assert_eq!(users.columns, ["id", "name"]);
    assert_eq!(users.rows[1][1], SqliteCell::Text("bob".to_owned()));

    let counted = pool
        .sqlite_sql(
            &database,
            "SELECT COUNT(*) FROM users WHERE name LIKE 'a%'".to_owned(),
        )
        .await
        .unwrap();
    assert_eq!(counted.rows, [vec![SqliteCell::Integer(1)]]);

    for refused in [
        "DELETE FROM users".to_owned(),
        format!("ATTACH '{}' AS other", other.display()),
    ] {
        let outcome = pool.sqlite_sql(&database, refused.clone()).await;
        assert!(
            matches!(outcome, Err(DecodeError::Failed(_))),
            "{refused}: {outcome:?}"
        );
    }
    assert_eq!(std::fs::read(&path).unwrap(), before);
}
