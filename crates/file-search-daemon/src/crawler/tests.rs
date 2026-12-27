use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use rusqlite::Connection;
use tempfile::{tempdir, TempDir};
use tokio_util::sync::CancellationToken;

use crate::config::SearchIndexConfig;
use crate::database::{EntryStageProgress, IndexedEntryStageState, SearchDatabase};
use crate::error::SearchError;
use crate::extractor::{CommandSpec, ExtractionExecutionMode, ExtractionStatus, TextForm};
use crate::model::{MimePattern, SearchEntryTypeRule, SearchQuery};
use crate::query_state::QueryState;
use crate::writer::IndexWriter;
use file_search::mime::MimeDatabase;

use super::{collapse_affected_prefixes, observed_file_signature, SearchIndexer};

pub(super) fn config_for(root: &std::path::Path) -> SearchIndexConfig {
    SearchIndexConfig {
        roots: vec![root.to_path_buf()],
        excluded_paths: Vec::new(),
        unavailable_roots: Vec::new(),
        content_indexing_enabled: true,
        max_extract_bytes: 1024,
    }
}

/// Opens a writer over a fresh on-disk database in its own directory, kept
/// separate from the content root so the database file is never itself
/// crawled.
pub(super) fn writer_in(db_dir: &tempfile::TempDir) -> Arc<IndexWriter> {
    let db_path = db_dir.path().join("search.sqlite");
    Arc::new(IndexWriter::spawn(SearchDatabase::open(&db_path).unwrap()))
}

/// 已入索引正文的冷却全部算作已到期，测试不用真等。
pub(super) fn expire_content_cooldowns(db_dir: &tempfile::TempDir) {
    Connection::open(db_dir.path().join("search.sqlite"))
        .unwrap()
        .execute(
            "UPDATE files SET content_cooldown_until_ms = 1
             WHERE content_cooldown_until_ms IS NOT NULL",
            [],
        )
        .unwrap();
}

#[test]
fn affected_prefix_collapse_respects_path_component_boundaries() {
    let collapsed = collapse_affected_prefixes(vec![
        PathBuf::from("/workspace/project"),
        PathBuf::from("/workspace/project/src"),
        PathBuf::from("/workspace/project"),
        PathBuf::from("/workspace/project-old"),
    ]);

    assert_eq!(
        collapsed,
        vec![
            PathBuf::from("/workspace/project"),
            PathBuf::from("/workspace/project-old"),
        ]
    );
}

#[test]
fn changed_path_collapse_preserves_nested_root_ownership() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    let nested_root = content.path().join("nested-root");
    fs::create_dir(&nested_root).unwrap();

    let writer = writer_in(&db_dir);
    let config = SearchIndexConfig {
        roots: vec![content.path().to_path_buf(), nested_root.clone()],
        ..config_for(content.path())
    };
    let indexer = SearchIndexer::new(writer, config);

    assert_eq!(
        indexer.collapse_paths_by_owning_root(vec![
            nested_root.join("changed.txt"),
            content.path().to_path_buf(),
        ]),
        vec![
            content.path().to_path_buf(),
            nested_root.join("changed.txt"),
        ]
    );
}

#[tokio::test]
async fn changed_text_file_pipeline_plan_exposes_stage_boundaries() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    let path = content.path().join("note.txt");
    fs::write(&path, "hello").unwrap();

    let writer = writer_in(&db_dir);
    let indexer = SearchIndexer::new(Arc::clone(&writer), config_for(content.path()));
    let metadata = fs::metadata(&path).unwrap();

    let changed_file_pipeline = indexer
        .plan_changed_file_pipeline(
            &path,
            &metadata,
            observed_file_signature(&metadata),
            &MimeDatabase::system(),
        )
        .await;

    assert_eq!(
        changed_file_pipeline.stage1_visible_fields.display_name,
        "note.txt"
    );
    assert_eq!(
        changed_file_pipeline.stage1_visible_fields.parent_path,
        content.path().to_path_buf()
    );
    assert_eq!(
        changed_file_pipeline.stage1_visible_fields.signature.size,
        5
    );
    assert_eq!(
        changed_file_pipeline
            .stage2_metadata_shape
            .mime_type
            .as_deref(),
        Some("text/plain")
    );
    assert_eq!(
        changed_file_pipeline
            .stage3_content_plan
            .extraction_plan
            .execution_mode,
        ExtractionExecutionMode::TextInProcess {
            form: TextForm::Plain
        }
    );
}

