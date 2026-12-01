use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OpenFlags, OptionalExtension};

use file_core::{Tag, TagColor, TagName};

use crate::error::{SearchError, SearchResult};
use crate::extractor::{DurableContentStageState, ExtractionStatus};
use crate::model::SearchFileKind;
use crate::path_encoding::{path_from_storage, storage_bytes};
use crate::text_matching::{content_index_text, name_index_text, normalize_search_text};
use content_cooldown::{content_cooldown_until_ms, fulltext_digest, record_cooling_file};
use file_search::filter_semantics::tag_keys_storage_value;
use write_batch::WriteSavepoint;

#[path = "database/content_cooldown.rs"]
mod content_cooldown;
#[path = "database/known_entry.rs"]
mod known_entry;
#[path = "database/migration.rs"]
mod migration;
#[path = "database/path_configuration.rs"]
mod path_configuration;
#[path = "database/scan.rs"]
mod scan;
#[path = "database/schema.rs"]
mod schema;
#[path = "database/search.rs"]
mod search;
#[path = "database/storage_rebuild.rs"]
mod storage_rebuild;
#[cfg(unix)]
#[path = "database/storage_workspace.rs"]
mod storage_workspace;
#[path = "database/write_batch.rs"]
mod write_batch;

pub(crate) use content_cooldown::wall_clock_ms;
pub(crate) use known_entry::{
    DirectorySignature, DirectorySnapshot, EntryObservationState, KnownDirectChild, KnownDirectory,
    KnownFileEntry,
};
pub use known_entry::{FileSignature, KnownEntryState};
pub(crate) use path_configuration::SearchRootMount;
pub(crate) use scan::{
    validate_classification_batch, FileClassification, ObservedFile,
    MAX_CLASSIFICATION_BATCH_BYTES, MAX_CLASSIFICATION_BATCH_ENTRIES, MAX_KNOWN_ENTRY_PAGE_ENTRIES,
};

/// Bumped whenever the on-disk schema changes in a way that requires a migration.
pub(crate) const SCHEMA_VERSION: i64 = 18;
pub(super) const SEARCH_CONTENT_PREVIEW_CHARACTER_LIMIT: usize = 1_024;

const WRITER_PAGE_CACHE_KIB: i64 = 2_048;
const READER_PAGE_CACHE_KIB: i64 = 512;
const NORMAL_BUSY_TIMEOUT_MILLIS: i64 = 5_000;
const WAL_AUTOCHECKPOINT_PAGES: i64 = 128;
const WAL_JOURNAL_LIMIT_BYTES: i64 = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryStageProgress {
    Pending,
    Complete,
    Skipped,
}

