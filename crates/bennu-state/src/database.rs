//! 每进程对同一个 `state.sqlite` 只持有一份连接、只建一次表。
//!
//! 旧实现每次调用都 `Connection::open` 再设三条 PRAGMA，启动时还会为每个读取方重复建表。
//! 现在按路径登记句柄：同一进程里谁先打开谁负责初始化，之后拿到的都是同一份。登记表只存
//! 弱引用：测试每个用例一个临时库，强引用会把文件描述符留到进程结束；真实进程在入口处
//! 持有一份句柄，启动期零散的读取就不会反复重建。
//!
//! 一写一读两条连接：WAL 下读者不被写者阻塞。界面线程会读任务表（队列监督），不能被后台
//! 大批量清单落盘的长事务卡住，所以读取不与写入共用一把锁。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::Connection;

use crate::StoreResult;

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

static OPEN_DATABASES: Mutex<BTreeMap<PathBuf, Weak<OpenDatabase>>> = Mutex::new(BTreeMap::new());

#[derive(Debug)]
struct OpenDatabase {
    path: PathBuf,
    writer: Mutex<Connection>,
    reader: Mutex<Connection>,
}

#[derive(Debug, Clone)]
pub struct StateDatabase {
    open: Arc<OpenDatabase>,
}

impl StateDatabase {
    pub fn open(path: impl AsRef<Path>) -> StoreResult<Self> {
        let path = registry_key(path.as_ref())?;
        // 持登记表锁完成初始化：同一路径的并发 open 只会有一个负责建表。
        let mut open_databases = OPEN_DATABASES
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(open) = open_databases.get(&path).and_then(Weak::upgrade) {
            return Ok(Self { open });
        }
        let open = Arc::new(OpenDatabase::create(path.clone())?);
        open_databases.retain(|_, released| released.strong_count() > 0);
        open_databases.insert(path, Arc::downgrade(&open));
        Ok(Self { open })
    }

    pub fn path(&self) -> &Path {
        &self.open.path
    }

    pub(crate) fn write(&self) -> MutexGuard<'_, Connection> {
        lock_connection(&self.open.writer)
    }

    /// 只读连接设了 `query_only`：误把写入放到这里会立即报错，而不是悄悄绕过写锁。
    pub(crate) fn read(&self) -> MutexGuard<'_, Connection> {
        lock_connection(&self.open.reader)
    }
}

impl OpenDatabase {
    fn create(path: PathBuf) -> StoreResult<Self> {
        let writer = open_connection(&path)?;
        let has_tables: bool = writer.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type = 'table')",
            [],
            |row| row.get(0),
        )?;
        if !has_tables {
            // 新库在建表前设就直接生效；旧库见 `convert_to_incremental_vacuum`。
            writer.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
        }
        writer.pragma_update(None, "journal_mode", "WAL")?;
        for schema in [
            crate::task_queue::SCHEMA_SQL,
            crate::recoverable_transfer::SCHEMA_SQL,
            crate::user_settings::SCHEMA_SQL,
            crate::browser_session::SCHEMA_SQL,
            crate::transfer_history::SCHEMA_SQL,
            crate::command_outputs::SCHEMA_SQL,
        ] {
            writer.execute_batch(schema)?;
        }
        crate::recoverable_transfer::drop_verification_column(&writer)?;
        unless_unwritable(crate::task_queue::delete_rows_nothing_resumes(&writer))?;
        unless_unwritable(convert_to_incremental_vacuum(&writer))?;
        crate::recoverable_transfer::remove_legacy_lock_files(&path);
        let reader = open_connection(&path)?;
        reader.pragma_update(None, "query_only", "ON")?;
        Ok(Self {
            path,
            writer: Mutex::new(writer),
            reader: Mutex::new(reader),
        })
    }
}

/// 大复制的清单一个文件一行、做完就删；库不开 auto_vacuum 时这些页一直留在文件里
/// （见过 97 MB 的库里 96 MB 是空页）。旧库得 VACUUM 一次才能打开它；别的进程正用着库就不等。
fn convert_to_incremental_vacuum(connection: &Connection) -> rusqlite::Result<()> {
    const INCREMENTAL: i64 = 2;
    let mode: i64 = connection.pragma_query_value(None, "auto_vacuum", |row| row.get(0))?;
    if mode == INCREMENTAL {
        return Ok(());
    }
    connection.busy_timeout(Duration::ZERO)?;
    let vacuumed = connection
        .pragma_update(None, "auto_vacuum", "INCREMENTAL")
        .and_then(|()| connection.execute_batch("VACUUM"));
    connection.busy_timeout(BUSY_TIMEOUT)?;
    vacuumed
}

/// 打开时的清理（旧行、空页）只关乎占用：库是只读的、正被别的进程占着时跳过，下次打开再做，
/// 不让它把库整个打不开。
fn unless_unwritable(cleanup: rusqlite::Result<()>) -> StoreResult<()> {
    match cleanup {
        Err(rusqlite::Error::SqliteFailure(error, _))
            if matches!(
                error.code,
                rusqlite::ErrorCode::DatabaseBusy
                    | rusqlite::ErrorCode::DatabaseLocked
                    | rusqlite::ErrorCode::ReadOnly
            ) =>
        {
            Ok(())
        }
        cleanup => Ok(cleanup?),
    }
}

/// 各表 `updated_at_ms` 列共用的时钟。
pub(crate) fn current_time_ms() -> i64 {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    i64::try_from(millis).unwrap_or(i64::MAX)
}

fn open_connection(path: &Path) -> StoreResult<Connection> {
    let connection = Connection::open(path)?;
    connection.busy_timeout(BUSY_TIMEOUT)?;
    connection.pragma_update(None, "foreign_keys", "ON")?;
    connection.pragma_update(None, "synchronous", "FULL")?;
    Ok(connection)
}

/// 某个线程在持锁时 panic 不会让连接失效：SQLite 事务随栈展开回滚，
/// 所以中毒的锁照常使用，不把一次 panic 扩散成此后所有存储调用失败。
fn lock_connection(connection: &Mutex<Connection>) -> MutexGuard<'_, Connection> {
    connection.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 同一个文件的不同写法（相对路径、符号链接、`..`）归到同一个键，
/// 否则会各自开一份连接，回到"每个调用方自己管连接"的老问题。
fn registry_key(path: &Path) -> StoreResult<PathBuf> {
    let directory = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(directory)?;
    Ok(match path.file_name() {
        Some(file_name) => directory.canonicalize()?.join(file_name),
        None => path.to_path_buf(),
    })
}

#[cfg(test)]
#[path = "database_tests.rs"]
mod tests;
