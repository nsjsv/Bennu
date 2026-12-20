//! SQLite 预览：数据库文件交给解码进程只读打开（见 `sandboxed_decoding`），这里只拿回表和行。

use std::path::{Path, PathBuf};

use sandboxed_decoding::{DecoderPool, SourceFile};

pub(crate) use sandboxed_decoding::protocol::{SqliteCell, SqliteRows, SqliteTableSummary};

#[derive(Debug, Clone)]
pub struct SqliteDatabasePreview {
    pub tables: Vec<SqliteTableSummary>,
}

#[derive(Debug, Clone)]
pub struct SqliteTableData {
    pub table: String,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<SqliteCell>>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SqlitePreviewTab {
    Tables,
    Sql,
}

#[derive(Debug, Clone)]
pub enum SqlitePreviewMessage {
    TabSelected(SqlitePreviewTab),
    TableFilterChanged(String),
    TableSelected(String),
    TableDataLoaded(u64, Result<SqliteTableData, String>),
    SqlTextChanged(String),
    SqlSubmitted,
    SqlFinished(u64, Result<SqliteRows, String>),
    /// Tondo 的分栏拖着报的表列表宽（逻辑像素）：分栏自己守着两边的最小宽。
    TablesResized(f32),
}

pub(crate) async fn load_sqlite_preview(path: PathBuf) -> Result<SqliteDatabasePreview, String> {
    let tables = DecoderPool::shared()
        .sqlite_tables(&open(&path)?)
        .await
        .map_err(|error| error.to_string())?;
    Ok(SqliteDatabasePreview { tables })
}

pub(crate) async fn load_sqlite_table_data(
    path: PathBuf,
    table: String,
) -> Result<SqliteTableData, String> {
    let SqliteRows {
        columns,
        rows,
        truncated,
    } = DecoderPool::shared()
        .sqlite_table(&open(&path)?, table.clone())
        .await
        .map_err(|error| error.to_string())?;
    Ok(SqliteTableData {
        table,
        columns,
        rows,
        truncated,
    })
}

pub(crate) async fn run_sqlite_sql(path: PathBuf, sql: String) -> Result<SqliteRows, String> {
    DecoderPool::shared()
        .sqlite_sql(&open(&path)?, sql)
        .await
        .map_err(|error| error.to_string())
}

fn open(path: &Path) -> Result<SourceFile, String> {
    SourceFile::open(path).map_err(|error| format!("Could not open database: {error}"))
}