#[tokio::test]
async fn document_pipeline_plan_uses_isolated_subprocess_execution() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    let path = content.path().join("report.pdf");
    fs::write(&path, b"placeholder").unwrap();

    let writer = writer_in(&db_dir);
    let indexer = SearchIndexer::new(Arc::clone(&writer), config_for(content.path()));
    let metadata = fs::metadata(&path).unwrap();

    let changed_file_pipeline = indexer
        .plan_changed_file_pipeline(
            &path,
            &metadata,
            observed_file_signature(&metadata),
            &MimeDatabase::system(),
        )
        .await;

    assert_eq!(
        changed_file_pipeline
            .stage3_content_plan
            .extraction_plan
            .execution_mode,
        ExtractionExecutionMode::IsolatedSubprocess {
            command: CommandSpec {
                program: "pdftotext".to_owned(),
                args: vec!["{}".to_owned(), "-".to_owned()],
            },
            timeout: Duration::from_secs(10),
        }
    );
}

#[tokio::test]
async fn oversized_document_pipeline_plan_skips_stage3_before_extraction() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    let path = content.path().join("large.pdf");
    fs::write(&path, "needle").unwrap();

    let writer = writer_in(&db_dir);
    let mut config = config_for(content.path());
    config.max_extract_bytes = 2;
    let indexer = SearchIndexer::new(Arc::clone(&writer), config);
    let metadata = fs::metadata(&path).unwrap();

    let changed_file_pipeline = indexer
        .plan_changed_file_pipeline(
            &path,
            &metadata,
            observed_file_signature(&metadata),
            &MimeDatabase::system(),
        )
        .await;

    assert_eq!(
        changed_file_pipeline
            .stage3_content_plan
            .extraction_plan
            .execution_mode,
        ExtractionExecutionMode::SkipNow {
            skip_reason: ExtractionStatus::TooLarge,
        }
    );
}

#[tokio::test]
async fn indexes_text_and_skips_hidden_directories() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    fs::write(content.path().join("visible.txt"), "needle visible").unwrap();
    fs::create_dir(content.path().join(".hidden")).unwrap();
    fs::write(
        content.path().join(".hidden").join("hidden.txt"),
        "needle hidden",
    )
    .unwrap();

    let writer = writer_in(&db_dir);
    let indexer = SearchIndexer::new(Arc::clone(&writer), config_for(content.path()));
    indexer.rebuild().await.unwrap();

    let reader = SearchDatabase::open_read_only(&db_dir.path().join("search.sqlite")).unwrap();
    let batch = reader
        .search(&SearchQuery::global(1, "needle"), &QueryState::default())
        .unwrap();
    assert_eq!(batch.hits.len(), 1);
    assert_eq!(batch.hits[0].display_name, "visible.txt");
}

#[tokio::test]
async fn nested_root_has_one_owner_across_cold_and_warm_rebuilds() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    let nested_root = content.path().join("nested-root");
    fs::create_dir(&nested_root).unwrap();
    fs::write(nested_root.join("owned.txt"), "nested needle").unwrap();

    let writer = writer_in(&db_dir);
    let config = SearchIndexConfig {
        roots: vec![content.path().to_path_buf(), nested_root],
        ..config_for(content.path())
    };
    let indexer = SearchIndexer::new(Arc::clone(&writer), config);
    indexer.rebuild().await.unwrap();
    let database_path = db_dir.path().join("search.sqlite");
    let reader = SearchDatabase::open_read_only(&database_path).unwrap();
    let cold_batch = reader
        .search(&SearchQuery::global(1, "needle"), &QueryState::default())
        .unwrap();
    assert_eq!(cold_batch.hits.len(), 1);
    drop(reader);

    indexer.rebuild().await.unwrap();
    let reader = SearchDatabase::open_read_only(&database_path).unwrap();
    let batch = reader
        .search(&SearchQuery::global(1, "needle"), &QueryState::default())
        .unwrap();
    assert_eq!(batch.hits.len(), 1);
    assert_eq!(batch.hits[0].display_name, "owned.txt");
}