impl EntryStageProgress {
    fn as_storage_value(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Complete => "complete",
            Self::Skipped => "skipped",
        }
    }

    fn from_storage_value(value: &str) -> SearchResult<Self> {
        match value {
            "pending" => Ok(Self::Pending),
            "complete" => Ok(Self::Complete),
            "skipped" => Ok(Self::Skipped),
            _ => Err(SearchError::InvalidQuery(format!(
                "unsupported entry stage progress: {value}"
            ))),
        }
    }

    fn is_pending(self) -> bool {
        matches!(self, Self::Pending)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedEntryStageState {
    pub metadata: EntryStageProgress,
    pub content: EntryStageProgress,
}

impl IndexedEntryStageState {
    fn allows_signature_skip(&self) -> bool {
        !self.metadata.is_pending() && !self.content.is_pending()
    }

    pub fn pending() -> Self {
        Self {
            metadata: EntryStageProgress::Pending,
            content: EntryStageProgress::Pending,
        }
    }

    fn from_legacy_content_status(extraction_status: &ExtractionStatus) -> Self {
        Self {
            metadata: EntryStageProgress::Complete,
            content: content_stage_progress_for_status(extraction_status),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedFile {
    pub path: PathBuf,
    pub parent_path: PathBuf,
    pub display_name: String,
    pub kind: SearchFileKind,
    pub size: u64,
    pub modified_ms: Option<i64>,
    pub accessed_ms: Option<i64>,
    pub created_ms: Option<i64>,
    pub mime_type: Option<String>,
    pub stage_state: IndexedEntryStageState,
    pub content: Option<String>,
    pub extraction_status: ExtractionStatus,
    pub device: Option<u64>,
    /// Filesystem inode and nanosecond mtime used for incremental crawls.
    /// Mirrors how tracker-miner-fs keys change detection off inode + mtime.
    pub inode: Option<u64>,
    pub mtime_ns: Option<i64>,
    pub ctime_ns: Option<i64>,
    /// 条目的标签（名字和颜色，见 `file_core::tags`）。
    pub tags: Vec<Tag>,
}

#[derive(Debug)]
pub(crate) enum ScanFileMutation {
    Observable(IndexedFile),
    Inaccessible {
        scope: PathBuf,
        file: IndexedFile,
    },
    /// 正文还在冷却：只记这次的元数据，正文等冷却到期再补建。
    ContentCooling(ObservedFileMetadata),
    /// 内容没变（大小、mtime、inode 都和入库时一样），只是标签、权限这类 ctime 才记的东西变了，
    /// 或者升级前入库的文件还没读过标签：只记元数据，正文和全文索引原样保留。
    MetadataChanged(ObservedFileMetadata),
}

/// 一个已入库文件这次观察到的元数据（不含正文）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ObservedFileMetadata {
    pub path: PathBuf,
    pub signature: FileSignature,
    pub modified_ms: Option<i64>,
    pub accessed_ms: Option<i64>,
    pub created_ms: Option<i64>,
    pub mime_type: Option<String>,
    pub tags: Vec<Tag>,
}

struct QueryVisibleMetadataRow<'file> {
    path: &'file Path,
    parent_path: &'file Path,
    display_name: &'file str,
    kind: &'file SearchFileKind,
    size: u64,
    modified_ms: Option<i64>,
    accessed_ms: Option<i64>,
    created_ms: Option<i64>,
    mime_type: Option<&'file str>,
    extraction_status: &'file ExtractionStatus,
    signature: FileSignature,
    tags: &'file [Tag],
}

struct FulltextContentRow<'file> {
    path: &'file Path,
    display_name: &'file str,
    content: Option<&'file str>,
}

impl IndexedFile {
    fn query_visible_metadata_row(&self) -> QueryVisibleMetadataRow<'_> {
        QueryVisibleMetadataRow {
            path: &self.path,
            parent_path: &self.parent_path,
            display_name: &self.display_name,
            kind: &self.kind,
            size: self.size,
            modified_ms: self.modified_ms,
            accessed_ms: self.accessed_ms,
            created_ms: self.created_ms,
            mime_type: self.mime_type.as_deref(),
            extraction_status: &self.extraction_status,
            signature: FileSignature {
                device: self.device,
                inode: self.inode,
                mtime_ns: self.mtime_ns,
                ctime_ns: self.ctime_ns,
                size: self.size,
            },
            tags: &self.tags,
        }
    }

    fn fulltext_content_row(&self) -> FulltextContentRow<'_> {
        FulltextContentRow {
            path: &self.path,
            display_name: &self.display_name,
            content: self.content.as_deref(),
        }
    }
}

pub struct SearchDatabase {
    connection: Connection,
}

impl SearchDatabase {
    /// Opens the single writable connection. Only the dedicated writer thread
    /// should hold one of these so that all writes are serialized through it,
    /// the way tracker-miner-fs funnels every store operation through one queue.
    pub fn open(path: &Path) -> SearchResult<Self> {
        let connection = Connection::open(path)?;
        verify_supported_schema(&connection)?;
        let connection = storage_rebuild::rebuild_schema_eight_database(path, connection)?;
        configure_writer_connection(&connection)?;
        let database = Self { connection };
        database.initialize()?;
        Ok(database)
    }

    /// 打开受固定页缓存约束的只读连接；连接数量由协议和 daemon reader owner 限制。
    pub fn open_read_only(path: &Path) -> SearchResult<Self> {
        let connection = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        verify_supported_schema(&connection)?;
        verify_current_schema(&connection)?;
        schema::verify_search_storage_schema(&connection)?;
        configure_read_only_connection(&connection)?;
        Ok(Self { connection })
    }

