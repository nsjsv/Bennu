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

use crate::{StoreError, StoreResult};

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

    /// 坏了的库（内容不是数据库、结构坏了）挪到一边，好从头来过；返回挪到了哪。没有的、好的、因为别的打不开的不动。
    pub fn set_aside_damaged(path: impl AsRef<Path>) -> StoreResult<Option<PathBuf>> {
        let path = path.as_ref();
        match Self::open(path) {
            Err(StoreError::Sqlite(error)) if is_damage(&error) => set_aside(path).map(Some),
            Ok(_) | Err(_) => Ok(None),
        }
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
            crate::user_settings::SCHEMA_SQL,
            crate::browser_session::SCHEMA_SQL,
            crate::transfer_history::SCHEMA_SQL,
            crate::command_outputs::SCHEMA_SQL,
        ] {
            writer.execute_batch(schema)?;
        }
        // 后来加的表：旧库只读时建不了，照样打开（记不住窗口大小、文件夹的排序而已，读时当没有）。
        for schema in [
            crate::window_sizes::SCHEMA_SQL,
            crate::folder_sorts::SCHEMA_SQL,
        ] {
            unless_unwritable(writer.execute_batch(schema))?;
        }
        unless_unwritable(drop_retired_task_tables(&writer))?;
        unless_unwritable(convert_to_incremental_vacuum(&writer))?;
        remove_retired_lock_files(&path);
        let reader = open_connection(&path)?;
        reader.pragma_update(None, "query_only", "ON")?;
        Ok(Self {
            path,
            writer: Mutex::new(writer),
            reader: Mutex::new(reader),
        })
    }
}

fn is_damage(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(rusqlite::ErrorCode::NotADatabase | rusqlite::ErrorCode::DatabaseCorrupt)
    )
}

/// 剩下的 `-wal` 不用管：SQLite 新建库时先删掉那里旧的。
fn set_aside(path: &Path) -> StoreResult<PathBuf> {
    let mut aside = path.as_os_str().to_owned();
    aside.push(format!(".{}.bak", current_time_ms()));
    fs::rename(path, &aside)?;
    Ok(aside.into())
}

/// 后来加的表在只读的旧库里没有，读之前先问。
pub(crate) fn table_exists(connection: &Connection, name: &str) -> rusqlite::Result<bool> {
    connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = ?1)",
        [name],
        |row| row.get(0),
    )
}

/// 复制、移动不再记任务和日志（崩溃续传已经去掉）：旧版本的这几张表连同里面没做完的任务一次删掉。
/// 旧版本再打开时会建回空表，互不影响；它们留在目标目录里的暂存目录不动。
fn drop_retired_task_tables(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute_batch(
        "DROP TABLE IF EXISTS transfer_merge_completion;
         DROP TABLE IF EXISTS transfer_replacement_manifest;
         DROP TABLE IF EXISTS transfer_manifest;
         DROP TABLE IF EXISTS transfer_journal;
         DROP TABLE IF EXISTS task_queue;",
    )
}

/// 旧版本给任务加锁用的空文件（每个任务一个、恢复协调者一个、一个字节锁文件），从来不删。
/// 拿得到锁的才删：拿不到说明还有旧版本进程在用。删不掉的留着下次再试——它们只是空文件。
fn remove_retired_lock_files(database_path: &Path) {
    let (Some(directory), Some(database_name)) =
        (database_path.parent(), database_path.file_name())
    else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let database_name = database_name.to_string_lossy();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(suffix) = name
            .to_str()
            .and_then(|name| name.strip_prefix(&*database_name))
        else {
            continue;
        };
        let legacy = suffix == ".lock"
            || suffix == ".restore-coordinator.lock"
            || suffix
                .strip_prefix(".task-")
                .and_then(|rest| rest.strip_suffix(".runner.lock"))
                .is_some_and(|id| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()));
        if !legacy {
            continue;
        }
        let path = entry.path();
        let Ok(file) = std::fs::File::open(&path) else {
            continue;
        };
        if rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive).is_ok() {
            let _ = std::fs::remove_file(&path);
        }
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
