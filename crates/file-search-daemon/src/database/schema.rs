use rusqlite::{Connection, OptionalExtension};

use crate::error::{SearchError, SearchResult};

use super::search::register_name_search;
use super::{SearchDatabase, SCHEMA_VERSION};

/// `id` 是全文索引和预览认这一行的号。写明成主键：没写明的行号，整库抄一遍（`VACUUM INTO`）时可能重排。
///
/// 两个阶段、正文指纹、冷却截止时间只有文件有，文件夹是 NULL。
pub(super) const BASE_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS files (
        id INTEGER PRIMARY KEY,
        path BLOB NOT NULL UNIQUE,
        parent_path BLOB NOT NULL,
        display_name TEXT NOT NULL,
        kind TEXT NOT NULL,
        size INTEGER NOT NULL,
        modified_ms INTEGER,
        accessed_ms INTEGER,
        created_ms INTEGER,
        mime_type TEXT,
        content_status TEXT NOT NULL,
        mtime_ns INTEGER,
        ctime_ns INTEGER,
        observation_state TEXT NOT NULL DEFAULT 'observable'
            CHECK (observation_state IN ('observable', 'inaccessible')),
        search_name TEXT NOT NULL DEFAULT '',
        tags TEXT,
        tag_keys TEXT NOT NULL DEFAULT '',
        metadata_stage_state TEXT,
        content_stage_state TEXT,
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
    );";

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
/// 触发器，数会漂）。执行时按现有行对齐一次，新库、升级共用这一段。
pub(super) const VISIBLE_FILE_COUNT_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS visible_file_count (
        singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
        visible_files INTEGER NOT NULL
     ) WITHOUT ROWID;
     INSERT OR REPLACE INTO visible_file_count(singleton, visible_files)
        SELECT 1, COUNT(*) FROM files WHERE observation_state = 'observable';
     CREATE TRIGGER visible_file_count_insert AFTER INSERT ON files
        WHEN NEW.observation_state = 'observable'
     BEGIN
        UPDATE visible_file_count SET visible_files = visible_files + 1;
     END;
     CREATE TRIGGER visible_file_count_delete AFTER DELETE ON files
        WHEN OLD.observation_state = 'observable'
     BEGIN
        UPDATE visible_file_count SET visible_files = visible_files - 1;
     END;
     CREATE TRIGGER visible_file_count_update AFTER UPDATE OF observation_state ON files
        WHEN (OLD.observation_state = 'observable') <> (NEW.observation_state = 'observable')
     BEGIN
        UPDATE visible_file_count
        SET visible_files = visible_files
            + (NEW.observation_state = 'observable')
            - (OLD.observation_state = 'observable');
     END;";

/// 每次打开都执行（没有才建），旧库下次打开就补上，不必升版本。`files_visible_search_name`
/// 只放可见文件的规范化名字（2026-12-03 用户主机 53 万行 17 MB，整张 `files` 189 MB）：
/// 1～2 个字的词全文索引查不了、只能逐个比名字，在它上面比，对上了才回表。`files_visible_han_name`
/// 又只放带汉字的（同一台机器 2601 行）：按拼音找名字在它上面比。
pub(super) const QUERY_INDEXES: &str = "CREATE INDEX IF NOT EXISTS files_visible_modified_name
        ON files(observation_state, modified_ms DESC, display_name);
     CREATE INDEX IF NOT EXISTS files_child_files
        ON files(parent_path, path)
        WHERE kind <> 'directory';
     CREATE INDEX IF NOT EXISTS files_content_refresh_due
        ON files(content_cooldown_until_ms)
        WHERE content_stage_state = 'pending' AND content_cooldown_until_ms IS NOT NULL;
     CREATE INDEX IF NOT EXISTS files_tagged
        ON files(observation_state, modified_ms DESC, display_name)
        WHERE tags <> '';
     CREATE INDEX IF NOT EXISTS files_visible_search_name
        ON files(search_name)
        WHERE observation_state = 'observable';
     CREATE INDEX IF NOT EXISTS files_visible_han_name
        ON files(search_name)
        WHERE observation_state = 'observable' AND search_name GLOB '*[一-鿿]*';
     CREATE INDEX IF NOT EXISTS directory_snapshots_root_path
        ON directory_snapshots(root_path, path);
     CREATE INDEX IF NOT EXISTS directory_snapshots_parent_path
        ON directory_snapshots(parent_path, path);";

impl SearchDatabase {
    /// 空库建好全部结构；已经是现在这一版的补上缺的查询索引。旧版本在打开时先升过了（`migration`）。
    pub(super) fn initialize(&self) -> SearchResult<()> {
        let is_new = self.connection.query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM sqlite_schema)",
            [],
            |row| row.get::<_, bool>(0),
        )?;
        if is_new {
            let transaction = self.connection.unchecked_transaction()?;
            transaction.execute_batch(BASE_SCHEMA)?;
            transaction.execute_batch(VISIBLE_FILE_COUNT_SCHEMA)?;
            transaction.execute_batch(PATH_CONFIGURATION_SCHEMA)?;
            transaction.execute_batch(FULLTEXT_INDEX_SCHEMA)?;
            transaction.execute_batch(SNIPPET_SCHEMA)?;
            transaction.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            transaction.commit()?;
        }
        self.connection.execute_batch(QUERY_INDEXES)?;
        register_name_search(&self.connection)?;
        self.verify_search_storage_schema()
    }

    pub(super) fn verify_search_storage_schema(&self) -> SearchResult<()> {
        verify_search_storage_schema(&self.connection)
    }
}

const FILE_COLUMNS: &str = "id,path,parent_path,display_name,kind,size,modified_ms,accessed_ms,\
    created_ms,mime_type,content_status,mtime_ns,ctime_ns,observation_state,search_name,tags,\
    tag_keys,metadata_stage_state,content_stage_state,content_digest,content_cooldown_until_ms";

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
               'files', 'directory_snapshots', 'file_search_fts', 'file_search_snippets',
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
               'files_content_refresh_due',
               'directory_snapshots_root_path',
               'directory_snapshots_parent_path',
               'files_tagged',
               'files_visible_search_name',
               'files_visible_han_name'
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
    let file_columns = connection.query_row(
        "SELECT COALESCE(group_concat(name, ','), '')
         FROM (SELECT name FROM pragma_table_info('files') ORDER BY cid)",
        [],
        |row| row.get::<_, String>(0),
    )?;
    if !normalized_fts_schema.contains("content=''")
        || !normalized_fts_schema.contains("contentless_delete=1")
        || !normalized_fts_schema.contains("detail=full")
        || !normalized_fts_schema.contains("remove_diacritics0categories''l*m*n*co''")
        || file_columns != FILE_COLUMNS
        || fts_columns != "name,content"
        || snippet_columns != "file_rowid,preview"
        || !normalized_snippet_schema.contains("check(length(preview)<=1024)")
        || required_table_count != 6
        || visible_file_count_trigger_count != 3
        || path_configuration_columns != "singleton,revision,preferences"
        || search_root_mount_columns != "root_path,mount_point"
        || search_path_root_state_columns
            != "root_path,descendant_lower,descendant_upper,unavailable"
        || required_index_count != 8
        || raw_fts_content_table_exists
    {
        return Err(SearchError::InvalidDatabaseSchema {
            message: format!(
                "schema {SCHEMA_VERSION} requires the exact file columns, root mount points, a space-tokenized contentless full-detail FTS, bounded snippets, and a trigger-kept visible file count"
            ),
        });
    }
    Ok(())
}
