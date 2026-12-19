use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use file_search::mime::{MimeDatabase, NameType};

use crate::error::{SearchError, SearchResult};
use crate::extractor::{is_markup, text_form, ExtractionStatus};
use crate::model::SearchFileKind;
use crate::text_matching::{name_index_text, normalize_search_text};

use super::schema::VISIBLE_FILE_COUNT_SCHEMA;
use super::{IndexedEntryStageState, SearchDatabase, SEARCH_CONTENT_PREVIEW_CHARACTER_LIMIT};

const LEGACY_TOMBSTONE_RECOVERY_MIGRATION: &str = "legacy_tombstone_recovery_v1";

impl SearchDatabase {
    /// 按 `PRAGMA user_version` 只向前迁移，确保旧索引可以逐步收敛到当前 schema。
    pub(super) fn migrate(&self) -> SearchResult<()> {
        let current: i64 = self
            .connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if current < 1 {
            // 旧库缺少增量扫描签名；NULL 会强制首次升级后重新索引一次。
            if !self.column_exists("files", "mtime_ns")? {
                self.connection
                    .execute_batch("ALTER TABLE files ADD COLUMN mtime_ns INTEGER;")?;
            }
        }
        if current < 2 {
            self.backfill_stage_state_rows()?;
        }
        if current < 3 && !self.column_exists("files", "observation_state")? {
            self.connection.execute_batch(
                "ALTER TABLE files ADD COLUMN observation_state TEXT NOT NULL DEFAULT 'observable'
                    CHECK (observation_state IN ('observable', 'inaccessible'));",
            )?;
        }
        if current < 4 && !self.column_exists("files", "scan_generation")? {
            self.connection.execute_batch(
                "ALTER TABLE files ADD COLUMN scan_generation INTEGER NOT NULL DEFAULT 0;
                 CREATE TABLE IF NOT EXISTS index_scans (
                    scan_generation INTEGER PRIMARY KEY AUTOINCREMENT,
                    state TEXT NOT NULL CHECK (state IN ('running', 'complete', 'aborted')),
                    started_ms INTEGER NOT NULL,
                    finished_ms INTEGER
                 );
                 CREATE TABLE IF NOT EXISTS scan_scopes (
                    scan_generation INTEGER NOT NULL,
                    scope_path TEXT NOT NULL,
                    scope_kind TEXT NOT NULL CHECK (scope_kind IN ('exact', 'tree')),
                    state TEXT NOT NULL CHECK (
                        state IN ('complete', 'inaccessible', 'missing', 'policy_excluded')
                    ),
                    PRIMARY KEY (scan_generation, scope_path, state)
                 ) WITHOUT ROWID;
                 CREATE INDEX IF NOT EXISTS files_scan_generation
                    ON files(scan_generation, tombstoned);",
            )?;
        }
        if current < 5 {
            self.migrate_fts_rowids()?;
        }
        if current < 6 && !self.column_exists("files", "ctime_ns")? {
            self.connection
                .execute_batch("ALTER TABLE files ADD COLUMN ctime_ns INTEGER;")?;
        }
        if current < 7 {
            self.connection.execute_batch(
                "CREATE TABLE IF NOT EXISTS directory_snapshots (
                    path TEXT PRIMARY KEY,
                    parent_path TEXT NOT NULL,
                    root_path TEXT NOT NULL,
                    mtime_ns INTEGER NOT NULL,
                    ctime_ns INTEGER NOT NULL,
                    observation_state TEXT NOT NULL DEFAULT 'observable'
                        CHECK (observation_state IN ('observable', 'inaccessible'))
                 );
                 CREATE INDEX IF NOT EXISTS directory_snapshots_root_path
                    ON directory_snapshots(root_path, path);
                 CREATE INDEX IF NOT EXISTS directory_snapshots_parent_path
                    ON directory_snapshots(parent_path, path);
                 DROP INDEX IF EXISTS files_scan_generation;
                 DROP TABLE IF EXISTS scan_scopes;
                 DROP TABLE IF EXISTS index_scans;",
            )?;
        }
        if current < 8 {
            self.migrate_paths_to_blob()?;
        }
        if current < 9 {
            self.migrate_fulltext_storage()?;
        }
        if current < 10 {
            self.migrate_path_configuration()?;
        }
        if current < 11 {
            self.reset_skipped_office_content_stage()?;
        }
        if current < 12 {
            self.migrate_search_text_rules()?;
        }
        if current < 13 {
            self.migrate_content_types(&MimeDatabase::system())?;
        }
        if current < 14 {
            self.requeue_text_content(&MimeDatabase::system())?;
        }
        if current < 15 {
            self.add_content_cooldown_columns()?;
        }
        if current < 16 {
            self.add_tag_columns()?;
        }
        if current < 17 {
            self.reread_tagged_rows(17)?;
        }
        if current < 18 {
            self.add_visible_file_count()?;
        }
        if current < 19 {
            self.drop_boot_scoped_identities()?;
        }
        if current < 20 {
            self.reread_tagged_rows(20)?;
        }
        if current < 21 {
            self.add_search_path_root_states()?;
        }
        Ok(())
    }

    /// schema 19：签名和挂载记录不再存设备号、inode（原因见 `FileSignature`）。存着的 mtime、
    /// ctime、大小仍然有效，所以只删列：升级后的启动核对照常跳过没变的文件，不重建。
    /// 走过 schema 8 重建的库本来就没有这些列。
    fn drop_boot_scoped_identities(&self) -> SearchResult<()> {
        let transaction = self.connection.unchecked_transaction()?;
        for (table, column) in [
            ("files", "device"),
            ("files", "inode"),
            ("directory_snapshots", "device"),
            ("directory_snapshots", "inode"),
            ("search_root_mounts", "device"),
        ] {
            if self.column_exists(table, column)? {
                transaction.execute_batch(&format!("ALTER TABLE {table} DROP COLUMN {column};"))?;
            }
        }
        transaction.pragma_update(None, "user_version", 19)?;
        transaction.commit()?;
        Ok(())
    }

    /// schema 18：可见行数改由触发器记下（`VISIBLE_FILE_COUNT_SCHEMA`），升级时按现有行数一次对齐。
    fn add_visible_file_count(&self) -> SearchResult<()> {
        let transaction = self.connection.unchecked_transaction()?;
        transaction.execute_batch(VISIBLE_FILE_COUNT_SCHEMA)?;
        transaction.pragma_update(None, "user_version", 18)?;
        transaction.commit()?;
        Ok(())
    }

    /// 存下的标签要重新读的升级。带标签的行标成还没读过，走 schema 16 那条路：启动核对只补读这些
    /// 文件、文件夹的标签，不重读正文；没标签的行不动。
    /// - schema 17：标签带上了颜色（文件上另存在 `user.bennu.tag_colors`）。
    /// - schema 20：名字里的 `/` 是层级，名字按层规范化，`tag_keys` 还记上每一层上层。
    fn reread_tagged_rows(&self, version: i64) -> SearchResult<()> {
        let transaction = self.connection.unchecked_transaction()?;
        transaction.execute_batch("UPDATE files SET tags = NULL, tag_keys = '' WHERE tags <> '';")?;
        transaction.pragma_update(None, "user_version", version)?;
        transaction.commit()?;
        Ok(())
    }

    fn add_search_path_root_states(&self) -> SearchResult<()> {
        let transaction = self.connection.unchecked_transaction()?;
        transaction.execute_batch(super::schema::PATH_CONFIGURATION_SCHEMA)?;
        transaction.pragma_update(None, "user_version", 21)?;
        transaction.commit()?;
        Ok(())
    }

    /// schema 16：条目的标签。旧行 `tags` 是 NULL（还没读）：启动核对看到签名没变但标签没读的
    /// 文件只补读标签，不重读正文；文件夹那一行由同一次核对补上。
    /// 按父目录的索引换成只收非文件夹行的 `(parent_path, path)`：核对直接子项要按 path 翻页，
    /// 旧索引按修改时间排，每页都得把整个文件夹读出来重排，文件夹行进来后大文件夹会慢到不能用。
    fn add_tag_columns(&self) -> SearchResult<()> {
        let transaction = self.connection.unchecked_transaction()?;
        transaction.execute_batch("DROP INDEX IF EXISTS files_parent_visible_modified_name;")?;
        if !self.column_exists("files", "tags")? {
            transaction.execute_batch("ALTER TABLE files ADD COLUMN tags TEXT;")?;
        }
        if !self.column_exists("files", "tag_keys")? {
            transaction
                .execute_batch("ALTER TABLE files ADD COLUMN tag_keys TEXT NOT NULL DEFAULT '';")?;
        }
        transaction.pragma_update(None, "user_version", 16)?;
        transaction.commit()?;
        Ok(())
    }

    /// schema 15：stage 行记下已入索引文字的指纹和正文冷却截止时间。旧行两列都是 NULL：
    /// 指纹未知，下次一定改写全文；没有冷却，下次变化马上抽取。
    fn add_content_cooldown_columns(&self) -> SearchResult<()> {
        let transaction = self.connection.unchecked_transaction()?;
        for column in ["content_digest", "content_cooldown_until_ms"] {
            if !self.column_exists("file_stage_state", column)? {
                transaction.execute_batch(&format!(
                    "ALTER TABLE file_stage_state ADD COLUMN {column} INTEGER;"
                ))?;
            }
        }
        transaction.pragma_update(None, "user_version", 15)?;
        transaction.commit()?;
        Ok(())
    }

    /// schema 14：文字类正文以前只要转码成功就入索引，开头没有 NUL 的二进制（游戏资源、
    /// 数据库文件）被当成乱码文字存了进去，正文也可能超过上限；现在转出来不像文字的不存
    /// 正文、正文按字节截断。contentless FTS 不存原文，认不出哪些是乱码，按文字读过正文的
    /// 文件全部重新排队，由服务在后台重新提取。
    fn requeue_text_content(&self, types: &MimeDatabase) -> SearchResult<()> {
        let transaction = self.connection.unchecked_transaction()?;
        let indexed = transaction
            .prepare(
                "SELECT path, mime_type FROM files
                 WHERE content_status = ?1 AND mime_type IS NOT NULL",
            )?
            .query_map(
                [serde_json::to_string(&ExtractionStatus::Indexed)?],
                |row| Ok((row.get::<_, Vec<u8>>(0)?, row.get::<_, String>(1)?)),
            )?
            .collect::<Result<Vec<_>, _>>()?;
        {
            let mut queue_content = transaction.prepare(
                "UPDATE file_stage_state SET content_stage_state = 'pending' WHERE path = ?1",
            )?;
            for (path, mime_type) in &indexed {
                if text_form(mime_type, types).is_some() {
                    queue_content.execute([path])?;
                }
            }
        }
        transaction.pragma_update(None, "user_version", 14)?;
        transaction.commit()?;
        Ok(())
    }

    /// schema 13：文件类型改由系统类型库判断，正文按类型取（识别编码、长文本读开头、网页
    /// 与 XML 去标签）。按名字重算类型列；以下文件的内容阶段置回 pending，由服务在后台
    /// 重新处理：以前跳过正文的（可能是现在认得的文字、别的编码、过长的文本）；名字定不下
    /// 类型的（要看内容）；按原文入了索引的网页与 XML（要去标签）。
    pub(super) fn migrate_content_types(&self, types: &MimeDatabase) -> SearchResult<()> {
        let transaction = self.connection.unchecked_transaction()?;
        let files = transaction
            .prepare("SELECT rowid, path FROM files WHERE kind = ?1")?
            .query_map([SearchFileKind::File.as_storage_value()], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, Vec<u8>>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        {
            let mut update_type =
                transaction.prepare("UPDATE files SET mime_type = ?2 WHERE rowid = ?1")?;
            let mut queue_content = transaction.prepare(
                "UPDATE file_stage_state SET content_stage_state = 'pending' WHERE path = ?1",
            )?;
            for (rowid, path) in &files {
                let name_type = Path::new(OsStr::from_bytes(path))
                    .file_name()
                    .map_or(NameType::Unknown, |name| types.type_from_name(name));
                let (mime_type, needs_content_again) = match name_type {
                    NameType::Known(mime_type) => {
                        let markup = is_markup(&mime_type, types);
                        (Some(mime_type), markup)
                    }
                    NameType::Candidates(_) | NameType::Unknown => (None, true),
                };
                update_type.execute(rusqlite::params![rowid, mime_type])?;
                if needs_content_again {
                    queue_content.execute([path])?;
                }
            }
        }
        transaction.execute(
            "UPDATE file_stage_state SET content_stage_state = 'pending'
             WHERE content_stage_state = 'skipped'",
            [],
        )?;
        transaction.pragma_update(None, "user_version", 13)?;
        transaction.commit()?;
        Ok(())
    }

    /// schema 12：名称改按规范化子串、内容改按规范化切词（`text_matching`）。回填规范化
    /// 名称，按新分词器重建 FTS；名称文本立即写入（升级后马上能按名称搜），已提取内容的
    /// 文件把内容阶段重置为 pending，由服务在后台重新提取——contentless FTS 不存原文，
    /// 旧内容无法就地改写。
    fn migrate_search_text_rules(&self) -> SearchResult<()> {
        let transaction = self.connection.unchecked_transaction()?;
        if !self.column_exists("files", "search_name")? {
            transaction.execute_batch(
                "ALTER TABLE files ADD COLUMN search_name TEXT NOT NULL DEFAULT '';",
            )?;
        }
        {
            let mut names = transaction.prepare("SELECT rowid, display_name FROM files")?;
            let mut update =
                transaction.prepare("UPDATE files SET search_name = ?2 WHERE rowid = ?1")?;
            let mut rows = names.query([])?;
            while let Some(row) = rows.next()? {
                let display_name: String = row.get(1)?;
                update.execute(rusqlite::params![
                    row.get::<_, i64>(0)?,
                    normalize_search_text(&display_name)
                ])?;
            }
        }
        let indexed_names = transaction
            .prepare(
                "SELECT fts.rowid, f.search_name
                 FROM file_search_fts AS fts
                 JOIN files AS f ON f.rowid = fts.rowid",
            )?
            .query_map([], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        transaction.execute_batch("DROP TABLE file_search_fts;")?;
        transaction.execute_batch(super::schema::FULLTEXT_INDEX_SCHEMA)?;
        {
            let mut insert = transaction
                .prepare("INSERT INTO file_search_fts(rowid, name, content) VALUES (?1, ?2, '')")?;
            for (rowid, search_name) in &indexed_names {
                insert.execute(rusqlite::params![rowid, name_index_text(search_name)])?;
            }
        }
        transaction.execute(
            "UPDATE file_stage_state
             SET content_stage_state = 'pending'
             WHERE content_stage_state = 'complete'
               AND path IN (SELECT path FROM files WHERE content_status = ?1)",
            [serde_json::to_string(&ExtractionStatus::Indexed)?],
        )?;
        transaction.pragma_update(None, "user_version", 12)?;
        transaction.commit()?;
        Ok(())
    }

    /// docx/xlsx/pptx/odt 从“跳过”升级为可进程内提取后，这些格式存量的
    /// skipped 内容阶段必须重置为 pending：签名比较只放行非 pending 行，
    /// 不重置的话存量 Office 文件在文件变更前永远不会被重新提取。
    fn reset_skipped_office_content_stage(&self) -> SearchResult<()> {
        const OFFICE_MIME_TYPES: [&str; 4] = [
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
            "application/vnd.oasis.opendocument.text",
        ];
        let transaction = self.connection.unchecked_transaction()?;
        transaction.execute(
            "UPDATE file_stage_state
             SET content_stage_state = 'pending'
             WHERE content_stage_state = 'skipped'
               AND path IN (
                   SELECT path FROM files
                   WHERE mime_type IN (?1, ?2, ?3, ?4)
               )",
            rusqlite::params![
                OFFICE_MIME_TYPES[0],
                OFFICE_MIME_TYPES[1],
                OFFICE_MIME_TYPES[2],
                OFFICE_MIME_TYPES[3]
            ],
        )?;
        // 每一步只记自己到达的版本：写成最新版本的话，这一步之后中断会跳过后面的迁移。
        transaction.pragma_update(None, "user_version", 11)?;
        transaction.commit()?;
        Ok(())
    }

    fn migrate_path_configuration(&self) -> SearchResult<()> {
        let transaction = self.connection.unchecked_transaction()?;
        transaction.execute_batch(super::schema::PATH_CONFIGURATION_SCHEMA)?;
        transaction.pragma_update(None, "user_version", 10)?;
        transaction.commit()?;
        Ok(())
    }

    fn migrate_fulltext_storage(&self) -> SearchResult<()> {
        let transaction = self.connection.unchecked_transaction()?;
        let old_row_count =
            transaction.query_row("SELECT COUNT(*) FROM file_search_fts", [], |row| {
                row.get::<_, i64>(0)
            })?;
        let missing_file_count = transaction.query_row(
            "SELECT COUNT(*)
             FROM file_search_fts AS old
             LEFT JOIN files AS f ON f.rowid = old.rowid
             WHERE f.rowid IS NULL",
            [],
            |row| row.get::<_, i64>(0),
        )?;
        if missing_file_count != 0 {
            return Err(SearchError::InvalidDatabaseSchema {
                message: format!(
                    "schema 8 FTS rowid coverage is incomplete: {missing_file_count} orphan FTS rows"
                ),
            });
        }

        transaction.execute_batch(
            "CREATE VIRTUAL TABLE file_search_fts_v9
                USING fts5(
                    name,
                    content,
                    content = '',
                    contentless_delete = 1,
                    detail = full
                );
             CREATE TABLE file_search_snippets_v9 (
                file_rowid INTEGER PRIMARY KEY,
                preview TEXT NOT NULL CHECK (length(preview) <= 1024)
             );
             INSERT INTO file_search_fts_v9(rowid, name, content)
                SELECT rowid, name, content FROM file_search_fts;",
        )?;
        transaction.execute(
            "INSERT INTO file_search_snippets_v9(file_rowid, preview)
             SELECT rowid, substr(content, 1, ?1)
             FROM file_search_fts
             WHERE content IS NOT NULL AND content <> ''",
            [SEARCH_CONTENT_PREVIEW_CHARACTER_LIMIT as i64],
        )?;

        let new_row_count =
            transaction.query_row("SELECT COUNT(*) FROM file_search_fts_v9", [], |row| {
                row.get::<_, i64>(0)
            })?;
        let invalid_preview_count = transaction.query_row(
            "SELECT COUNT(*) FROM file_search_snippets_v9
             WHERE length(preview) > ?1 OR preview = ''",
            [SEARCH_CONTENT_PREVIEW_CHARACTER_LIMIT as i64],
            |row| row.get::<_, i64>(0),
        )?;
        let new_orphan_count = transaction.query_row(
            "SELECT COUNT(*)
             FROM file_search_fts_v9 AS migrated
             LEFT JOIN files AS f ON f.rowid = migrated.rowid
             WHERE f.rowid IS NULL",
            [],
            |row| row.get::<_, i64>(0),
        )?;
        if new_row_count != old_row_count || invalid_preview_count != 0 || new_orphan_count != 0 {
            return Err(SearchError::InvalidDatabaseSchema {
                message: format!(
                    "schema 9 FTS validation failed: expected {old_row_count} rows, copied {new_row_count}, invalid previews {invalid_preview_count}, orphan rows {new_orphan_count}"
                ),
            });
        }

        transaction.execute_batch(
            "DROP TABLE file_search_fts;
             ALTER TABLE file_search_fts_v9 RENAME TO file_search_fts;
             ALTER TABLE file_search_snippets_v9 RENAME TO file_search_snippets;",
        )?;
        transaction.pragma_update(None, "user_version", 9)?;
        transaction.commit()?;
        Ok(())
    }

    fn migrate_paths_to_blob(&self) -> SearchResult<()> {
        let transaction = self.connection.unchecked_transaction()?;
        // 非 Unix 旧 TEXT 无法证明原生编码，派生索引必须清空并由启动扫描重建。
        #[cfg(not(unix))]
        transaction.execute_batch(
            "DELETE FROM file_search_fts;
             DELETE FROM file_stage_state;
             DELETE FROM directory_snapshots;
             DELETE FROM files;",
        )?;
        transaction.execute_batch(
            "CREATE TABLE files_path_migration (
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
                scan_generation INTEGER NOT NULL DEFAULT 0
             );
             INSERT INTO files_path_migration (
                rowid, path, parent_path, display_name, kind, size, modified_ms, accessed_ms,
                created_ms, mime_type, content_status, tombstoned, mtime_ns, ctime_ns,
                observation_state, scan_generation
             )
                SELECT rowid, CAST(path AS BLOB), CAST(parent_path AS BLOB), display_name, kind, size,
                       modified_ms, accessed_ms, created_ms, mime_type, content_status, tombstoned,
                       mtime_ns, ctime_ns, observation_state, scan_generation
                FROM files;
             DROP TABLE files;
             ALTER TABLE files_path_migration RENAME TO files;
             CREATE TABLE file_stage_state_path_migration (
                path BLOB PRIMARY KEY,
                metadata_stage_state TEXT NOT NULL,
                content_stage_state TEXT NOT NULL
             );
             INSERT INTO file_stage_state_path_migration
                SELECT CAST(path AS BLOB), metadata_stage_state, content_stage_state
                FROM file_stage_state;
             DROP TABLE file_stage_state;
             ALTER TABLE file_stage_state_path_migration RENAME TO file_stage_state;
             CREATE TABLE directory_snapshots_path_migration (
                path BLOB PRIMARY KEY,
                parent_path BLOB NOT NULL,
                root_path BLOB NOT NULL,
                mtime_ns INTEGER NOT NULL,
                ctime_ns INTEGER NOT NULL,
                observation_state TEXT NOT NULL DEFAULT 'observable'
                    CHECK (observation_state IN ('observable', 'inaccessible'))
             );
             INSERT INTO directory_snapshots_path_migration
                SELECT CAST(path AS BLOB), CAST(parent_path AS BLOB), CAST(root_path AS BLOB),
                       mtime_ns, ctime_ns, observation_state
                FROM directory_snapshots;
             DROP TABLE directory_snapshots;
             ALTER TABLE directory_snapshots_path_migration RENAME TO directory_snapshots;",
        )?;
        transaction.commit()?;
        Ok(())
    }

    fn migrate_fts_rowids(&self) -> SearchResult<()> {
        let transaction = self.connection.unchecked_transaction()?;
        transaction.execute_batch(
            "DROP TABLE IF EXISTS file_search_fts_rowid_migration;
             CREATE VIRTUAL TABLE file_search_fts_rowid_migration
                USING fts5(path UNINDEXED, name, content);
             INSERT INTO file_search_fts_rowid_migration(rowid, path, name, content)
                SELECT f.rowid, old.path, old.name, old.content
                FROM file_search_fts AS old
                JOIN files AS f ON f.path = old.path;
             DROP TABLE file_search_fts;
             ALTER TABLE file_search_fts_rowid_migration RENAME TO file_search_fts;",
        )?;
        transaction.commit()?;
        Ok(())
    }

    pub(super) fn recover_legacy_tombstones_once(&self) -> SearchResult<()> {
        let migration_completed = self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM search_data_migrations WHERE name = ?1)",
            [LEGACY_TOMBSTONE_RECOVERY_MIGRATION],
            |row| row.get::<_, bool>(0),
        )?;
        if migration_completed {
            return Ok(());
        }

        let transaction = self.connection.unchecked_transaction()?;
        let tombstones_exist = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM files WHERE tombstoned <> 0)",
            [],
            |row| row.get::<_, bool>(0),
        )?;
        if tombstones_exist {
            transaction.execute(
                "DELETE FROM file_search_snippets
                 WHERE file_rowid IN (SELECT rowid FROM files WHERE tombstoned <> 0)",
                [],
            )?;
            transaction.execute(
                "DELETE FROM file_search_fts
                 WHERE rowid IN (SELECT rowid FROM files WHERE tombstoned <> 0)",
                [],
            )?;
            transaction.execute(
                "DELETE FROM file_stage_state
                 WHERE path IN (SELECT path FROM files WHERE tombstoned <> 0)",
                [],
            )?;
            transaction.execute("DELETE FROM files WHERE tombstoned <> 0", [])?;
        }
        transaction.execute(
            "INSERT INTO search_data_migrations(name) VALUES(?1)",
            [LEGACY_TOMBSTONE_RECOVERY_MIGRATION],
        )?;
        transaction.commit()?;
        Ok(())
    }

    fn backfill_stage_state_rows(&self) -> SearchResult<()> {
        let mut statement = self
            .connection
            .prepare("SELECT path, content_status FROM files")?;
        let rows = statement.query_map([], |row| {
            let path: String = row.get(0)?;
            let content_status: String = row.get(1)?;
            Ok((path, content_status))
        })?;

        for row in rows {
            let (path, content_status) = row?;
            let extraction_status: ExtractionStatus = serde_json::from_str(&content_status)?;
            let stage_state =
                IndexedEntryStageState::from_legacy_content_status(&extraction_status);
            self.upsert_stage_state_by_storage_path(&path, &stage_state)?;
        }

        Ok(())
    }

    pub(super) fn column_exists(&self, table: &str, column: &str) -> SearchResult<bool> {
        let mut statement = self
            .connection
            .prepare(&format!("PRAGMA table_info({table})"))?;
        let exists = statement
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<Result<Vec<_>, _>>()?
            .iter()
            .any(|name| name == column);
        Ok(exists)
    }
}