/// 用户把隐藏目录里的文件夹加成搜索位置：外层的位置跳过隐藏目录时，不能连带删掉里面那个位置的索引。
#[tokio::test]
async fn a_root_inside_a_skipped_directory_keeps_its_rows() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    let nested_root = content.path().join(".local/share/nested-root");
    fs::create_dir_all(&nested_root).unwrap();
    fs::write(nested_root.join("owned.txt"), "nested needle").unwrap();

    let writer = writer_in(&db_dir);
    let config = SearchIndexConfig {
        roots: vec![nested_root.clone(), content.path().to_path_buf()],
        ..config_for(content.path())
    };
    let indexer = SearchIndexer::new(Arc::clone(&writer), config);
    let database_path = db_dir.path().join("search.sqlite");
    let owned_hits = || {
        SearchDatabase::open_read_only(&database_path)
            .unwrap()
            .search(&SearchQuery::global(1, "needle"), &QueryState::default())
            .unwrap()
            .hits
            .len()
    };

    indexer.rebuild().await.unwrap();
    assert_eq!(owned_hits(), 1);
    indexer.rebuild().await.unwrap();
    assert_eq!(owned_hits(), 1);
    indexer
        .rebuild_paths(vec![content.path().join(".local")])
        .await
        .unwrap();
    assert_eq!(owned_hits(), 1);
}

#[tokio::test]
async fn warm_check_reclassifies_unchanged_files_when_mime_semantics_changed() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    let path = content.path().join("legacy-image.png");
    fs::write(&path, "image payload").unwrap();

    let writer = writer_in(&db_dir);
    let indexer = SearchIndexer::new(Arc::clone(&writer), config_for(content.path()));
    indexer.rebuild().await.unwrap();
    let database_path = db_dir.path().join("search.sqlite");
    Connection::open(&database_path)
        .unwrap()
        .execute(
            "UPDATE files SET mime_type = NULL WHERE display_name = 'legacy-image.png'",
            [],
        )
        .unwrap();

    let refreshed = indexer.rebuild().await.unwrap();
    assert_eq!(refreshed.reindexed, 1);
    let reader = SearchDatabase::open_read_only(&database_path).unwrap();
    let mut image_query = SearchQuery::global(1, "");
    image_query.filters.entry_type_rules = vec![SearchEntryTypeRule::Mime(MimePattern::Prefix(
        "image/".to_owned(),
    ))];
    assert_eq!(
        reader
            .search(&image_query, &QueryState::default())
            .unwrap()
            .hits
            .len(),
        1
    );
    drop(reader);

    let converged = indexer.rebuild().await.unwrap();
    assert_eq!(converged.reindexed, 0);
}

#[tokio::test]
async fn rebuild_tombstones_deleted_files() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    let path = content.path().join("gone.txt");
    fs::write(&path, "needle").unwrap();

    let writer = writer_in(&db_dir);
    let indexer = SearchIndexer::new(Arc::clone(&writer), config_for(content.path()));
    indexer.rebuild().await.unwrap();
    fs::remove_file(&path).unwrap();
    indexer.rebuild().await.unwrap();

    let reader = SearchDatabase::open_read_only(&db_dir.path().join("search.sqlite")).unwrap();
    let batch = reader
        .search(&SearchQuery::global(1, "needle"), &QueryState::default())
        .unwrap();
    assert!(batch.hits.is_empty());
}

#[tokio::test]
async fn unchanged_files_are_skipped_on_second_pass() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    for index in 0..5 {
        fs::write(content.path().join(format!("file-{index}.txt")), "needle").unwrap();
    }

    let writer = writer_in(&db_dir);
    let indexer = SearchIndexer::new(Arc::clone(&writer), config_for(content.path()));

    let first = indexer.rebuild().await.unwrap();
    assert_eq!(first.scanned, 5);
    assert_eq!(first.reindexed, 5);
    assert_eq!(first.skipped, 0);

    // Nothing changed on disk, so the second pass re-extracts nothing.
    let second = indexer.rebuild().await.unwrap();
    assert_eq!(second.scanned, 0);
    assert_eq!(second.checked, 6);
    assert_eq!(second.changed, 0);
    assert_eq!(second.reindexed, 0);
    assert_eq!(second.skipped, 5);
    assert_eq!(second.directories_enumerated, 0);
    assert_eq!(second.database_mutations, 0);
    assert_eq!(second.content_reads, 0);
    assert_eq!(second.directory_snapshots_changed, 0);
}

