use rusqlite::{Connection, OptionalExtension};

use crate::error::{SearchError, SearchResult};

use super::{SearchDatabase, SCHEMA_VERSION};

pub(super) const BASE_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS files (
        path BLOB PRIMARY KEY,
        parent_path BLOB NOT NULL,
        display_name TEXT NOT NULL,
        kind TEXT NOT NULL,
        size INTEGER NOT NULL,
        modified_ms INTEGER,
        accessed_ms INTEGER,
        created_ms INTEGER,
        mime_type TEXT,
        content_status TEXT NOT NULL,
        tombstoned INTEGER NOT NULL DEFAULT 0,
        mtime_ns INTEGER,
        ctime_ns INTEGER,
        observation_state TEXT NOT NULL DEFAULT 'observable'
            CHECK (observation_state IN ('observable', 'inaccessible')),
        scan_generation INTEGER NOT NULL DEFAULT 0,
        search_name TEXT NOT NULL DEFAULT '',
        tags TEXT,
        tag_keys TEXT NOT NULL DEFAULT ''
    );
    CREATE TABLE IF NOT EXISTS file_stage_state (
        path BLOB PRIMARY KEY,
        metadata_stage_state TEXT NOT NULL,
        content_stage_state TEXT NOT NULL,
        content_digest INTEGER,
        content_cooldown_until_ms INTEGER
    );
    CREATE TABLE IF NOT EXISTS directory_snapshots (
        path BLOB PRIMARY KEY,
        parent_path BLOB NOT NULL,
        root_path BLOB NOT NULL,
        mtime_ns INTEGER NOT NULL,
        ctime_ns INTEGER NOT NULL,
        observation_state TEXT NOT NULL DEFAULT 'observable'
            CHECK (observation_state IN ('observable', 'inaccessible'))
    );
    CREATE TABLE IF NOT EXISTS search_data_migrations (
        name TEXT PRIMARY KEY
    ) WITHOUT ROWID;";

pub(super) const PATH_CONFIGURATION_SCHEMA: &str =
    "CREATE TABLE IF NOT EXISTS search_path_configuration (
        singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
        revision INTEGER NOT NULL CHECK (revision >= 0),
        preferences BLOB NOT NULL
    ) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS search_root_mounts (
        root_path BLOB PRIMARY KEY,
        mount_point BLOB NOT NULL
    ) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS search_path_root_states (
        root_path BLOB PRIMARY KEY,
        descendant_lower BLOB NOT NULL,
        descendant_upper BLOB NOT NULL,
        unavailable INTEGER NOT NULL CHECK (unavailable IN (0, 1))
    ) WITHOUT ROWID;";

/// 名称与内容都由 `text_matching` 规范化、切好词、以空格连接后写入；分词器配置成只在
/// 空格处切（不去变音、各类字母数字与组合符号都算词内字符），看到的词与 Rust 切的一致。
pub(super) const FULLTEXT_INDEX_SCHEMA: &str = "CREATE VIRTUAL TABLE file_search_fts
        USING fts5(
            name,
            content,
            content = '',
            contentless_delete = 1,
            detail = full,
            tokenize = 'unicode61 remove_diacritics 0 categories ''L* M* N* Co'''
        );";

pub(super) const SNIPPET_SCHEMA: &str = "CREATE TABLE file_search_snippets (
        file_rowid INTEGER PRIMARY KEY,
        preview TEXT NOT NULL CHECK (length(preview) <= 1024)
     );";

/// 可见行数由存储随写入记下：每件维护工作结束都要报这个数，53 万行的索引上数一遍要读
/// 31 MB，文件一直在变时空闲也停不下来。三个触发器只在行的可见性真的变了时加减；写
/// `files` 的语句都是 UPSERT/UPDATE/DELETE，不能用 REPLACE（它删掉的旧行默认不触发删除
/// 触发器，数会漂）。每次执行都按现有行重新对齐，新库、升级、整库重建共用这一段。
pub(super) const VISIBLE_FILE_COUNT_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS visible_file_count (
        singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
        visible_files INTEGER NOT NULL
     ) WITHOUT ROWID;
     INSERT OR REPLACE INTO visible_file_count(singleton, visible_files)
        SELECT 1, COUNT(*) FROM files WHERE tombstoned = 0 AND observation_state = 'observable';
     CREATE TRIGGER IF NOT EXISTS visible_file_count_insert AFTER INSERT ON files
        WHEN NEW.tombstoned = 0 AND NEW.observation_state = 'observable'
     BEGIN
        UPDATE visible_file_count SET visible_files = visible_files + 1;
     END;
     CREATE TRIGGER IF NOT EXISTS visible_file_count_delete AFTER DELETE ON files
        WHEN OLD.tombstoned = 0 AND OLD.observation_state = 'observable'
     BEGIN
        UPDATE visible_file_count SET visible_files = visible_files - 1;
     END;
     CREATE TRIGGER IF NOT EXISTS visible_file_count_update
        AFTER UPDATE OF tombstoned, observation_state ON files
        WHEN (OLD.tombstoned = 0 AND OLD.observation_state = 'observable')
          <> (NEW.tombstoned = 0 AND NEW.observation_state = 'observable')
     BEGIN
        UPDATE visible_file_count
        SET visible_files = visible_files
            + (NEW.tombstoned = 0 AND NEW.observation_state = 'observable')
            - (OLD.tombstoned = 0 AND OLD.observation_state = 'observable');
     END;";

