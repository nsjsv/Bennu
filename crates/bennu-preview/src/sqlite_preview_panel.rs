//! SQLite 预览面板（表列表/数据网格/SQL 查询）：自 app-ui
//! view/sqlite_preview_panel.rs 下沉。标签行（segmented_choice_row，设置
//! 窗口共用词汇）与滚动接线、拖拽结束事件经参数由宿主注入，其余逐字节
//! 保真。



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

