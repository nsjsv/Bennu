//! 单独改过显示方式（视图、排序、分组）的位置（文件夹、回收站）。没改过的不在表里，用设置里的默认。
//! 位置和各项的写法由 app-ui 定，这里原样存取。
//!
//! 表是后来加的：旧库只读时建不了（见 `StateDatabase::open`），读的时候没有这张表就当都没改过。

use rusqlite::{params, Connection, Transaction, TransactionBehavior};

use crate::database::{table_exists, StateDatabase};
use crate::StoreResult;

/// 建表。0.7.0 的测试版只记排序，记在 `folder_sorts`：头一次建新表时抄过来。旧表不删，退回那几版时还认得。
pub(crate) fn create_table(connection: &Connection) -> rusqlite::Result<()> {
    if table_exists(connection, "folder_displays")? {
        return Ok(());
    }
    let transaction = Transaction::new_unchecked(connection, TransactionBehavior::Immediate)?;
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS folder_displays (
             place BLOB NOT NULL,
             scope TEXT NOT NULL,
             view_mode TEXT,
             sort_field TEXT,
             sort_direction TEXT,
             grouping TEXT,
             PRIMARY KEY (place, scope)
         ) WITHOUT ROWID;",
    )?;
    if table_exists(&transaction, "folder_sorts")? {
        transaction.execute(
            "INSERT OR IGNORE INTO folder_displays (place, scope, sort_field, sort_direction)
             SELECT place, ?1, field, direction FROM folder_sorts",
            [DisplayScope::Own.stored()],
        )?;
    }
    transaction.commit()
}

/// 一行说的是谁。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DisplayScope {
    /// 这个位置自己。
    Own,
    /// 它下面的所有子文件夹。
    Subfolders,
}

