use std::path::Path;

use rusqlite::Connection;

use super::*;

fn database(path: &Path) -> Database {
    Database::open(&Source::open_path(path).unwrap()).unwrap()
}

fn create(path: &Path, sql: &str) {
    Connection::open(path).unwrap().execute_batch(sql).unwrap();
}

#[test]
fn lists_user_tables_with_row_counts() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sample.db");
    create(
        &path,
        "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT, avatar BLOB, score REAL);
         INSERT INTO users (name, avatar, score) VALUES ('alice', x'010203', 1.5);
         CREATE TABLE logs (id INTEGER PRIMARY KEY);
         CREATE TABLE \"weird\"\"name\" (id INTEGER);",
    );

    let tables = database(&path).tables().unwrap();
    let names: Vec<&str> = tables.iter().map(|table| table.name.as_str()).collect();
    assert_eq!(names, ["logs", "users", "weird\"name"]);
    assert_eq!(tables[1].row_count, Some(1));
}

#[test]
fn files_that_are_not_databases_fail_and_empty_files_are_empty_databases() {
    let directory = tempfile::tempdir().unwrap();
    let fake = directory.path().join("fake.db");
    std::fs::write(&fake, b"definitely not a sqlite database").unwrap();
    assert!(Database::open(&Source::open_path(&fake).unwrap())
        .and_then(|database| database.tables())
        .is_err());

    let empty = directory.path().join("empty.db");
    std::fs::write(&empty, b"").unwrap();
    assert!(database(&empty).tables().unwrap().is_empty());
}

#[test]
fn table_rows_stop_at_the_limit() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("many.db");
    let connection = Connection::open(&path).unwrap();
    connection
        .execute_batch("CREATE TABLE items (id INTEGER PRIMARY KEY);")
        .unwrap();
    for id in 0..(ROW_LIMIT as i64 + 50) {
        connection
            .execute("INSERT INTO items (id) VALUES (?1)", [id])
            .unwrap();
    }
    drop(connection);
    let database = database(&path);

    let table = database.table("items").unwrap();
    assert_eq!(table.columns, ["id"]);
    assert_eq!(table.rows.len(), ROW_LIMIT);
    assert!(table.truncated);
    let query = database.rows("SELECT id FROM items").unwrap();
    assert_eq!(query.rows.len(), ROW_LIMIT);
    assert!(query.truncated);
}

#[test]
fn every_value_type_comes_back() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("values.db");
    create(
        &path,
        "CREATE TABLE mixed (a INTEGER, b TEXT, c BLOB, d REAL);
         INSERT INTO mixed VALUES (7, 'text', x'0102', 3.5);
         INSERT INTO mixed VALUES (NULL, NULL, NULL, NULL);",
    );

    let table = database(&path).table("mixed").unwrap();
    assert_eq!(table.columns, ["a", "b", "c", "d"]);
    assert!(!table.truncated);
    assert_eq!(
        table.rows,
        [
            vec![
                SqliteCell::Integer(7),
                SqliteCell::Text("text".to_owned()),
                SqliteCell::Blob(2),
                SqliteCell::Real(3.5),
            ],
            vec![SqliteCell::Null; 4],
        ]
    );
}

/// 一格只显示 64 个字（中间省略）：长文本留下的头尾足够显示得和原文一模一样。
#[test]
fn long_text_keeps_its_head_and_tail() {
    let text: String = (0..1000)
        .map(|index| char::from(b'a' + (index % 26) as u8))
        .collect();
    let kept = shortened(&text);
    assert_eq!(kept.chars().count(), CELL_TEXT_KEPT_CHARS * 2 + 1);
    assert!(text.starts_with(kept.split('…').next().unwrap()));
    assert!(text.ends_with(kept.split('…').nth(1).unwrap()));

    let chinese = "汉".repeat(CELL_TEXT_KEPT_CHARS * 2);
    assert_eq!(shortened(&chinese), chinese);
    assert_eq!(
        shortened(&"汉".repeat(300)).chars().count(),
        CELL_TEXT_KEPT_CHARS * 2 + 1
    );
}

#[test]
fn writes_are_rejected_and_the_file_is_untouched() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("readonly.db");
    create(
        &path,
        "CREATE TABLE items (id INTEGER); INSERT INTO items VALUES (1);",
    );
    let before = std::fs::read(&path).unwrap();

    let database = database(&path);
    assert!(database.rows("INSERT INTO items VALUES (2)").is_err());
    assert!(database.rows("DROP TABLE items").is_err());
    drop(database);

    assert_eq!(std::fs::read(&path).unwrap(), before);
}

/// `ATTACH` 一律不行：开不了别的文件，也建不了能写的内存库。
#[test]
fn attaching_other_databases_is_refused() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("main.db");
    let other = directory.path().join("other.db");
    create(&path, "CREATE TABLE items (id INTEGER);");
    create(&other, "CREATE TABLE secrets (id INTEGER);");
    let database = database(&path);

    let attach = format!("ATTACH '{}' AS other", other.display());
    assert!(database.rows(&attach).is_err());
    assert!(database.rows("ATTACH ':memory:' AS scratch").is_err());
}

#[test]
fn sql_errors_and_statements_without_tables_are_reported() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("pragma.db");
    create(&path, "CREATE TABLE items (id INTEGER);");
    let database = database(&path);

    assert!(database.rows("SELECT * FROM missing_table").is_err());
    let pragma = database.rows("PRAGMA user_version").unwrap();
    assert_eq!(pragma.columns, ["user_version"]);
    assert_eq!(pragma.rows, [vec![SqliteCell::Integer(0)]]);
}

/// WAL 模式的库照样能看（看的是已经合并进主文件的内容），文件不被改动。
#[test]
fn databases_in_wal_mode_open_without_touching_the_file() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("wal.db");
    let connection = Connection::open(&path).unwrap();
    connection
        .execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE items (id INTEGER);
             INSERT INTO items VALUES (1);
             PRAGMA wal_checkpoint(TRUNCATE);",
        )
        .unwrap();

    let before = std::fs::read(&path).unwrap();
    assert_eq!(before[18..20], [WAL_FORMAT, WAL_FORMAT]);

    let table = database(&path).table("items").unwrap();
    assert_eq!(table.rows, [vec![SqliteCell::Integer(1)]]);
    assert_eq!(std::fs::read(&path).unwrap(), before);
    drop(connection);
}

#[test]
fn a_table_that_cannot_be_counted_does_not_hide_the_others() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("extension.db");
    create(
        &path,
        "CREATE TABLE users (id INTEGER);
         INSERT INTO users VALUES (1);
         PRAGMA writable_schema = ON;
         INSERT INTO sqlite_schema (type, name, tbl_name, rootpage, sql)
         VALUES ('table', 'places', 'places', 0, 'CREATE VIRTUAL TABLE places USING spatial(x)');",
    );
    let database = database(&path);
    let tables = database.tables().unwrap();
    let summary: Vec<_> = tables
        .iter()
        .map(|table| (table.name.as_str(), table.row_count))
        .collect();
    assert_eq!(summary, [("places", None), ("users", Some(1))]);
    let reason = database.table("places").unwrap_err().to_string();
    assert!(reason.contains("no such module: spatial"), "{reason}");
}