#[tokio::test]
async fn restoring_an_unchanged_root_does_not_recrawl_its_subtree() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    let nested = content.path().join("nested");
    fs::create_dir(&nested).unwrap();
    fs::write(nested.join("kept.txt"), "kept needle").unwrap();

    let writer = writer_in(&db_dir);
    let first = SearchIndexer::new(Arc::clone(&writer), config_for(content.path()))
        .rebuild()
        .await
        .unwrap();
    assert_eq!(first.reindexed, 1);

    let saved = content.path().with_file_name("saved-root");
    fs::rename(content.path(), &saved).unwrap();
    fs::create_dir(content.path()).unwrap();
    let mut unavailable_config = config_for(content.path());
    unavailable_config
        .unavailable_roots
        .push(content.path().to_path_buf());
    let unavailable = SearchIndexer::new(Arc::clone(&writer), unavailable_config)
        .rebuild()
        .await
        .unwrap();
    assert_eq!(unavailable.scanned, 0);
    assert_eq!(unavailable.database_mutations, 0);

    fs::remove_dir(content.path()).unwrap();
    fs::rename(&saved, content.path()).unwrap();
    let restored = SearchIndexer::new(Arc::clone(&writer), config_for(content.path()))
        .rebuild()
        .await
        .unwrap();
    assert!(restored.directories_enumerated <= 1);
    assert_eq!(restored.reindexed, 0);
    assert_eq!(restored.content_reads, 0);

    expire_content_cooldowns(&db_dir);
    fs::write(nested.join("kept.txt"), "changed needle").unwrap();
    let changed = SearchIndexer::new(writer, config_for(content.path()))
        .rebuild()
        .await
        .unwrap();
    assert_eq!(changed.reindexed, 1);
    assert_eq!(changed.content_reads, 1);
}

#[tokio::test]
async fn warm_start_enumerates_only_the_parent_of_an_offline_new_file() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    fs::write(content.path().join("existing.txt"), "existing").unwrap();

    let writer = writer_in(&db_dir);
    let indexer = SearchIndexer::new(Arc::clone(&writer), config_for(content.path()));
    indexer.rebuild().await.unwrap();
    fs::write(content.path().join("new.txt"), "new needle").unwrap();

    let warm = indexer.rebuild().await.unwrap();

    assert_eq!(warm.directories_enumerated, 1);
    assert_eq!(warm.reindexed, 1);
    assert_eq!(warm.content_reads, 1);
    let reader = SearchDatabase::open_read_only(&db_dir.path().join("search.sqlite")).unwrap();
    assert_eq!(
        reader
            .search(&SearchQuery::global(1, "needle"), &QueryState::default())
            .unwrap()
            .hits
            .len(),
        1
    );
}

#[tokio::test]
async fn warm_start_replaces_a_known_directory_with_a_file() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    let replaced_path = content.path().join("replaced");
    fs::create_dir(&replaced_path).unwrap();
    fs::write(replaced_path.join("old.txt"), "old content").unwrap();

    let writer = writer_in(&db_dir);
    let indexer = SearchIndexer::new(Arc::clone(&writer), config_for(content.path()));
    indexer.rebuild().await.unwrap();

    fs::remove_dir_all(&replaced_path).unwrap();
    fs::write(&replaced_path, "replacement needle").unwrap();

    indexer.rebuild().await.unwrap();

    let reader = SearchDatabase::open_read_only(&db_dir.path().join("search.sqlite")).unwrap();
    let hits = reader
        .search(&SearchQuery::global(1, "replaced"), &QueryState::default())
        .unwrap()
        .hits;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].path, replaced_path);
    assert!(reader
        .search(&SearchQuery::global(2, "old"), &QueryState::default())
        .unwrap()
        .hits
        .is_empty());
}

#[tokio::test]
async fn unchanged_skipped_files_keep_durable_skip_state() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    // 名字说是文字，内容是二进制：正文跳过。
    let path = content.path().join("data.txt");
    fs::write(&path, [0u8, 1, 2, 3]).unwrap();

    let writer = writer_in(&db_dir);
    let indexer = SearchIndexer::new(Arc::clone(&writer), config_for(content.path()));

    let first = indexer.rebuild().await.unwrap();
    assert_eq!(first.reindexed, 1);

    let database = SearchDatabase::open_read_only(&db_dir.path().join("search.sqlite")).unwrap();
    assert_eq!(
        database.content_status(&path).unwrap(),
        Some(ExtractionStatus::Unsupported)
    );
    assert_eq!(
        database.entry_stage_state(&path).unwrap(),
        Some(IndexedEntryStageState {
            metadata: EntryStageProgress::Complete,
            content: EntryStageProgress::Skipped,
        })
    );

    let second = indexer.rebuild().await.unwrap();
    assert_eq!(second.scanned, 0);
    assert_eq!(second.checked, 2);
    assert_eq!(second.reindexed, 0);
    assert_eq!(second.skipped, 1);
}