/// 每次打开都执行（没有才建），旧库下次打开就补上，不必升版本。`files_visible_search_name`
/// 只放可见文件的规范化名字（2026-12-03 用户主机 53 万行 17 MB，整张 `files` 189 MB）：
/// 1～2 个字的词全文索引查不了、只能逐个比名字，在它上面比，对上了才回表。
pub(super) const QUERY_INDEXES: &str = "CREATE INDEX IF NOT EXISTS files_visible_modified_name
        ON files(tombstoned, observation_state, modified_ms DESC, display_name);
     CREATE INDEX IF NOT EXISTS files_child_files
        ON files(parent_path, path)
        WHERE kind <> 'directory';
     CREATE INDEX IF NOT EXISTS files_hidden_query_rows
        ON files(tombstoned, observation_state)
        WHERE tombstoned <> 0 OR observation_state <> 'observable';
     CREATE INDEX IF NOT EXISTS directory_snapshots_root_path
        ON directory_snapshots(root_path, path);
     CREATE INDEX IF NOT EXISTS directory_snapshots_parent_path
        ON directory_snapshots(parent_path, path);
     CREATE INDEX IF NOT EXISTS file_stage_state_content_refresh_due
        ON file_stage_state(content_cooldown_until_ms)
        WHERE content_stage_state = 'pending' AND content_cooldown_until_ms IS NOT NULL;
     CREATE INDEX IF NOT EXISTS files_tagged
        ON files(tombstoned, observation_state, modified_ms DESC, display_name)
        WHERE tags <> '';
     CREATE INDEX IF NOT EXISTS files_visible_search_name
        ON files(search_name)
        WHERE tombstoned = 0 AND observation_state = 'observable';";

impl SearchDatabase {
    pub(super) fn initialize(&self) -> SearchResult<()> {
        let stored_schema_version =
            self.connection
                .query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))?;
        let has_existing_search_schema = self.connection.query_row(
            "SELECT EXISTS(
                SELECT 1 FROM sqlite_schema
                WHERE type = 'table'
                  AND name IN ('files', 'file_stage_state', 'directory_snapshots', 'file_search_fts')
             )",
            [],
            |row| row.get::<_, bool>(0),
        )?;

        if stored_schema_version == 0 && !has_existing_search_schema {
            let transaction = self.connection.unchecked_transaction()?;
            transaction.execute_batch(BASE_SCHEMA)?;
            transaction.execute_batch(VISIBLE_FILE_COUNT_SCHEMA)?;
            transaction.execute_batch(PATH_CONFIGURATION_SCHEMA)?;
            transaction.execute_batch(FULLTEXT_INDEX_SCHEMA)?;
            transaction.execute_batch(SNIPPET_SCHEMA)?;
            transaction.execute_batch(QUERY_INDEXES)?;
            transaction.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            transaction.commit()?;
        } else {
            self.connection.execute_batch(BASE_SCHEMA)?;
            if stored_schema_version < SCHEMA_VERSION {
                self.connection.execute_batch(
                    "CREATE VIRTUAL TABLE IF NOT EXISTS file_search_fts
                        USING fts5(path UNINDEXED, name, content);",
                )?;
            }
            self.migrate()?;
            self.connection.execute_batch(QUERY_INDEXES)?;
        }
        self.verify_search_storage_schema()?;
        self.recover_legacy_tombstones_once()?;
        Ok(())
    }

    pub(super) fn verify_search_storage_schema(&self) -> SearchResult<()> {
        verify_search_storage_schema(&self.connection)
    }
}