    pub fn in_memory() -> SearchResult<Self> {
        let connection = Connection::open_in_memory()?;
        verify_supported_schema(&connection)?;
        configure_writer_connection(&connection)?;
        let database = Self { connection };
        database.initialize()?;
        Ok(database)
    }

    pub(crate) fn interrupt_handle(&self) -> rusqlite::InterruptHandle {
        self.connection.get_interrupt_handle()
    }

    pub fn upsert_file(&self, file: &IndexedFile) -> SearchResult<()> {
        let transaction = WriteSavepoint::begin(&self.connection)?;
        write_observable_file(&transaction, file)?;
        transaction.release()?;
        Ok(())
    }

    fn upsert_stage_state_by_storage_path(
        &self,
        storage_path: &str,
        stage_state: &IndexedEntryStageState,
    ) -> SearchResult<()> {
        self.connection.execute(
            "INSERT INTO file_stage_state (path, metadata_stage_state, content_stage_state)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(path) DO UPDATE SET
                metadata_stage_state = excluded.metadata_stage_state,
                content_stage_state = excluded.content_stage_state",
            params![
                storage_path,
                stage_state.metadata.as_storage_value(),
                stage_state.content.as_storage_value(),
            ],
        )?;
        Ok(())
    }

    pub fn upsert_inaccessible_file(&self, file: &IndexedFile) -> SearchResult<()> {
        let transaction = WriteSavepoint::begin(&self.connection)?;
        let metadata_row = file.query_visible_metadata_row();
        upsert_inaccessible_metadata(&transaction, &metadata_row)?;
        upsert_stage_state(&transaction, metadata_row.path, &file.stage_state)?;
        transaction.release()?;
        Ok(())
    }

    pub(crate) fn apply_file_batch(&self, mutations: &[ScanFileMutation]) -> SearchResult<()> {
        let transaction = WriteSavepoint::begin(&self.connection)?;
        for mutation in mutations {
            match mutation {
                ScanFileMutation::Observable(file) => write_observable_file(&transaction, file)?,
                ScanFileMutation::Inaccessible { file, .. } => {
                    let metadata_row = file.query_visible_metadata_row();
                    upsert_inaccessible_metadata(&transaction, &metadata_row)?;
                    upsert_stage_state(&transaction, metadata_row.path, &file.stage_state)?;
                }
                ScanFileMutation::ContentCooling(file) => record_cooling_file(&transaction, file)?,
                ScanFileMutation::MetadataChanged(file) => {
                    update_observed_metadata(&transaction, file)?;
                }
            }
        }
        transaction.release()?;
        Ok(())
    }

    pub fn content_status(&self, path: &Path) -> SearchResult<Option<ExtractionStatus>> {
        let status_json: Option<String> = self
            .connection
            .query_row(
                "SELECT content_status FROM files WHERE path = ?1",
                params![path_to_storage(path)],
                |row| row.get(0),
            )
            .optional()?;
        status_json
            .map(|json| serde_json::from_str(&json).map_err(Into::into))
            .transpose()
    }

    pub fn entry_stage_state(&self, path: &Path) -> SearchResult<Option<IndexedEntryStageState>> {
        let stage_row: Option<(String, String)> = self
            .connection
            .query_row(
                "SELECT metadata_stage_state, content_stage_state
                 FROM file_stage_state
                 WHERE path = ?1",
                params![path_to_storage(path)],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        stage_row
            .map(|(metadata_stage_state, content_stage_state)| {
                Ok(IndexedEntryStageState {
                    metadata: EntryStageProgress::from_storage_value(&metadata_stage_state)?,
                    content: EntryStageProgress::from_storage_value(&content_stage_state)?,
                })
            })
            .transpose()
    }
}

pub(crate) fn inspect_existing_schema(path: &Path) -> SearchResult<()> {
    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    verify_supported_schema(&connection)
}

fn verify_supported_schema(connection: &Connection) -> SearchResult<()> {
    let found = connection.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))?;
    if found > SCHEMA_VERSION {
        return Err(SearchError::UnsupportedDatabaseSchema {
            found,
            supported: SCHEMA_VERSION,
        });
    }
    Ok(())
}