#[tokio::test]
async fn rebuild_paths_only_scans_the_requested_file_and_keeps_skip_semantics() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    let first_path = content.path().join("first.txt");
    let second_path = content.path().join("second.txt");
    fs::write(&first_path, "alpha").unwrap();
    fs::write(&second_path, "beta").unwrap();

    let writer = writer_in(&db_dir);
    let indexer = SearchIndexer::new(Arc::clone(&writer), config_for(content.path()));
    indexer.rebuild().await.unwrap();

    let scoped = indexer
        .rebuild_paths(vec![first_path.clone()])
        .await
        .unwrap();
    assert_eq!(scoped.scanned, 1);
    assert_eq!(scoped.reindexed, 0);
    assert_eq!(scoped.skipped, 1);

    let reader = SearchDatabase::open_read_only(&db_dir.path().join("search.sqlite")).unwrap();
    let batch = reader
        .search(&SearchQuery::global(1, "beta"), &QueryState::default())
        .unwrap();
    assert_eq!(batch.hits.len(), 1);
    assert_eq!(batch.hits[0].display_name, "second.txt");
}

#[tokio::test]
async fn bulk_recovery_leaves_full_text_compaction_to_automerge() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    let database_path = db_dir.path().join("search.sqlite");
    let paths = (0..3)
        .map(|index| content.path().join(format!("file-{index}.txt")))
        .collect::<Vec<_>>();
    for path in &paths {
        fs::write(path, "needle").unwrap();
    }

    let writer = writer_in(&db_dir);
    let indexer = SearchIndexer::new(Arc::clone(&writer), config_for(content.path()));
    indexer.rebuild().await.unwrap();
    let segment_reader = Connection::open(&database_path).unwrap();
    let segment_count = || {
        segment_reader
            .query_row(
                "SELECT COUNT(DISTINCT segid) FROM file_search_fts_idx",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap()
    };

    expire_content_cooldowns(&db_dir);
    for (index, path) in paths.iter().take(2).enumerate() {
        fs::write(path, format!("needle local update {index}")).unwrap();
        indexer.rebuild_paths(vec![path.clone()]).await.unwrap();
    }
    let fragmented_segments = segment_count();
    assert!(fragmented_segments > 1);

    let unchanged = indexer.rebuild().await.unwrap();
    assert_eq!(unchanged.database_mutations, 0);
    // 全量核对不得触发 FTS optimize：启动时整库合并是 GB 级 IO 与内存峰值的来源，
    // 碎片由 FTS5 automerge 在写入时增量收敛。
    assert_eq!(segment_count(), fragmented_segments);

    fs::write(&paths[2], "needle bulk update with changed length").unwrap();
    let changed = indexer.rebuild().await.unwrap();
    assert_eq!(changed.database_mutations, 1);
    assert!(segment_count() > 1);
}

#[tokio::test]
async fn coverage_repair_enumerates_only_the_scope_direct_children() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    let nested = content.path().join("nested");
    fs::create_dir(&nested).unwrap();
    fs::write(content.path().join("direct.txt"), "direct").unwrap();
    fs::write(nested.join("deep.txt"), "deep").unwrap();

    let writer = writer_in(&db_dir);
    let indexer = SearchIndexer::new(Arc::clone(&writer), config_for(content.path()));
    indexer.rebuild().await.unwrap();

    let repair = indexer
        .rebuild_paths_with_progress_cancelled(
            vec![content.path().to_path_buf()],
            &CancellationToken::new(),
            |_| {},
        )
        .await
        .unwrap();

    assert_eq!(repair.checked, 0);
    assert_eq!(repair.directories_enumerated, 1);
    assert_eq!(repair.scanned, 1);
    assert_eq!(repair.reindexed, 0);
}

