//! SQLite 预览：数据库文件交给解码进程只读打开（见 `sandboxed_decoding`），这里只拿回表和行。

use bennu_localization::io_error_text;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sandboxed_decoding::protocol::{SqliteCell, SqliteRows};
use sandboxed_decoding::{DecoderPool, SourceFile};
use tondo_ui::Records;

use crate::unreadable::MediaSort;

pub(crate) use sandboxed_decoding::protocol::SqliteTableSummary;

#[derive(Debug, Clone)]
pub struct SqliteDatabasePreview {
    pub tables: Vec<SqliteTableSummary>,
}

/// 查出来的几行，备好了直接画。
#[derive(Debug, Clone)]
pub struct QueriedRows {
    /// 不出结果的语句连表头也没有。
    pub records: Option<Arc<Records>>,
    /// 后面还有，没读。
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
    TableRowsLoaded {
        generation: u64,
        table: String,
        rows: Result<QueriedRows, String>,
    },
    SqlTextChanged(String),
    SqlSubmitted,
    SqlFinished(u64, Result<QueriedRows, String>),
    /// Tondo 的分栏拖着报的表列表宽（逻辑像素）：分栏自己守着两边的最小宽。
    TablesResized(f32),
}

pub(crate) async fn load_sqlite_preview(path: PathBuf) -> Result<SqliteDatabasePreview, String> {
    let tables = DecoderPool::shared()
        .sqlite_tables(&open(&path)?)
        .await
        .map_err(|error| MediaSort::Database.not_decoded(&path, &error))?;
    Ok(SqliteDatabasePreview { tables })
}

pub(crate) async fn load_sqlite_table_rows(
    path: PathBuf,
    table: String,
) -> Result<QueriedRows, String> {
    let rows = DecoderPool::shared()
        .sqlite_table(&open(&path)?, table)
        .await;
    rows.map(QueriedRows::from)
        .map_err(|error| error.to_string())
}

pub(crate) async fn run_sqlite_sql(path: PathBuf, sql: String) -> Result<QueriedRows, String> {
    let rows = DecoderPool::shared().sqlite_sql(&open(&path)?, sql).await;
    rows.map(QueriedRows::from)
        .map_err(|error| error.to_string())
}

impl From<SqliteRows> for QueriedRows {
    fn from(queried: SqliteRows) -> Self {
        let cells = queried.rows.into_iter();
        let cells = cells.map(|row| row.into_iter().map(cell_text).collect());
        let truncated = queried.truncated;
        let records = (!queried.columns.is_empty()).then(|| {
            let rows = std::iter::once(queried.columns).chain(cells);
            Arc::new(Records::new(rows))
        });
        Self { records, truncated }
    }
}

fn cell_text(value: SqliteCell) -> String {
    match value {
        SqliteCell::Null => "NULL".to_owned(),
        SqliteCell::Integer(value) => value.to_string(),
        SqliteCell::Real(value) => value.to_string(),
        SqliteCell::Text(value) => value,
        SqliteCell::Blob(size) => format!("<BLOB {size} bytes>"),
    }
}

fn open(path: &Path) -> Result<SourceFile, String> {
    SourceFile::open(path).map_err(|error| io_error_text(&error))
}
