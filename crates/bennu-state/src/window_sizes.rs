//! 记住的窗口大小（设置窗口）：用户拖过以后下次照这个大小开，按屏幕分开记——换了一块分辨率不同的屏幕，
//! 那里另有一份。大小、屏幕的单位由 app-ui 定，这里原样存取。
//!
//! 表是后来加的：旧库只读时建不了（见 `StateDatabase::open`），读的时候没有这张表就当什么都没记。

use rusqlite::params;

use crate::database::StateDatabase;
use crate::StoreResult;

pub(crate) const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS window_sizes (
    window_key TEXT NOT NULL,
    screen_width INTEGER NOT NULL,
    screen_height INTEGER NOT NULL,
    width INTEGER NOT NULL,
    height INTEGER NOT NULL,
    PRIMARY KEY (window_key, screen_width, screen_height)
);
"#;

/// 一块屏幕上记住的大小。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoredWindowSize {
    pub screen: (u32, u32),
    pub size: (u32, u32),
}

#[derive(Debug, Clone)]
pub struct WindowSizeStore {
    database: StateDatabase,
}

impl From<StateDatabase> for WindowSizeStore {
    fn from(database: StateDatabase) -> Self {
        Self { database }
    }
}

impl WindowSizeStore {
    /// 窗口 `window_key` 在各块屏幕上记住的大小。
    pub fn read(&self, window_key: &str) -> StoreResult<Vec<StoredWindowSize>> {
        let connection = self.database.read();
        let exists: bool = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'window_sizes')",
            [],
            |row| row.get(0),
        )?;
        if !exists {
            return Ok(Vec::new());
        }
        let mut statement = connection.prepare(
            "SELECT screen_width, screen_height, width, height
             FROM window_sizes
             WHERE window_key = ?1",
        )?;
        let rows = statement.query_map(params![window_key], |row| {
            Ok(StoredWindowSize {
                screen: (row.get(0)?, row.get(1)?),
                size: (row.get(2)?, row.get(3)?),
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// 记下窗口 `window_key` 在这块屏幕上的大小（顶掉这块屏幕原来记的）。
    pub fn write(&self, window_key: &str, remembered: StoredWindowSize) -> StoreResult<()> {
        let StoredWindowSize {
            screen: (screen_width, screen_height),
            size: (width, height),
        } = remembered;
        self.database.write().execute(
            "INSERT INTO window_sizes (window_key, screen_width, screen_height, width, height)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (window_key, screen_width, screen_height)
             DO UPDATE SET width = excluded.width, height = excluded.height",
            params![window_key, screen_width, screen_height, width, height],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::*;

    #[test]
    fn each_screen_keeps_its_own_size_and_a_new_one_replaces_the_old() {
        let directory = tempdir().unwrap();
        let store = WindowSizeStore::from(
            StateDatabase::open(directory.path().join("state.sqlite")).unwrap(),
        );
        let laptop = StoredWindowSize {
            screen: (2048, 1152),
            size: (1000, 720),
        };
        let monitor = StoredWindowSize {
            screen: (3840, 2160),
            size: (1200, 800),
        };
        store.write("settings", laptop).unwrap();
        store.write("settings", monitor).unwrap();
        store
            .write(
                "settings",
                StoredWindowSize {
                    size: (960, 700),
                    ..laptop
                },
            )
            .unwrap();
        let mut read = store.read("settings").unwrap();
        read.sort_by_key(|remembered| remembered.screen);
        assert_eq!(
            read,
            [
                StoredWindowSize {
                    size: (960, 700),
                    ..laptop
                },
                monitor
            ]
        );
        assert!(store.read("properties").unwrap().is_empty());
    }
}