#[tokio::test]
async fn watch_budget_patrol_checks_parent_and_nested_directories_independently() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    let nested = content.path().join("nested");
    let direct_file = content.path().join("direct.txt");
    let nested_file = nested.join("deep.txt");
    fs::create_dir(&nested).unwrap();
    fs::write(&direct_file, "old direct").unwrap();
    fs::write(&nested_file, "old deep").unwrap();

    let writer = writer_in(&db_dir);
    let indexer = SearchIndexer::new(Arc::clone(&writer), config_for(content.path()));
    indexer.rebuild().await.unwrap();
    expire_content_cooldowns(&db_dir);
    fs::write(&direct_file, "fresh direct token").unwrap();
    fs::write(&nested_file, "fresh nested token").unwrap();

    let patrol = indexer
        .rebuild_paths_with_progress_cancelled(
            vec![content.path().to_path_buf(), nested],
            &CancellationToken::new(),
            |_| {},
        )
        .await
        .unwrap();

    assert_eq!(patrol.directories_enumerated, 2);
    assert_eq!(patrol.reindexed, 2);
    let reader = SearchDatabase::open_read_only(&db_dir.path().join("search.sqlite")).unwrap();
    assert_eq!(
        reader
            .search(&SearchQuery::global(1, "fresh"), &QueryState::default())
            .unwrap()
            .hits
            .len(),
        2
    );
}

#[tokio::test]
async fn rebuild_paths_tombstones_deleted_subtrees_without_a_full_rebuild() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    let removed_directory = content.path().join("removed");
    fs::create_dir(&removed_directory).unwrap();
    fs::write(removed_directory.join("gone.txt"), "vanish me").unwrap();
    fs::write(content.path().join("kept.txt"), "keep me").unwrap();

    let writer = writer_in(&db_dir);
    let indexer = SearchIndexer::new(Arc::clone(&writer), config_for(content.path()));
    indexer.rebuild().await.unwrap();

    fs::remove_dir_all(&removed_directory).unwrap();
    let scoped = indexer
        .rebuild_paths(vec![removed_directory.clone()])
        .await
        .unwrap();
    assert_eq!(scoped.scanned, 0);
    assert_eq!(scoped.reindexed, 0);
    assert_eq!(scoped.skipped, 0);

    let reader = SearchDatabase::open_read_only(&db_dir.path().join("search.sqlite")).unwrap();
    assert!(reader
        .search(&SearchQuery::global(1, "vanish"), &QueryState::default())
        .unwrap()
        .hits
        .is_empty());

    let kept_batch = reader
        .search(&SearchQuery::global(2, "keep"), &QueryState::default())
        .unwrap();
    assert_eq!(kept_batch.hits.len(), 1);
    assert_eq!(kept_batch.hits[0].display_name, "kept.txt");
}

#[tokio::test]
async fn modified_file_is_reindexed() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    let path = content.path().join("note.txt");
    fs::write(&path, "needle one").unwrap();

    let writer = writer_in(&db_dir);
    let indexer = SearchIndexer::new(Arc::clone(&writer), config_for(content.path()));
    indexer.rebuild().await.unwrap();

    // Rewriting with different-length content changes the recorded size, so
    // the signature no longer matches and the file must be re-indexed —
    // independent of mtime resolution, which avoids same-nanosecond flakiness.
    expire_content_cooldowns(&db_dir);
    fs::write(&path, "needle two words").unwrap();

    let second = indexer.rebuild().await.unwrap();
    assert_eq!(second.checked, 2);
    assert_eq!(second.changed, 1);
    assert_eq!(second.scanned, 1);
    assert_eq!(second.reindexed, 1);
    assert_eq!(second.skipped, 0);
    assert_eq!(second.directories_enumerated, 0);
    assert_eq!(second.database_mutations, 1);
    assert_eq!(second.content_reads, 1);

    let reader = SearchDatabase::open_read_only(&db_dir.path().join("search.sqlite")).unwrap();
    let batch = reader
        .search(&SearchQuery::global(1, "words"), &QueryState::default())
        .unwrap();
    assert_eq!(batch.hits.len(), 1);
}

