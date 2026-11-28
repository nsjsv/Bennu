//! 任务队列：用户发起的文件操作的持久记录。可恢复传输的日志表与租约在
//! `recoverable_transfer`，同样挂在 `TaskQueueStore` 上。

use std::path::Path;

use rusqlite::{params, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};

use crate::database::{current_time_ms, StateDatabase};
use crate::{StoreError, StoreResult, StoredPath, StoredTransferConflictStrategy};

pub(crate) const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS task_queue (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    operation_kind TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    status TEXT NOT NULL,
    progress_fraction REAL,
    error TEXT,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
);
"#;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredTransfer {
    pub source: StoredPath,
    pub target: StoredPath,
    #[serde(default)]
    pub conflict_strategy: StoredTransferConflictStrategy,
}

/// 库里只记以后还要接着做的复制、移动（复制副本也记成复制）。别的任务做完就算，重启后不会再做，不写库。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StoredOperation {
    Copy {
        transfers: Vec<StoredTransfer>,
        #[serde(default)]
        recovery_version: Option<u32>,
    },
    Move {
        transfers: Vec<StoredTransfer>,
        #[serde(default)]
        recovery_version: Option<u32>,
    },
}

impl StoredOperation {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Copy { .. } => "copy",
            Self::Move { .. } => "move",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
/// 只有没做完的状态：任务一到终态，它的行就删掉。
pub enum StoredTaskStatus {
    Pending,
    Running,
    Paused,
    Canceling,
    RecoveryPending,
}

impl StoredTaskStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Paused => "paused",
            Self::Canceling => "canceling",
            Self::RecoveryPending => "recovery_pending",
        }
    }

    fn parse(status: String) -> StoreResult<Self> {
        match status.as_str() {
            "pending" => Ok(Self::Pending),
            "running" => Ok(Self::Running),
            "paused" => Ok(Self::Paused),
            "canceling" => Ok(Self::Canceling),
            "recovery_pending" => Ok(Self::RecoveryPending),
            _ => Err(StoreError::InvalidStatus(status)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StoredProgress {
    pub fraction: Option<f64>,
}

impl StoredProgress {
    pub fn pending() -> Self {
        Self { fraction: None }
    }

    pub fn with_fraction(fraction: f64) -> Self {
        Self {
            fraction: Some(fraction.clamp(0.0, 1.0)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredTask {
    pub id: u64,
    pub operation: StoredOperation,
    pub status: StoredTaskStatus,
    pub progress: StoredProgress,
    pub error: Option<String>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StoredInterruptedRecoverableTask {
    pub task_id: u64,
    pub status: StoredTaskStatus,
    pub progress: StoredProgress,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TaskQueueStore {
    pub(crate) database: StateDatabase,
}

impl From<StateDatabase> for TaskQueueStore {
    fn from(database: StateDatabase) -> Self {
        Self { database }
    }
}

impl TaskQueueStore {
    pub fn new(db_path: impl AsRef<Path>) -> StoreResult<Self> {
        StateDatabase::open(db_path).map(Self::from)
    }

    /// 进程里的设置、会话、关机提交与任务队列共用这一个数据库句柄。
    pub fn database(&self) -> &StateDatabase {
        &self.database
    }

    pub fn db_path(&self) -> &Path {
        self.database.path()
    }

    pub fn read_task(&self, id: u64) -> StoreResult<Option<StoredTask>> {
        let connection = self.database.read();
        let mut statement = connection.prepare(
            "SELECT id, payload_json, status, progress_fraction, error, created_at_ms, updated_at_ms
             FROM task_queue
             WHERE id = ?1",
        )?;
        let row = statement
            .query_row(params![id], task_row_from_sql)
            .optional()?;
        row.map(StoredTask::try_from).transpose()
    }

    pub fn read_tasks(&self) -> StoreResult<Vec<StoredTask>> {
        let mut tasks = Vec::new();
        let mut invalid_task_ids = Vec::new();
        {
            let connection = self.database.read();
            let mut statement = connection.prepare(
                "SELECT id, payload_json, status, progress_fraction, error, created_at_ms, updated_at_ms
                 FROM task_queue
                 ORDER BY id ASC",
            )?;
            let rows = statement.query_map([], task_row_from_sql)?;
            for row in rows {
                let task_row = row?;
                let id = task_row.id;
                // 读不懂的行（旧版本的任务种类、日志格式或状态）一律删掉：没有谁还能接着做它。
                match StoredTask::try_from(task_row) {
                    Ok(task) => tasks.push(task),
                    Err(StoreError::Json(_) | StoreError::InvalidStatus(_)) => {
                        invalid_task_ids.push(id)
                    }
                    Err(error) => return Err(error),
                }
            }
        }
        if !invalid_task_ids.is_empty() {
            let connection = self.database.write();
            for id in invalid_task_ids {
                connection.execute("DELETE FROM task_queue WHERE id = ?1", params![id])?;
            }
        }
        Ok(tasks)
    }

    /// 所有任务的 id，不解析任务内容：库每次被写都可能来问，而一个大复制任务的清单能有几十 MB。
    pub fn read_task_ids(&self) -> StoreResult<Vec<u64>> {
        let connection = self.database.read();
        let mut statement = connection.prepare("SELECT id FROM task_queue ORDER BY id ASC")?;
        let ids = statement.query_map([], |row| row.get::<_, i64>(0))?;
        ids.map(|id| sqlite_id_to_u64(id?)).collect()
    }

    pub fn update_status(&self, id: u64, status: StoredTaskStatus) -> StoreResult<()> {
        let connection = self.database.write();
        connection.execute(
            "UPDATE task_queue SET status = ?1, updated_at_ms = ?2 WHERE id = ?3",
            params![status.as_str(), current_time_ms(), id],
        )?;
        Ok(())
    }

    pub fn update_task_state(
        &self,
        id: u64,
        status: StoredTaskStatus,
        progress: StoredProgress,
        error: Option<&str>,
    ) -> StoreResult<()> {
        let connection = self.database.write();
        connection.execute(
            "UPDATE task_queue
             SET status = ?1, progress_fraction = ?2, error = ?3, updated_at_ms = ?4
             WHERE id = ?5",
            params![
                status.as_str(),
                progress.fraction,
                error,
                current_time_ms(),
                id
            ],
        )?;
        Ok(())
    }

    pub fn delete_tasks(&self, ids: &[u64]) -> StoreResult<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let mut connection = self.database.write();
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        {
            let mut statement = transaction.prepare("DELETE FROM task_queue WHERE id = ?1")?;
            for id in ids {
                statement.execute(params![id])?;
            }
        }
        transaction.commit()?;
        Ok(())
    }
}

/// 旧版本留下的终态行、不能接着做的任务的行，打开库时一次删掉（外键级联带走它们的日志与清单）。
pub(crate) fn delete_rows_nothing_resumes(
    connection: &rusqlite::Connection,
) -> rusqlite::Result<()> {
    connection.execute(
        "DELETE FROM task_queue
         WHERE status IN ('completed', 'failed', 'canceled')
            OR operation_kind NOT IN ('copy', 'move')",
        [],
    )?;
    Ok(())
}

struct TaskRow {
    id: i64,
    payload_json: String,
    status: String,
    progress_fraction: Option<f64>,
    error: Option<String>,
    created_at_ms: i64,
    updated_at_ms: i64,
}

impl TryFrom<TaskRow> for StoredTask {
    type Error = StoreError;

    fn try_from(row: TaskRow) -> StoreResult<Self> {
        Ok(Self {
            id: sqlite_id_to_u64(row.id)?,
            operation: serde_json::from_str(&row.payload_json)?,
            status: StoredTaskStatus::parse(row.status)?,
            progress: StoredProgress {
                fraction: row.progress_fraction,
            },
            error: row.error,
            created_at_ms: row.created_at_ms,
            updated_at_ms: row.updated_at_ms,
        })
    }
}

fn task_row_from_sql(row: &rusqlite::Row<'_>) -> rusqlite::Result<TaskRow> {
    Ok(TaskRow {
        id: row.get(0)?,
        payload_json: row.get(1)?,
        status: row.get(2)?,
        progress_fraction: row.get(3)?,
        error: row.get(4)?,
        created_at_ms: row.get(5)?,
        updated_at_ms: row.get(6)?,
    })
}

pub(crate) fn sqlite_id_to_u64(id: i64) -> StoreResult<u64> {
    u64::try_from(id).map_err(|_| StoreError::InvalidTaskId(id))
}
