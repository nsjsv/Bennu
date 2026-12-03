//! 签名不含开机才定的身份（设备号、inode）：重启、升级都不该让没动过的文件重建。

use std::fs;
use std::sync::Arc;

use rusqlite::Connection;
use tempfile::tempdir;

use super::tests::{config_for, writer_in};
use super::SearchIndexer;

/// 升级上来的库里存着上次开机的设备号和 inode（btrfs 子卷的设备号每次开机重新分配）。
/// 升级只删这些列；之后的启动核对什么都不用做：不重读正文、不写行、不枚举目录。
#[tokio::test]
async fn an_index_holding_previous_boot_device_numbers_upgrades_without_reindexing() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    let folder = content.path().join("folder");
    fs::create_dir(&folder).unwrap();
    for index in 0..3 {
        fs::write(folder.join(format!("file-{index}.txt")), "needle").unwrap();
    }
    let writer = writer_in(&db_dir);
    let first = SearchIndexer::new(Arc::clone(&writer), config_for(content.path()))
        .rebuild()
        .await
        .unwrap();
    assert_eq!(first.content_reads, 3);
    writer.shutdown().unwrap();
    drop(writer);

    let connection = Connection::open(db_dir.path().join("search.sqlite")).unwrap();
    connection
        .execute_batch(
            "ALTER TABLE files ADD COLUMN device INTEGER;
             ALTER TABLE files ADD COLUMN inode INTEGER;
             UPDATE files SET device = 28, inode = 9999;
             ALTER TABLE directory_snapshots ADD COLUMN device INTEGER NOT NULL DEFAULT 28;
             ALTER TABLE directory_snapshots ADD COLUMN inode INTEGER NOT NULL DEFAULT 9999;
             ALTER TABLE search_root_mounts
                ADD COLUMN device INTEGER NOT NULL DEFAULT 28 CHECK(device >= 0);
             PRAGMA user_version = 18;",
        )
        .unwrap();
    drop(connection);

    let writer = writer_in(&db_dir);
    let check = SearchIndexer::new(Arc::clone(&writer), config_for(content.path()))
        .rebuild()
        .await
        .unwrap();
    assert_eq!(check.checked, 5);
    assert_eq!(check.changed, 0);
    assert_eq!(check.reindexed, 0);
    assert_eq!(check.directories_enumerated, 0);
    assert_eq!(check.database_mutations, 0);
    assert_eq!(check.content_reads, 0);
    assert_eq!(check.directory_snapshots_changed, 0);
    writer.shutdown().unwrap();

    let remaining_identity_columns: i64 = Connection::open(db_dir.path().join("search.sqlite"))
        .unwrap()
        .query_row(
            "SELECT (SELECT COUNT(*) FROM pragma_table_info('files')
                     WHERE name IN ('device', 'inode'))
                  + (SELECT COUNT(*) FROM pragma_table_info('directory_snapshots')
                     WHERE name IN ('device', 'inode'))
                  + (SELECT COUNT(*) FROM pragma_table_info('search_root_mounts')
                     WHERE name = 'device')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(remaining_identity_columns, 0);
}
