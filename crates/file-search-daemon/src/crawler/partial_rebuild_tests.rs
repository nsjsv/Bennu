//! 只补一部分：再启动时、报来变化的路径、漏看的文件夹、巡查。

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

use rusqlite::Connection;
use tempfile::{tempdir, TempDir};
use tokio_util::sync::CancellationToken;

use crate::crawler::SearchIndexer;
use crate::database::SearchDatabase;
use crate::model::SearchQuery;
use crate::query_state::QueryState;

use super::{config_for, expire_content_cooldowns, writer_in};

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