#[tokio::test]
async fn permission_ctime_change_hides_and_recovers_an_unchanged_file() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    let path = content.path().join("permission.txt");
    fs::write(&path, "permission needle").unwrap();

    let writer = writer_in(&db_dir);
    let indexer = SearchIndexer::new(Arc::clone(&writer), config_for(content.path()));
    indexer.rebuild().await.unwrap();

    fs::set_permissions(&path, fs::Permissions::from_mode(0o0)).unwrap();
    let hidden = indexer.rebuild_paths(vec![path.clone()]).await.unwrap();
    assert_eq!(hidden.reindexed, 1);
    let reader = SearchDatabase::open_read_only(&db_dir.path().join("search.sqlite")).unwrap();
    assert!(reader
        .search(&SearchQuery::global(1, "needle"), &QueryState::default())
        .unwrap()
        .hits
        .is_empty());

    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let recovered = indexer.rebuild_paths(vec![path.clone()]).await.unwrap();
    assert_eq!(recovered.reindexed, 1);
    let hits = reader
        .search(&SearchQuery::global(2, "needle"), &QueryState::default())
        .unwrap()
        .hits;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].path, path);
}

/// 文件夹有一阵子进不去（没权限、网盘断了）：里面的先藏着，进得去了逐个核对，没动过的直接露出来，不重读正文。
#[tokio::test]
async fn files_of_a_folder_that_opens_again_come_back_without_being_read() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    let folder = content.path().join("folder");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("kept.txt"), "folder needle").unwrap();
    fs::write(folder.join("edited.txt"), "folder needle").unwrap();

    let writer = writer_in(&db_dir);
    let indexer = SearchIndexer::new(Arc::clone(&writer), config_for(content.path()));
    indexer.rebuild().await.unwrap();
    expire_content_cooldowns(&db_dir);
    let reader = SearchDatabase::open_read_only(&db_dir.path().join("search.sqlite")).unwrap();
    let hits = |terms: &str| {
        reader
            .search(&SearchQuery::global(1, terms), &QueryState::default())
            .unwrap()
            .hits
            .len()
    };
    assert_eq!(hits("needle"), 2);

    fs::set_permissions(&folder, fs::Permissions::from_mode(0o0)).unwrap();
    indexer.rebuild_paths(vec![folder.clone()]).await.unwrap();
    assert_eq!(hits("needle"), 0);

    fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(folder.join("edited.txt"), "another sentence").unwrap();
    let recovered = indexer.rebuild_paths(vec![folder]).await.unwrap();

    assert_eq!(recovered.content_reads, 1);
    assert_eq!(hits("needle"), 1);
    assert_eq!(hits("sentence"), 1);
    let settled = indexer.rebuild().await.unwrap();
    assert_eq!(settled.database_mutations, 0);
}

#[tokio::test]
async fn long_text_is_indexed_up_to_the_limit() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    let path = content.path().join("large.txt");
    fs::write(&path, "head tail").unwrap();

    let writer = writer_in(&db_dir);
    let mut config = config_for(content.path());
    config.max_extract_bytes = 4;
    let indexer = SearchIndexer::new(Arc::clone(&writer), config);
    indexer.rebuild().await.unwrap();

    let reader = SearchDatabase::open_read_only(&db_dir.path().join("search.sqlite")).unwrap();
    assert_eq!(
        reader.content_status(&path).unwrap(),
        Some(ExtractionStatus::Indexed)
    );
    let hits = |terms: &str| {
        reader
            .search(&SearchQuery::global(1, terms), &QueryState::default())
            .unwrap()
            .hits
            .len()
    };
    assert_eq!(hits("head"), 1);
    assert_eq!(hits("tail"), 0);
}

#[tokio::test]
async fn cancelled_full_and_local_crawls_do_not_tombstone_missing_files() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    let subtree = content.path().join("subtree");
    fs::create_dir(&subtree).unwrap();
    let missing_path = subtree.join("victim.bin");
    fs::write(&missing_path, "victim").unwrap();
    for index in 0..128 {
        fs::write(subtree.join(format!("unchanged-{index}.bin")), "unchanged").unwrap();
    }

    let writer = writer_in(&db_dir);
    let indexer = SearchIndexer::new(Arc::clone(&writer), config_for(content.path()));
    indexer.rebuild().await.unwrap();
    fs::remove_file(&missing_path).unwrap();

    let full_cancellation = CancellationToken::new();
    let cancel_from_full_progress = full_cancellation.clone();
    let full_error = indexer
        .rebuild_with_progress_cancelled(&full_cancellation, move |_| {
            cancel_from_full_progress.cancel();
        })
        .await
        .unwrap_err();
    assert!(matches!(full_error, SearchError::Cancelled));

    let local_cancellation = CancellationToken::new();
    let cancel_from_local_progress = local_cancellation.clone();
    let local_error = indexer
        .rebuild_paths_with_progress_cancelled(vec![subtree], &local_cancellation, move |_| {
            cancel_from_local_progress.cancel()
        })
        .await
        .unwrap_err();
    assert!(matches!(local_error, SearchError::Cancelled));

    let reader = SearchDatabase::open_read_only(&db_dir.path().join("search.sqlite")).unwrap();
    let hits = reader
        .search(&SearchQuery::global(1, "victim"), &QueryState::default())
        .unwrap()
        .hits;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].path, missing_path);
}

