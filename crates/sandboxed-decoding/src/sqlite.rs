//! SQLite 预览：数据库文件交给 worker 只读打开，表、行在那边读好交回来。

use std::os::fd::AsFd;

use crate::decode::{no_fds, unexpected};
use crate::pool::DecoderPool;
use crate::protocol::{Reply, Request, SqliteRows, SqliteTableSummary};
use crate::{DecodeError, SourceFile};

impl DecoderPool {
    /// 用户建的表（不含 SQLite 自己的），每张多少行。
    pub async fn sqlite_tables(
        &self,
        database: &SourceFile,
    ) -> Result<Vec<SqliteTableSummary>, DecodeError> {
        match no_fds(
            self.request(Request::SqliteTables, &[database.as_fd()])
                .await?,
        )? {
            Reply::SqliteTables(tables) => Ok(tables),
            other => Err(unexpected(other)),
        }
    }

    /// 一张表开头的若干行。
    pub async fn sqlite_table(
        &self,
        database: &SourceFile,
        name: String,
    ) -> Result<SqliteRows, DecodeError> {
        self.sqlite_rows(database, Request::SqliteTable { name })
            .await
    }

    /// 用户输的 SQL，在只读库上跑（写语句会报错）。
    pub async fn sqlite_sql(
        &self,
        database: &SourceFile,
        sql: String,
    ) -> Result<SqliteRows, DecodeError> {
        self.sqlite_rows(database, Request::SqliteSql { sql }).await
    }

    async fn sqlite_rows(
        &self,
        database: &SourceFile,
        request: Request,
    ) -> Result<SqliteRows, DecodeError> {
        match no_fds(self.request(request, &[database.as_fd()]).await?)? {
            Reply::SqliteRows(rows) => Ok(rows),
            other => Err(unexpected(other)),
        }
    }
}
