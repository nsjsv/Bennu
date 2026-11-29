//! SQLite 预览：源文件只读映射进来，当只读的内存数据库打开（`sqlite3_deserialize`，不拷贝）。数据库
//! 文件以外的一概碰不到：`-journal`、`-wal` 打不开（WAL 里还没合并进主文件的改动看不到），`ATTACH`
//! 关掉。用户在 SQL 页输的语句也在这里跑，写不了。

use std::ffi::c_int;
use std::io;

use memmap2::Mmap;
use rusqlite::types::ValueRef;
use rusqlite::{ffi, Connection};
use sandboxed_decoding::protocol::{SqliteCell, SqliteRows, SqliteTableSummary};

use crate::source::Source;

/// 表数据和 SQL 结果最多给这么多行；多读一行看有没有截断。
const ROW_LIMIT: usize = 200;
/// 表格一格最多显示 64 个字（中间省略）：长文本只留开头、结尾各这么多字，显示不变，200 行乘几十列的
/// 大文本也装得进一条消息（上限 16 MB）。
const CELL_TEXT_KEPT_CHARS: usize = 128;

#[derive(Debug, thiserror::Error)]
pub(crate) enum SqliteError {
    #[error("Could not open database: {0}")]
    Open(String),
    #[error("Could not read database: {0}")]
    Read(#[from] rusqlite::Error),
    #[error("Could not map database: {0}")]
    Map(#[from] std::io::Error),
}

pub(crate) struct Database {
    // 先关连接再解除映射：字段按声明顺序析构。
    connection: Connection,
    _map: Option<Mmap>,
}

impl Database {
    pub(crate) fn open(source: &Source) -> Result<Self, SqliteError> {
        let connection = Connection::open_in_memory()?;
        // SAFETY: 句柄来自上面刚开的连接，只在这个函数里用。
        let handle = unsafe { connection.handle() };
        // SAFETY: 同上；0 个附加库就是 `ATTACH` 一律报错，用户 SQL 开不了别的文件，也建不了可写的内存库。
        unsafe { ffi::sqlite3_limit(handle, ffi::SQLITE_LIMIT_ATTACHED, 0) };
        // 空文件就是空库，和直接打开一样；映射不了零长度。
        if source.len()? == 0 {
            return Ok(Self {
                connection,
                _map: None,
            });
        }
        let map = source.map()?;
        if map
            .get(18..20)
            .is_some_and(|versions| versions.contains(&WAL_FORMAT))
        {
            read_as_rollback_journal(&map)?;
        }
        let size = map.len() as i64;
        // SAFETY: `map` 跟着返回的 `Database` 活到连接关掉以后；只读打开、不带 FREEONCLOSE，SQLite
        // 不写也不释放这块内存（只读映射，写了也只是这个 worker 段错误）。
        let code = unsafe {
            ffi::sqlite3_deserialize(
                handle,
                c"main".as_ptr(),
                map.as_ptr().cast_mut(),
                size,
                size,
                ffi::SQLITE_DESERIALIZE_READONLY,
            )
        };
        if code != ffi::SQLITE_OK {
            return Err(SqliteError::Open(error_message(code)));
        }
        Ok(Self {
            connection,
            _map: Some(map),
        })
    }

    /// 用户建的表（不含 SQLite 自己的），每张多少行。
    pub(crate) fn tables(&self) -> Result<Vec<SqliteTableSummary>, SqliteError> {
        let mut statement = self.connection.prepare(
            "SELECT name FROM sqlite_schema \
             WHERE type = 'table' AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' \
             ORDER BY name",
        )?;
        let names = statement
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        names
            .into_iter()
            .map(|name| {
                let row_count = self.connection.query_row(
                    &format!("SELECT COUNT(*) FROM {}", quote_identifier(&name)),
                    [],
                    |row| row.get(0),
                )?;
                Ok(SqliteTableSummary { name, row_count })
            })
            .collect()
    }

    pub(crate) fn table(&self, name: &str) -> Result<SqliteRows, SqliteError> {
        self.rows(&format!(
            "SELECT * FROM {} LIMIT {}",
            quote_identifier(name),
            ROW_LIMIT + 1
        ))
    }

    /// 只读库上跑：写语句 SQLite 自己拒绝。
    pub(crate) fn rows(&self, sql: &str) -> Result<SqliteRows, SqliteError> {
        let mut statement = self.connection.prepare(sql)?;
        let columns = statement
            .column_names()
            .into_iter()
            .map(str::to_owned)
            .collect();
        let mut query = statement.query([])?;
        let mut rows = Vec::new();
        while let Some(row) = query.next()? {
            if rows.len() == ROW_LIMIT {
                return Ok(SqliteRows {
                    columns,
                    rows,
                    truncated: true,
                });
            }
            let cells = (0..row.as_ref().column_count())
                .map(|index| Ok(cell(row.get_ref(index)?)))
                .collect::<rusqlite::Result<Vec<_>>>()?;
            rows.push(cells);
        }
        Ok(SqliteRows {
            columns,
            rows,
            truncated: false,
        })
    }
}

/// 文件头第 18、19 字节（写、读格式版本）里的 2 是 WAL。
const WAL_FORMAT: u8 = 2;

/// 内存数据库做不了 WAL（要开 `-wal`、`-shm`），按旧格式读，看到的就是主文件里已经有的内容。只把第一页
/// 改成可写再改这两个字节：私有映射写时复制，不碰文件；整个映射改可写会全算进数据段上限，大库就开不了。
fn read_as_rollback_journal(map: &Mmap) -> io::Result<()> {
    let start = map.as_ptr().cast_mut();
    // 页大小问 glibc（启动时就记下了）；rustix 的 `page_size` 要 `prctl(PR_GET_AUXV)`，允许表里没有。
    // SAFETY: 只读一个配置值。
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize;
    // SAFETY: 映射从页边界开始、至少一页（文件至少 20 字节）；这时没有对映射的引用。改的是这个进程
    // 自己的副本。
    unsafe {
        rustix::mm::mprotect(
            start.cast(),
            page,
            rustix::mm::MprotectFlags::READ | rustix::mm::MprotectFlags::WRITE,
        )?;
        start.add(18).write(1);
        start.add(19).write(1);
    }
    Ok(())
}

fn cell(value: ValueRef<'_>) -> SqliteCell {
    match value {
        ValueRef::Null => SqliteCell::Null,
        ValueRef::Integer(integer) => SqliteCell::Integer(integer),
        ValueRef::Real(real) => SqliteCell::Real(real),
        ValueRef::Text(text) => SqliteCell::Text(shortened(&String::from_utf8_lossy(text))),
        ValueRef::Blob(blob) => SqliteCell::Blob(blob.len() as u64),
    }
}

fn shortened(text: &str) -> String {
    let Some((head_end, _)) = text.char_indices().nth(CELL_TEXT_KEPT_CHARS) else {
        return text.to_owned();
    };
    let Some((tail_start, _)) = text.char_indices().rev().nth(CELL_TEXT_KEPT_CHARS - 1) else {
        return text.to_owned();
    };
    if tail_start <= head_end {
        return text.to_owned();
    }
    format!("{}…{}", &text[..head_end], &text[tail_start..])
}

fn quote_identifier(identifier: &str) -> String {
    format!("\"{}\"", identifier.replace('"', "\"\""))
}

fn error_message(code: c_int) -> String {
    // SAFETY: SQLite 返回的是静态字符串。
    unsafe { std::ffi::CStr::from_ptr(ffi::sqlite3_errstr(code)) }
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
#[path = "sqlite_tests.rs"]
mod tests;