#[tokio::test]
async fn a_cancelled_crawl_commits_what_it_wrote_before_returning() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    fs::write(content.path().join("written.txt"), "needle").unwrap();

    let writer = writer_in(&db_dir);
    let indexer = SearchIndexer::new(Arc::clone(&writer), config_for(content.path()));
    let cancellation = CancellationToken::new();
    let cancel_after_first_write = cancellation.clone();
    let error = indexer
        .rebuild_with_progress_cancelled(&cancellation, move |progress| {
            // 第一次报进度时根目录已经列完，里面的文件已经交给写库线程。
            if progress.examined_entries > 0 {
                cancel_after_first_write.cancel();
            }
        })
        .await
        .unwrap_err();
    assert!(matches!(error, SearchError::Cancelled));

    // 不等批龄到期：工作一返回，它写过的东西别的连接就能读到，批不会留给下一件工作。
    let reader = SearchDatabase::open_read_only(&db_dir.path().join("search.sqlite")).unwrap();
    let hits = reader
        .search(&SearchQuery::global(1, "needle"), &QueryState::default())
        .unwrap()
        .hits;
    assert_eq!(hits.len(), 1);
}

fn hits(db_dir: &TempDir, terms: &str) -> usize {
    let reader = SearchDatabase::open_read_only(&db_dir.path().join("search.sqlite")).unwrap();
    let found = reader.search(&SearchQuery::global(1, terms), &QueryState::default());
    found.unwrap().hits.len()
}

/// 解包、`cp -a`、同步都会最后改文件夹的时间：同一批里既有上面的文件夹，又有它里面深处的东西，哪个都不能漏。
#[tokio::test]
async fn what_changed_deeper_down_is_not_lost_when_a_folder_above_it_changed_too() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    let outer = content.path().join("outer");
    let inner = outer.join("inner");
    fs::create_dir_all(&inner).unwrap();
    fs::write(inner.join("gone.txt"), "departed").unwrap();
    let indexer = SearchIndexer::new(writer_in(&db_dir), config_for(content.path()));
    indexer.rebuild().await.unwrap();
    assert_eq!(hits(&db_dir, "departed"), 1);

    fs::write(inner.join("new.txt"), "arrived").unwrap();
    fs::remove_file(inner.join("gone.txt")).unwrap();
    let changed = [
        content.path().to_path_buf(),
        inner.join("new.txt"),
        outer,
        inner.join("gone.txt"),
    ];
    indexer.rebuild_paths(changed.to_vec()).await.unwrap();

    assert_eq!(hits(&db_dir, "arrived"), 1);
    assert_eq!(hits(&db_dir, "departed"), 0);
}

/// 进不去的文件夹连同里面一层层的一起藏起来；又进得去了，里面一层层的也都回来。
#[tokio::test]
async fn everything_below_a_folder_that_opens_again_comes_back() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    let outer = content.path().join("outer");
    let deep = outer.join("inner/deep");
    fs::create_dir_all(&deep).unwrap();
    fs::write(deep.join("note.txt"), "buried").unwrap();
    let indexer = SearchIndexer::new(writer_in(&db_dir), config_for(content.path()));
    indexer.rebuild().await.unwrap();

    fs::set_permissions(&outer, fs::Permissions::from_mode(0o0)).unwrap();
    indexer.rebuild_paths(vec![outer.clone()]).await.unwrap();
    assert_eq!((hits(&db_dir, "buried"), hits(&db_dir, "deep")), (0, 0));

    fs::set_permissions(&outer, fs::Permissions::from_mode(0o700)).unwrap();
    indexer.rebuild_paths(vec![outer]).await.unwrap();
    assert_eq!((hits(&db_dir, "buried"), hits(&db_dir, "deep")), (1, 1));
}
