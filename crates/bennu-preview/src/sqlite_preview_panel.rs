//! 表格里一格写什么。

use crate::sqlite_preview::SqliteCell;

pub(crate) fn cell_text(value: &SqliteCell) -> String {
    match value {
        SqliteCell::Null => "NULL".to_owned(),
        SqliteCell::Integer(value) => value.to_string(),
        SqliteCell::Real(value) => value.to_string(),
        SqliteCell::Text(value) => value.clone(),
        SqliteCell::Blob(size) => format!("<BLOB {size} bytes>"),
    }
}