impl DisplayScope {
    fn stored(self) -> &'static str {
        match self {
            Self::Own => "own",
            Self::Subfolders => "subfolders",
        }
    }

    fn from_stored(scope: &str) -> Option<Self> {
        [Self::Own, Self::Subfolders]
            .into_iter()
            .find(|known| known.stored() == scope)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct StoredFolderDisplay {
    pub place: Vec<u8>,
    pub scope: DisplayScope,
    /// 没改过的几样是空的。
    pub view_mode: Option<String>,
    pub sort_field: Option<String>,
    pub sort_direction: Option<String>,
    pub grouping: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderDisplayChange {
    /// 顶掉原来记的那一行。
    Remember(StoredFolderDisplay),
    /// 不再单独记。
    Forget { place: Vec<u8>, scope: DisplayScope },
}

#[derive(Debug, Clone)]
pub struct FolderDisplayStore {
    database: StateDatabase,
}

impl From<StateDatabase> for FolderDisplayStore {
    fn from(database: StateDatabase) -> Self {
        Self { database }
    }
}

impl FolderDisplayStore {
    /// 不认识的 `scope`（以后的版本写的）跳过，不动库里那一行。
    pub fn read(&self) -> StoreResult<Vec<StoredFolderDisplay>> {
        let connection = self.database.read();
        if !table_exists(&connection, "folder_displays")? {
            return Ok(Vec::new());
        }
        let mut statement = connection.prepare(
            "SELECT place, scope, view_mode, sort_field, sort_direction, grouping
             FROM folder_displays",
        )?;
        let rows = statement.query_map([], |row| {
            let Some(scope) = DisplayScope::from_stored(row.get_ref(1)?.as_str()?) else {
                return Ok(None);
            };
            Ok(Some(StoredFolderDisplay {
                place: row.get(0)?,
                scope,
                view_mode: row.get(2)?,
                sort_field: row.get(3)?,
                sort_direction: row.get(4)?,
                grouping: row.get(5)?,
            }))
        })?;
        Ok(rows
            .filter_map(Result::transpose)
            .collect::<Result<_, _>>()?)
    }

    /// 一批改动一起写：全写进去或者都没写。
    pub fn apply(&self, changes: &[FolderDisplayChange]) -> StoreResult<()> {
        let mut connection = self.database.write();
        let transaction = connection.transaction()?;
        write_folder_displays(&transaction, changes)?;
        transaction.commit()?;
        Ok(())
    }
}

pub(crate) fn write_folder_displays(
    transaction: &Transaction<'_>,
    changes: &[FolderDisplayChange],
) -> rusqlite::Result<()> {
    for change in changes {
        match change {
            FolderDisplayChange::Remember(display) => transaction.execute(
                "REPLACE INTO folder_displays
                     (place, scope, view_mode, sort_field, sort_direction, grouping)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    display.place,
                    display.scope.stored(),
                    display.view_mode,
                    display.sort_field,
                    display.sort_direction,
                    display.grouping,
                ],
            )?,
            FolderDisplayChange::Forget { place, scope } => transaction.execute(
                "DELETE FROM folder_displays WHERE place = ?1 AND scope = ?2",
                params![place, scope.stored()],
            )?,
        };
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::*;

    fn sorted_by(place: &[u8], scope: DisplayScope, field: &str) -> StoredFolderDisplay {
        StoredFolderDisplay {
            place: place.to_vec(),
            scope,
            view_mode: None,
            sort_field: Some(field.to_owned()),
            sort_direction: Some("descending".to_owned()),
            grouping: None,
        }
    }

    #[test]
    fn a_place_and_its_subfolders_are_remembered_apart_until_forgotten() {
        let directory = tempdir().unwrap();
        let store = FolderDisplayStore::from(
            StateDatabase::open(directory.path().join("state.sqlite")).unwrap(),
        );
        // 文件夹名可以不是 UTF-8。
        let (downloads, music) = (b"/home/\xff/Downloads".as_slice(), b"/music".as_slice());
        let own = |place, field| sorted_by(place, DisplayScope::Own, field);
        let below = StoredFolderDisplay {
            view_mode: Some("icons".to_owned()),
            grouping: Some("kind".to_owned()),
            ..sorted_by(downloads, DisplayScope::Subfolders, "name")
        };
        store
            .apply(&[
                FolderDisplayChange::Remember(own(downloads, "modified")),
                FolderDisplayChange::Remember(own(music, "size")),
                FolderDisplayChange::Remember(below.clone()),
                FolderDisplayChange::Remember(own(downloads, "kind")),
            ])
            .unwrap();
        let mut read = store.read().unwrap();
        read.sort();
        assert_eq!(
            read,
            [own(downloads, "kind"), below.clone(), own(music, "size")]
        );

        store
            .apply(&[FolderDisplayChange::Forget {
                place: downloads.to_vec(),
                scope: DisplayScope::Own,
            }])
            .unwrap();
        let mut read = store.read().unwrap();
        read.sort();
        assert_eq!(read, [below, own(music, "size")]);
    }

    #[test]
    fn sorts_remembered_by_the_first_test_releases_are_taken_over_once() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("state.sqlite");
        let old = Connection::open(&path).unwrap();
        old.execute_batch(
            "CREATE TABLE folder_sorts (
                 place BLOB NOT NULL PRIMARY KEY,
                 field TEXT NOT NULL,
                 direction TEXT NOT NULL
             ) WITHOUT ROWID;
             INSERT INTO folder_sorts VALUES (CAST('/music' AS BLOB), 'size', 'descending');",
        )
        .unwrap();
        drop(old);
        let open = || FolderDisplayStore::from(StateDatabase::open(&path).unwrap());

        let store = open();
        assert_eq!(
            store.read().unwrap(),
            [sorted_by(b"/music", DisplayScope::Own, "size")]
        );
        // 之后不再抄：在新版里忘掉的不会又冒出来。
        store
            .apply(&[FolderDisplayChange::Forget {
                place: b"/music".to_vec(),
                scope: DisplayScope::Own,
            }])
            .unwrap();
        drop(store);
        assert!(open().read().unwrap().is_empty());
    }
}