pub(super) fn verify_search_storage_schema(connection: &Connection) -> SearchResult<()> {
    let fts_schema: Option<String> = connection
        .query_row(
            "SELECT sql FROM sqlite_schema
             WHERE type = 'table' AND name = 'file_search_fts'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    let normalized_fts_schema = fts_schema
        .as_deref()
        .unwrap_or_default()
        .chars()
        .filter(|character| !character.is_ascii_whitespace())
        .collect::<String>()
        .to_ascii_lowercase();
    let snippet_schema: Option<String> = connection
        .query_row(
            "SELECT sql FROM sqlite_schema
             WHERE type = 'table' AND name = 'file_search_snippets'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    let normalized_snippet_schema = snippet_schema
        .as_deref()
        .unwrap_or_default()
        .chars()
        .filter(|character| !character.is_ascii_whitespace())
        .collect::<String>()
        .to_ascii_lowercase();
    let fts_columns = connection.query_row(
        "SELECT COALESCE(group_concat(name, ','), '')
         FROM (SELECT name FROM pragma_table_info('file_search_fts') ORDER BY cid)",
        [],
        |row| row.get::<_, String>(0),
    )?;
    let snippet_columns = connection.query_row(
        "SELECT COALESCE(group_concat(name, ','), '')
         FROM (SELECT name FROM pragma_table_info('file_search_snippets') ORDER BY cid)",
        [],
        |row| row.get::<_, String>(0),
    )?;
    let required_table_count = connection.query_row(
        "SELECT COUNT(*) FROM sqlite_schema
         WHERE type = 'table'
           AND name IN (
               'files', 'file_stage_state', 'directory_snapshots',
               'search_data_migrations', 'file_search_fts', 'file_search_snippets',
               'visible_file_count', 'search_path_root_states'
           )",
        [],
        |row| row.get::<_, i64>(0),
    )?;
    let visible_file_count_trigger_count = connection.query_row(
        "SELECT COUNT(*) FROM sqlite_schema
         WHERE type = 'trigger' AND tbl_name = 'files'
           AND name IN (
               'visible_file_count_insert',
               'visible_file_count_delete',
               'visible_file_count_update'
           )",
        [],
        |row| row.get::<_, i64>(0),
    )?;
    let path_configuration_columns = connection.query_row(
        "SELECT COALESCE(group_concat(name, ','), '')
         FROM (SELECT name FROM pragma_table_info('search_path_configuration') ORDER BY cid)",
        [],
        |row| row.get::<_, String>(0),
    )?;
    let search_root_mount_columns = connection.query_row(
        "SELECT COALESCE(group_concat(name, ','), '')
         FROM (SELECT name FROM pragma_table_info('search_root_mounts') ORDER BY cid)",
        [],
        |row| row.get::<_, String>(0),
    )?;
    let search_path_root_state_columns = connection.query_row(
        "SELECT COALESCE(group_concat(name, ','), '')
         FROM (SELECT name FROM pragma_table_info('search_path_root_states') ORDER BY cid)",
        [],
        |row| row.get::<_, String>(0),
    )?;
    let required_index_count = connection.query_row(
        "SELECT COUNT(*) FROM sqlite_schema
         WHERE type = 'index'
           AND name IN (
               'files_visible_modified_name',
               'files_child_files',
               'files_hidden_query_rows',
               'directory_snapshots_root_path',
               'directory_snapshots_parent_path',
               'file_stage_state_content_refresh_due',
               'files_tagged',
               'files_visible_search_name'
           )",
        [],
        |row| row.get::<_, i64>(0),
    )?;
    let raw_fts_content_table_exists = connection.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM sqlite_schema
            WHERE type = 'table' AND name = 'file_search_fts_content'
         )",
        [],
        |row| row.get::<_, bool>(0),
    )?;
    let stage_columns = connection.query_row(
        "SELECT COALESCE(group_concat(name, ','), '')
         FROM (SELECT name FROM pragma_table_info('file_stage_state') ORDER BY cid)",
        [],
        |row| row.get::<_, String>(0),
    )?;
    let search_name_column_exists = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('files') WHERE name = 'search_name')",
        [],
        |row| row.get::<_, bool>(0),
    )?;
    let tag_columns = connection.query_row(
        "SELECT COUNT(*) FROM pragma_table_info('files') WHERE name IN ('tags', 'tag_keys')",
        [],
        |row| row.get::<_, i64>(0),
    )?;
    let boot_scoped_identity_columns = connection.query_row(
        "SELECT (SELECT COUNT(*) FROM pragma_table_info('files')
                 WHERE name IN ('device', 'inode'))
              + (SELECT COUNT(*) FROM pragma_table_info('directory_snapshots')
                 WHERE name IN ('device', 'inode'))",
        [],
        |row| row.get::<_, i64>(0),
    )?;
    if !normalized_fts_schema.contains("content=''")
        || !normalized_fts_schema.contains("contentless_delete=1")
        || !normalized_fts_schema.contains("detail=full")
        || !normalized_fts_schema.contains("remove_diacritics0categories''l*m*n*co''")
        || !search_name_column_exists
        || tag_columns != 2
        || boot_scoped_identity_columns != 0
        || fts_columns != "name,content"
        || snippet_columns != "file_rowid,preview"
        || !normalized_snippet_schema.contains("check(length(preview)<=1024)")
        || required_table_count != 8
        || visible_file_count_trigger_count != 3
        || path_configuration_columns != "singleton,revision,preferences"
        || search_root_mount_columns != "root_path,mount_point"
        || search_path_root_state_columns
            != "root_path,descendant_lower,descendant_upper,unavailable"
        || required_index_count != 8
        || stage_columns
            != "path,metadata_stage_state,content_stage_state,content_digest,content_cooldown_until_ms"
        || raw_fts_content_table_exists
    {
        return Err(SearchError::InvalidDatabaseSchema {
            message: format!(
                "schema {SCHEMA_VERSION} requires an exact durable path snapshot without device or inode signatures, root mount points, normalized search names, tag columns, a space-tokenized contentless full-detail FTS, bounded snippets, content cooldown stage columns, and a trigger-kept visible file count"
            ),
        });
    }
    Ok(())
}
