use std::error::Error;
use std::fmt;
use std::io::{self, ErrorKind};

use rusqlite::ErrorCode;

#[derive(Debug)]
pub enum StoreError {
    Io(std::io::Error),
    /// 数据库文件打不开：没权限、文件夹没了、开的文件太多，SQLite 都只给这一个，分不出是哪种。
    CannotOpen(rusqlite::Error),
    Sqlite(rusqlite::Error),
    Json(serde_json::Error),
}

impl fmt::Display for StoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "I/O error: {error}"),
            Self::CannotOpen(error) | Self::Sqlite(error) => {
                write!(formatter, "SQLite error: {error}")
            }
            Self::Json(error) => write!(formatter, "JSON error: {error}"),
        }
    }
}

impl Error for StoreError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::CannotOpen(error) | Self::Sqlite(error) => Some(error),
            Self::Json(error) => Some(error),
        }
    }
}

impl From<std::io::Error> for StoreError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

/// 盘满了、没权限、别的程序占着是读写磁盘的错，不是数据库的错：归到 `Io`，界面上的话只写一份。
impl From<rusqlite::Error> for StoreError {
    fn from(error: rusqlite::Error) -> Self {
        let kind = match error.sqlite_error_code() {
            Some(ErrorCode::DiskFull) => ErrorKind::StorageFull,
            Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => ErrorKind::ResourceBusy,
            Some(ErrorCode::ReadOnly | ErrorCode::PermissionDenied) => ErrorKind::PermissionDenied,
            Some(ErrorCode::CannotOpen) => return Self::CannotOpen(error),
            _ => return Self::Sqlite(error),
        };
        Self::Io(io::Error::new(kind, error))
    }
}

impl From<serde_json::Error> for StoreError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}

pub type StoreResult<T> = Result<T, StoreError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trouble_with_the_disk_is_told_as_a_disk_error() {
        let kind_of = |code| {
            let failure = rusqlite::ffi::Error::new(code);
            match StoreError::from(rusqlite::Error::SqliteFailure(failure, None)) {
                StoreError::Io(error) => Some(error.kind()),
                StoreError::CannotOpen(_) | StoreError::Sqlite(_) | StoreError::Json(_) => None,
            }
        };
        assert_eq!(
            [
                rusqlite::ffi::SQLITE_FULL,
                rusqlite::ffi::SQLITE_BUSY,
                rusqlite::ffi::SQLITE_READONLY,
                rusqlite::ffi::SQLITE_CORRUPT,
            ]
            .map(kind_of),
            [
                Some(ErrorKind::StorageFull),
                Some(ErrorKind::ResourceBusy),
                Some(ErrorKind::PermissionDenied),
                None,
            ]
        );
    }
}