fn verify_current_schema(connection: &Connection) -> SearchResult<()> {
    let found = connection.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))?;
    if found != SCHEMA_VERSION {
        return Err(SearchError::InvalidDatabaseSchema {
            message: format!(
                "read-only search requires schema {SCHEMA_VERSION}, found schema {found}"
            ),
        });
    }
    Ok(())
}

fn configure_writer_connection(connection: &Connection) -> SearchResult<()> {
    connection.pragma_update(None, "journal_mode", "WAL")?;
    connection.pragma_update(None, "busy_timeout", NORMAL_BUSY_TIMEOUT_MILLIS)?;
    connection.pragma_update(None, "synchronous", "NORMAL")?;
    connection.pragma_update(None, "cache_size", -WRITER_PAGE_CACHE_KIB)?;
    connection.pragma_update(None, "mmap_size", 0_i64)?;
    connection.pragma_update(None, "temp_store", "FILE")?;
    connection.pragma_update(None, "wal_autocheckpoint", WAL_AUTOCHECKPOINT_PAGES)?;
    connection.pragma_update(None, "journal_size_limit", WAL_JOURNAL_LIMIT_BYTES)?;
    Ok(())
}

fn configure_read_only_connection(connection: &Connection) -> SearchResult<()> {
    connection.pragma_update(None, "busy_timeout", NORMAL_BUSY_TIMEOUT_MILLIS)?;
    connection.pragma_update(None, "cache_size", -READER_PAGE_CACHE_KIB)?;
    connection.pragma_update(None, "mmap_size", 0_i64)?;
    connection.pragma_update(None, "temp_store", "FILE")?;
    Ok(())
}

fn upsert_query_visible_metadata(
    connection: &Connection,
    metadata_row: &QueryVisibleMetadataRow<'_>,
) -> SearchResult<()> {
    let path = path_to_storage(metadata_row.path);
    let parent_path = path_to_storage(metadata_row.parent_path);
    let content_status = serde_json::to_string(metadata_row.extraction_status)?;
    connection
        .prepare_cached(
            "INSERT INTO files (
            path, parent_path, display_name, kind, size, modified_ms, accessed_ms,
            created_ms, mime_type, content_status, device, inode, mtime_ns, ctime_ns, search_name,
            tags, tag_keys, tombstoned, observation_state
         )
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, 0, 'observable')
         ON CONFLICT(path) DO UPDATE SET
            parent_path = excluded.parent_path,
            display_name = excluded.display_name,
            search_name = excluded.search_name,
            kind = excluded.kind,
            size = excluded.size,
            modified_ms = excluded.modified_ms,
            accessed_ms = excluded.accessed_ms,
            created_ms = excluded.created_ms,
            mime_type = excluded.mime_type,
            content_status = excluded.content_status,
            device = excluded.device,
            inode = excluded.inode,
            mtime_ns = excluded.mtime_ns,
            ctime_ns = excluded.ctime_ns,
            tags = excluded.tags,
            tag_keys = excluded.tag_keys,
            tombstoned = 0,
            observation_state = 'observable'",
        )?
        .execute(params![
            path,
            parent_path,
            metadata_row.display_name,
            metadata_row.kind.as_storage_value(),
            metadata_row.size as i64,
            metadata_row.modified_ms,
            metadata_row.accessed_ms,
            metadata_row.created_ms,
            metadata_row.mime_type,
            content_status,
            metadata_row.signature.device.map(|device| device as i64),
            metadata_row.signature.inode.map(|inode| inode as i64),
            metadata_row.signature.mtime_ns,
            metadata_row.signature.ctime_ns,
            normalize_search_text(metadata_row.display_name),
            tags_storage_value(metadata_row.tags),
            tag_keys_storage_value(metadata_row.tags),
        ])?;
    Ok(())
}

