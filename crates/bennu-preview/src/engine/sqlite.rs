//! SQLite 预览交互状态与消息处理：自 app-ui 的
//! preview_state/sqlite.rs 迁入（impl FileBrowser → impl PreviewEngine，
//! 逐字节保真；命令构造改为 PreviewMessage）。

use std::path::PathBuf;

use crate::task::Task;

use crate::preview::{PreviewContent, PreviewState};
use crate::preview_message::PreviewMessage;
use crate::sqlite_preview::{
    SqliteDatabasePreview, SqlitePreviewMessage, SqlitePreviewTab, SqliteRows, SqliteTableData,
};

/// SQLite 预览的交互状态：随预览会话在 `start_sqlite_preview` 重建。
pub struct SqlitePreviewState {
    pub path: PathBuf,
    pub generation: u64,
    pub active_tab: SqlitePreviewTab,
    pub selected_table: Option<String>,
    pub table_loading: bool,
    pub table_data: Option<SqliteTableData>,
    pub sql_text: String,
    pub sql_running: bool,
    pub sql_result: Option<Result<SqliteRows, String>>,
    pub table_filter: String,
    pub tables_width: f32,
}

/// 表列表默认宽度；拖动分隔条后随会话保持。
pub(crate) const SQLITE_DEFAULT_TABLES_WIDTH: f32 = 240.0;
pub(crate) const SQLITE_TABLES_MIN_WIDTH: f32 = 140.0;
pub(crate) const SQLITE_DATA_MIN_WIDTH: f32 = 320.0;

fn sqlite_table_data_command(
    path: PathBuf,
    table: String,
    generation: u64,
) -> Task<PreviewMessage> {
    Task::perform(
        crate::sqlite_preview::load_sqlite_table_data(path.clone(), table.clone()),
        move |outcome| {
            PreviewMessage::SqlitePreview(SqlitePreviewMessage::TableDataLoaded(
                generation, outcome,
            ))
        },
    )
}

fn sqlite_sql_command(path: PathBuf, sql: String, generation: u64) -> Task<PreviewMessage> {
    Task::perform(
        crate::sqlite_preview::run_sqlite_sql(path.clone(), sql),
        move |outcome| {
            PreviewMessage::SqlitePreview(SqlitePreviewMessage::SqlFinished(generation, outcome))
        },
    )
}

impl super::PreviewEngine {
    pub(crate) fn start_sqlite_preview(
        &mut self,
        path: PathBuf,
        preview: &SqliteDatabasePreview,
    ) -> Task<PreviewMessage> {
        self.sqlite_preview_generation = self.sqlite_preview_generation.wrapping_add(1);
        let generation = self.sqlite_preview_generation;
        let mut state = SqlitePreviewState {
            path: path.clone(),
            generation,
            active_tab: SqlitePreviewTab::Tables,
            table_filter: String::new(),
            sql_text: String::new(),
            tables_width: SQLITE_DEFAULT_TABLES_WIDTH,
            selected_table: None,
            table_loading: false,
            table_data: None,
            sql_running: false,
            sql_result: None,
        };
        let command = match preview.tables.first() {
            // 自动选中第一个表并加载数据。
            Some(summary) => {
                state.selected_table = Some(summary.name.clone());
                state.table_loading = true;
                sqlite_table_data_command(path, summary.name.clone(), generation)
            }
            None => Task::none(),
        };
        self.sqlite_preview = Some(state);
        command
    }

    pub(crate) fn handle_sqlite_preview_message(
        &mut self,
        message: SqlitePreviewMessage,
    ) -> Task<PreviewMessage> {
        match message {
            SqlitePreviewMessage::TabSelected(tab) => {
                if let Some(state) = self.active_sqlite_preview_mut() {
                    state.active_tab = tab;
                }
                Task::none()
            }
            SqlitePreviewMessage::TablesResized(width) => {
                if let Some(state) = self.active_sqlite_preview_mut() {
                    state.tables_width = width;
                }
                Task::none()
            }
            SqlitePreviewMessage::TableFilterChanged(filter) => {
                if let Some(state) = self.active_sqlite_preview_mut() {
                    state.table_filter = filter;
                }
                Task::none()
            }
            SqlitePreviewMessage::SqlTextChanged(text) => {
                if let Some(state) = self.active_sqlite_preview_mut() {
                    state.sql_text = text;
                }
                Task::none()
            }
            SqlitePreviewMessage::SqlSubmitted => {
                let Some(state) = self.active_sqlite_preview_mut() else {
                    return Task::none();
                };
                if state.sql_running {
                    return Task::none();
                }
                let sql = state.sql_text.trim().to_owned();
                if sql.is_empty() {
                    return Task::none();
                }
                let generation = state.generation;
                let path = state.path.clone();
                state.sql_running = true;
                sqlite_sql_command(path, sql, generation)
            }
            SqlitePreviewMessage::TableSelected(table) => {
                let Some(state) = self.active_sqlite_preview_mut() else {
                    return Task::none();
                };
                if state.selected_table.as_deref() == Some(table.as_str()) {
                    return Task::none();
                }
                let generation = state.generation;
                let path = state.path.clone();
                state.selected_table = Some(table.clone());
                state.table_loading = true;
                state.table_data = None;
                sqlite_table_data_command(path, table, generation)
            }
            SqlitePreviewMessage::TableDataLoaded(generation, outcome) => {
                let Some(state) = self.active_sqlite_preview_mut() else {
                    return Task::none();
                };
                if state.generation != generation || !state.table_loading {
                    return Task::none();
                }
                // 切表竞态：过期表的数据到达时保留 loading 状态等当前表。
                if let Ok(data) = &outcome {
                    if state.selected_table.as_deref() != Some(data.table.as_str()) {
                        return Task::none();
                    }
                }
                state.table_loading = false;
                state.table_data = outcome.ok();
                Task::none()
            }
            SqlitePreviewMessage::SqlFinished(generation, outcome) => {
                let Some(state) = self.active_sqlite_preview_mut() else {
                    return Task::none();
                };
                if state.generation != generation || !state.sql_running {
                    return Task::none();
                }
                state.sql_running = false;
                state.sql_result = Some(outcome);
                Task::none()
            }
        }
    }

    /// 只有当前预览确实是 SQLite 文件时才返回状态，防止过期消息写进其他预览。
    pub(crate) fn active_sqlite_preview_mut(&mut self) -> Option<&mut SqlitePreviewState> {
        if matches!(
            self.preview,
            Some(PreviewState::Ready(PreviewContent::Sqlite(_)))
        ) {
            self.sqlite_preview.as_mut()
        } else {
            None
        }
    }

    pub(crate) fn clear_sqlite_preview(&mut self) {
        self.sqlite_preview = None;
    }
}
