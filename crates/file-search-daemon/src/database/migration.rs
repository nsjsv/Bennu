//! 旧版本的库打开时升到现在的结构，再抄一份紧凑的换上去。索引随时能重建，所以只升还值得升的：再旧的（
//! [`OLDEST_UPGRADABLE_SCHEMA`] 之前）升上来也要把正文全部重读一遍，由 `ManagedSearchIndex` 删掉重来。

use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use rusqlite::Connection;

use crate::error::{SearchError, SearchResult};

use super::schema::{
    BASE_SCHEMA, PATH_CONFIGURATION_SCHEMA, QUERY_INDEXES, VISIBLE_FILE_COUNT_SCHEMA,
};
use super::{configure_writer_connection, SCHEMA_VERSION};

pub(super) const OLDEST_UPGRADABLE_SCHEMA: i64 = 15;
const UPGRADE_PAGE_CACHE_KIB: i64 = 32_768;
/// 空出来的页不到这么多不值得抄一遍整个库。
const WORTH_COMPACTING_BYTES: i64 = 16_000_000;

/// 打开前的准备：旧版本升上来，空了一大块的抄紧凑。返回可以接着用的连接。
pub(super) fn bring_up_to_date(
    database_path: &Path,
    connection: Connection,
) -> SearchResult<Connection> {
    let compact_path = compact_copy_path(database_path);
    // 上次抄到一半就没了的。
    remove_if_present(&compact_path)?;
    let version = connection.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))?;
    let outdated = (OLDEST_UPGRADABLE_SCHEMA..SCHEMA_VERSION).contains(&version);
    if !outdated && !is_mostly_empty(&connection)? {
        return Ok(connection);
    }
    configure_writer_connection(&connection)?;
    if outdated {
        upgrade(&connection, version)?;
    }
    if let Err(error) = replace_with_compact_copy(&connection, &compact_path, database_path) {
        // 盘不够大、被占着：库已经升好了，只是没变小，照常用。
        tracing::warn!(
            target: "file_search::database",
            event = "index_not_compacted",
            error = %error,
            "search index could not be compacted"
        );
        remove_if_present(&compact_path)?;
    }
    // 换没换上都重开：换上以后，原来的连接还指着已经没有名字的旧文件。
    drop(connection);
    Ok(Connection::open(database_path)?)
}

/// 一次事务里搬完，半路失败、断电，旧库还是原样。
fn upgrade(connection: &Connection, version: i64) -> SearchResult<()> {
    // 标签的写法换过两次（schema 17 带上颜色，20 按层级规范化）：旧写法标成还没读过，启动核对
    // 只补读这些文件的标签，不重读正文；没有标签的不动。
    let tags = match version {
        ..=15 => "NULL, ''",
        16..=19 => "CASE f.tags WHEN '' THEN '' END, ''",
        _ => "f.tags, f.tag_keys",
    };
    // 新写的页直接接在库后面，只写一遍，不先写进日志。
    stop_write_ahead_log(connection)?;
    connection.pragma_update(None, "cache_size", -UPGRADE_PAGE_CACHE_KIB)?;
    let transaction = connection.unchecked_transaction()?;
    transaction.execute_batch(
        "ALTER TABLE files RENAME TO old_files;
         ALTER TABLE directory_snapshots RENAME TO old_directory_snapshots;
         ALTER TABLE search_root_mounts RENAME TO old_search_root_mounts;",
    )?;
    transaction.execute_batch(BASE_SCHEMA)?;
    transaction.execute_batch(PATH_CONFIGURATION_SCHEMA)?;
    // 列都点名搬：早几版还有设备号这类列，不带过来。
    transaction.execute_batch(&format!(
        "INSERT INTO files (
            id, path, parent_path, display_name, kind, size, modified_ms, accessed_ms, created_ms,
            mime_type, content_status, mtime_ns, ctime_ns, observation_state, search_name,
            tags, tag_keys,
            metadata_stage_state, content_stage_state, content_digest, content_cooldown_until_ms
         )
         SELECT
            f.rowid, f.path, f.parent_path, f.display_name, f.kind, f.size, f.modified_ms,
            f.accessed_ms, f.created_ms, f.mime_type, f.content_status, f.mtime_ns, f.ctime_ns,
            f.observation_state, f.search_name,
            {tags},
            s.metadata_stage_state, s.content_stage_state, s.content_digest,
            s.content_cooldown_until_ms
         FROM old_files AS f
         LEFT JOIN file_stage_state AS s ON s.path = f.path;
         INSERT INTO directory_snapshots
            SELECT path, parent_path, root_path, mtime_ns, ctime_ns, observation_state
            FROM old_directory_snapshots;
         INSERT INTO search_root_mounts SELECT root_path, mount_point FROM old_search_root_mounts;
         DROP TABLE old_files;
         DROP TABLE file_stage_state;
         DROP TABLE old_directory_snapshots;
         DROP TABLE old_search_root_mounts;
         DROP TABLE search_data_migrations;"
    ))?;
    transaction.execute_batch(VISIBLE_FILE_COUNT_SCHEMA)?;
    transaction.execute_batch(QUERY_INDEXES)?;
    transaction.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    transaction.commit()?;
    Ok(())
}

/// 删掉的行、关掉的正文只把页空出来，库文件不会自己变小。空了三分之一以上才算：平时合并全文索引也会
/// 空出一些，马上又用上，每次都抄反而费盘。
fn is_mostly_empty(connection: &Connection) -> SearchResult<bool> {
    let (free, pages, page_bytes) = connection.query_row(
        "SELECT freelist_count, page_count, page_size
         FROM pragma_freelist_count, pragma_page_count, pragma_page_size",
        [],
        |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
            ))
        },
    )?;
    Ok(free * page_bytes >= WORTH_COMPACTING_BYTES && free * 3 > pages)
}

fn stop_write_ahead_log(connection: &Connection) -> SearchResult<()> {
    connection.pragma_update(None, "journal_mode", "DELETE")?;
    Ok(())
}

fn replace_with_compact_copy(
    connection: &Connection,
    compact_path: &Path,
    database_path: &Path,
) -> SearchResult<()> {
    let at = |path: &Path| {
        let path = path.to_path_buf();
        move |source| SearchError::Io { path, source }
    };
    // 旧库的日志不能留给换上去的新文件：对不上号，会把新库写坏。
    stop_write_ahead_log(connection)?;
    // 先占好名字：里面有读过的正文，不能让别的用户看到。
    let copy = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(compact_path)
        .map_err(at(compact_path))?;
    let copy_name = compact_path.to_str().ok_or_else(|| {
        SearchError::InvalidConfiguration(format!("index path is not UTF-8: {compact_path:?}"))
    })?;
    connection.execute("VACUUM INTO ?1", [copy_name])?;
    copy.sync_all().map_err(at(compact_path))?;
    fs::rename(compact_path, database_path).map_err(at(database_path))?;
    let folder = database_path.parent().expect("索引库在一个文件夹里");
    File::open(folder)
        .and_then(|folder| folder.sync_all())
        .map_err(at(folder))
}

fn compact_copy_path(database_path: &Path) -> PathBuf {
    let mut name = database_path.as_os_str().to_os_string();
    name.push(".compact");
    PathBuf::from(name)
}

fn remove_if_present(path: &Path) -> SearchResult<()> {
    match fs::remove_file(path) {
        Err(source) if source.kind() != io::ErrorKind::NotFound => Err(SearchError::Io {
            path: path.to_path_buf(),
            source,
        }),
        _ => Ok(()),
    }
}
