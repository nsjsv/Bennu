//! 单独选过排序的位置（文件夹、回收站）。没选过的不在表里，用设置里的默认排序。
//! 位置、按什么排、方向怎么写由 app-ui 定，这里原样存取。
//!
//! 表是后来加的：旧库只读时建不了（见 `StateDatabase::open`），读的时候没有这张表就当都没选过。

use rusqlite::{params, Transaction};

use crate::database::{table_exists, StateDatabase};
use crate::StoreResult;

pub(crate) const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS folder_sorts (
    place BLOB NOT NULL PRIMARY KEY,
    field TEXT NOT NULL,
    direction TEXT NOT NULL
) WITHOUT ROWID;
"#;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct StoredFolderSort {
    pub place: Vec<u8>,
    pub field: String,
    pub direction: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderSortChange {
    /// 顶掉这个位置原来记的。
    Remember(StoredFolderSort),
    /// 这个位置回到默认排序。
    Forget(Vec<u8>),
}

#[derive(Debug, Clone)]
pub struct FolderSortStore {
    database: StateDatabase,
}

impl From<StateDatabase> for FolderSortStore {
    fn from(database: StateDatabase) -> Self {
        Self { database }
    }
}

impl FolderSortStore {
    pub fn read(&self) -> StoreResult<Vec<StoredFolderSort>> {
        let connection = self.database.read();
        if !table_exists(&connection, "folder_sorts")? {
            return Ok(Vec::new());
        }
        let mut statement =
            connection.prepare("SELECT place, field, direction FROM folder_sorts")?;
        let rows = statement.query_map([], |row| {
            Ok(StoredFolderSort {
                place: row.get(0)?,
                field: row.get(1)?,
                direction: row.get(2)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// 一批改动一起写：全写进去或者都没写。
    pub fn apply(&self, changes: &[FolderSortChange]) -> StoreResult<()> {
        let mut connection = self.database.write();
        let transaction = connection.transaction()?;
        write_folder_sorts(&transaction, changes)?;
        transaction.commit()?;
        Ok(())
    }
}

pub(crate) fn write_folder_sorts(
    transaction: &Transaction<'_>,
    changes: &[FolderSortChange],
) -> rusqlite::Result<()> {
    for change in changes {
        match change {
            FolderSortChange::Remember(sort) => transaction.execute(
                "INSERT INTO folder_sorts (place, field, direction)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT (place)
                 DO UPDATE SET field = excluded.field, direction = excluded.direction",
                params![sort.place, sort.field, sort.direction],
            )?,
            FolderSortChange::Forget(place) => {
                transaction.execute("DELETE FROM folder_sorts WHERE place = ?1", params![place])?
            }
        };
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::*;

    #[test]
    fn each_place_keeps_its_own_sort_until_it_is_forgotten() {
        let directory = tempdir().unwrap();
        let store = FolderSortStore::from(
            StateDatabase::open(directory.path().join("state.sqlite")).unwrap(),
        );
        let sort = |place: &[u8], field: &str| StoredFolderSort {
            place: place.to_vec(),
            field: field.to_owned(),
            direction: "descending".to_owned(),
        };
        // 文件夹名可以不是 UTF-8。
        let (downloads, music) = (b"/home/\xff/Downloads".as_slice(), b"/music".as_slice());
        let remember = |place, field| FolderSortChange::Remember(sort(place, field));
        store
            .apply(&[
                remember(downloads, "modified"),
                remember(music, "size"),
                remember(downloads, "kind"),
            ])
            .unwrap();
        let mut read = store.read().unwrap();
        read.sort();
        assert_eq!(read, [sort(downloads, "kind"), sort(music, "size")]);

        store
            .apply(&[FolderSortChange::Forget(downloads.to_vec())])
            .unwrap();
        assert_eq!(store.read().unwrap(), [sort(music, "size")]);
    }
}