fn upsert_inaccessible_metadata(
    connection: &Connection,
    metadata_row: &QueryVisibleMetadataRow<'_>,
) -> SearchResult<()> {
    let path = path_to_storage(metadata_row.path);
    let parent_path = path_to_storage(metadata_row.parent_path);
    let content_status = serde_json::to_string(metadata_row.extraction_status)?;
    connection
        .prepare_cached(
            "INSERT INTO files (
            path, parent_path, display_name, kind, size, modified_ms, accessed_ms,
            created_ms, mime_type, content_status, device, inode, mtime_ns, ctime_ns, search_name,
            tags, tag_keys, tombstoned, observation_state
         )
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, 0, 'inaccessible')
         ON CONFLICT(path) DO UPDATE SET
            parent_path = excluded.parent_path,
            display_name = excluded.display_name,
            search_name = excluded.search_name,
            kind = excluded.kind,
            size = excluded.size,
            modified_ms = excluded.modified_ms,
            accessed_ms = excluded.accessed_ms,
            created_ms = excluded.created_ms,
            mime_type = excluded.mime_type,
            device = excluded.device,
            inode = excluded.inode,
            mtime_ns = excluded.mtime_ns,
            ctime_ns = excluded.ctime_ns,
            tags = excluded.tags,
            tag_keys = excluded.tag_keys,
            tombstoned = 0,
            observation_state = 'inaccessible'",
        )?
        .execute(params![
            path,
            parent_path,
            metadata_row.display_name,
            metadata_row.kind.as_storage_value(),
            metadata_row.size as i64,
            metadata_row.modified_ms,
            metadata_row.accessed_ms,
            metadata_row.created_ms,
            metadata_row.mime_type,
            content_status,
            metadata_row.signature.device.map(|device| device as i64),
            metadata_row.signature.inode.map(|inode| inode as i64),
            metadata_row.signature.mtime_ns,
            metadata_row.signature.ctime_ns,
            normalize_search_text(metadata_row.display_name),
            tags_storage_value(metadata_row.tags),
            tag_keys_storage_value(metadata_row.tags),
        ])?;
    Ok(())
}

/// `files.tags` 列：一行一个「名字\t颜色」（合法的标签名里没有控制字符）；没有标签是空串，
/// NULL 只留给还没读过标签的行（升级上来的）。
fn tags_storage_value(tags: &[Tag]) -> String {
    tags.iter()
        .map(|tag| format!("{}\t{}", tag.name.as_str(), tag.color.as_str()))
        .collect::<Vec<_>>()
        .join("\n")
}

fn tags_from_storage(value: &str) -> Vec<Tag> {
    value
        .split('\n')
        .filter_map(|line| {
            let (name, color) = line.split_once('\t')?;
            Some(Tag {
                name: TagName::parse(name).ok()?,
                color: TagColor::parse(color)?,
            })
        })
        .collect()
}

impl SearchDatabase {
    /// 索引里出现过的全部标签（名字 + 颜色），按名字的比较写法再按颜色排好；同名同色不同大小写
    /// 留按字节最小的那种写法（不随扫描顺序变，集合没变就不会误报变化）。只扫带标签的行（部分
    /// 索引），每次提交后都要跑，不能随索引大小变慢。
    pub(crate) fn known_tags(&self) -> SearchResult<Vec<Tag>> {
        let mut statement = self.connection.prepare_cached(
            "SELECT tags FROM files INDEXED BY files_tagged
             WHERE tags <> '' AND tombstoned = 0 AND observation_state = 'observable'",
        )?;
        let mut by_key = BTreeMap::new();
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let value: String = row.get(0)?;
            for tag in tags_from_storage(&value) {
                let spelling = by_key
                    .entry(tag.identity())
                    .or_insert_with(|| tag.clone());
                if tag.name < spelling.name {
                    *spelling = tag;
                }
            }
        }
        Ok(by_key.into_values().collect())
    }
}

/// 只写能看到的元数据、签名和标签，正文、全文索引、内容状态不动；值都没变时不改写
/// （启动核对再看到同一个文件不产生写入）。
pub(super) fn update_observed_metadata(
    connection: &Connection,
    file: &ObservedFileMetadata,
) -> SearchResult<()> {
    let tags = tags_storage_value(&file.tags);
    connection
        .prepare_cached(
            "UPDATE files
             SET size = ?2, modified_ms = ?3, accessed_ms = ?4, created_ms = ?5, mime_type = ?6,
                 device = ?7, inode = ?8, mtime_ns = ?9, ctime_ns = ?10, tags = ?11,
                 tag_keys = ?12
             WHERE path = ?1
               AND (size IS NOT ?2 OR modified_ms IS NOT ?3 OR accessed_ms IS NOT ?4
                    OR created_ms IS NOT ?5 OR mime_type IS NOT ?6 OR device IS NOT ?7
                    OR inode IS NOT ?8 OR mtime_ns IS NOT ?9 OR ctime_ns IS NOT ?10
                    OR tags IS NOT ?11)",
        )?
        .execute(params![
            path_to_storage(&file.path),
            file.signature.size as i64,
            file.modified_ms,
            file.accessed_ms,
            file.created_ms,
            file.mime_type,
            file.signature.device.map(|device| device as i64),
            file.signature.inode.map(|inode| inode as i64),
            file.signature.mtime_ns,
            file.signature.ctime_ns,
            tags,
            tag_keys_storage_value(&file.tags),
        ])?;
    Ok(())
}

fn upsert_stage_state(
    connection: &Connection,
    path: &Path,
    stage_state: &IndexedEntryStageState,
) -> SearchResult<()> {
    connection
        .prepare_cached(
            "INSERT INTO file_stage_state (path, metadata_stage_state, content_stage_state)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(path) DO UPDATE SET
            metadata_stage_state = excluded.metadata_stage_state,
            content_stage_state = excluded.content_stage_state",
        )?
        .execute(params![
            path_to_storage(path),
            stage_state.metadata.as_storage_value(),
            stage_state.content.as_storage_value(),
        ])?;
    Ok(())
}

/// 元数据 → 全文 → stage：stage 行里的旧指纹要在全文比对之后才能覆盖。
fn write_observable_file(connection: &Connection, file: &IndexedFile) -> SearchResult<()> {
    let metadata_row = file.query_visible_metadata_row();
    upsert_query_visible_metadata(connection, &metadata_row)?;
    let content_digest = replace_fulltext_content(connection, &file.fulltext_content_row())?;
    let cooldown_until_ms = file
        .content
        .as_deref()
        .map(|content| content_cooldown_until_ms(content.len(), wall_clock_ms()));
    connection
        .prepare_cached(
            "INSERT INTO file_stage_state (
                path, metadata_stage_state, content_stage_state, content_digest,
                content_cooldown_until_ms
             )
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(path) DO UPDATE SET
                metadata_stage_state = excluded.metadata_stage_state,
                content_stage_state = excluded.content_stage_state,
                content_digest = excluded.content_digest,
                content_cooldown_until_ms = excluded.content_cooldown_until_ms",
        )?
        .execute(params![
            path_to_storage(metadata_row.path),
            file.stage_state.metadata.as_storage_value(),
            file.stage_state.content.as_storage_value(),
            content_digest,
            cooldown_until_ms,
        ])?;
    Ok(())
}

/// 文件夹行：全文里只有名字，名字由 path 定，所以只在这条路径第一次成为文件夹行时写全文，
/// 之后改时间、改标签都不碰全文。文件夹没有正文，也就没有 stage 行；原来是文件时留下的一并删掉，
/// 否则正文刷新会去读一个文件夹。
fn write_directory_row(connection: &Connection, directory: &IndexedFile) -> SearchResult<()> {
    let storage_path = path_to_storage(&directory.path);
    let was_directory = connection
        .prepare_cached("SELECT kind = 'directory' FROM files WHERE path = ?1")?
        .query_row(params![storage_path], |row| row.get::<_, bool>(0))
        .optional()?
        .unwrap_or(false);
    upsert_query_visible_metadata(connection, &directory.query_visible_metadata_row())?;
    if !was_directory {
        replace_fulltext_content(connection, &directory.fulltext_content_row())?;
        connection
            .prepare_cached("DELETE FROM file_stage_state WHERE path = ?1")?
            .execute(params![storage_path])?;
    }
    Ok(())
}

/// 返回写进去（或本来就在）的文字的指纹。
fn replace_fulltext_content(
    connection: &Connection,
    fulltext_row: &FulltextContentRow<'_>,
) -> SearchResult<i64> {
    let storage_path = path_to_storage(fulltext_row.path);
    let (file_rowid, indexed_digest): (i64, Option<i64>) = connection
        .prepare_cached(
            "SELECT f.rowid, s.content_digest
             FROM files AS f
             LEFT JOIN file_stage_state AS s ON s.path = f.path
             WHERE f.path = ?1",
        )?
        .query_row(params![storage_path], |row| Ok((row.get(0)?, row.get(1)?)))?;
    let name_text = name_index_text(&normalize_search_text(fulltext_row.display_name));
    let content_text = content_index_text(fulltext_row.content.unwrap_or(""));
    let preview = fulltext_row
        .content
        .and_then(bounded_search_content_preview);
    let digest = fulltext_digest(&name_text, &content_text, preview.as_deref());
    // 同样的文字再写一遍只会多出一个 segment 和之后的合并，删插都省掉。
    if indexed_digest == Some(digest) {
        return Ok(digest);
    }
    connection
        .prepare_cached("DELETE FROM file_search_fts WHERE rowid = ?1")?
        .execute(params![file_rowid])?;
    connection
        .prepare_cached("DELETE FROM file_search_snippets WHERE file_rowid = ?1")?
        .execute(params![file_rowid])?;
    connection
        .prepare_cached("INSERT INTO file_search_fts (rowid, name, content) VALUES (?1, ?2, ?3)")?
        .execute(params![file_rowid, name_text, content_text])?;
    if let Some(preview) = preview {
        // 命中身份只属于 FTS；预览受硬上限约束，不能成为正文副本。
        connection
            .prepare_cached(
                "INSERT INTO file_search_snippets (file_rowid, preview) VALUES (?1, ?2)",
            )?
            .execute(params![file_rowid, preview])?;
    }
    Ok(digest)
}

fn bounded_search_content_preview(content: &str) -> Option<String> {
    let preview = content
        .chars()
        .take(SEARCH_CONTENT_PREVIEW_CHARACTER_LIMIT)
        .collect::<String>();
    (!preview.is_empty()).then_some(preview)
}

fn path_to_storage(path: &Path) -> Vec<u8> {
    storage_bytes(path)
}

fn path_from_storage_bytes(bytes: Vec<u8>) -> PathBuf {
    path_from_storage(bytes)
}

struct RecursiveStorageRange {
    exact_path: Vec<u8>,
    descendant_lower: Vec<u8>,
    descendant_upper: Vec<u8>,
}

fn recursive_storage_range(path: &Path) -> RecursiveStorageRange {
    let exact_path = path_to_storage(path);
    let separator = storage_bytes(Path::new(std::path::MAIN_SEPARATOR_STR));
    let mut descendant_lower = exact_path.clone();
    if !descendant_lower.ends_with(&separator) {
        descendant_lower.extend_from_slice(&separator);
    }
    let mut descendant_upper = descendant_lower.clone();
    let upper_byte_position = descendant_upper
        .iter()
        .rposition(|byte| *byte < u8::MAX)
        .expect("platform path separator storage must have an upper bound");
    descendant_upper[upper_byte_position] += 1;
    descendant_upper.truncate(upper_byte_position + 1);
    RecursiveStorageRange {
        exact_path,
        descendant_lower,
        descendant_upper,
    }
}

fn content_stage_progress_for_status(extraction_status: &ExtractionStatus) -> EntryStageProgress {
    match extraction_status.durable_content_stage_state() {
        DurableContentStageState::Complete => EntryStageProgress::Complete,
        DurableContentStageState::Skipped => EntryStageProgress::Skipped,
    }
}

#[cfg(test)]
#[path = "database/migration_tests.rs"]
mod migration_tests;

#[cfg(all(test, unix))]
#[path = "database/path_identity_tests.rs"]
mod path_identity_tests;

#[cfg(test)]
#[path = "database/ranked_paging_tests.rs"]
mod ranked_paging_tests;

#[cfg(test)]
#[path = "database/ranking_golden_tests.rs"]
mod ranking_golden_tests;

#[cfg(test)]
#[path = "database/schema_tests.rs"]
mod schema_tests;

#[cfg(test)]
#[path = "database/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "database/visible_file_count_tests.rs"]
mod visible_file_count_tests;
