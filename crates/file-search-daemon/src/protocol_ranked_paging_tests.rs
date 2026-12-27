use std::path::Path;
use std::time::Duration;

use file_core::{Tag, TagColor, TagName};
use file_search::{search_via_socket, tagged_paths_via_socket};

use crate::database::{IndexedFile, SearchDatabase};
use crate::error::SearchError;
use crate::extractor::ExtractionStatus;
use crate::model::{
    IndexHealth, IndexPhase, IndexStatus, SearchCursor, SearchFileKind, SearchProviderFailure,
    SearchQuery, TagFilter, MAX_QUERY_RESULTS,
};

use super::serve_search_socket;

fn insert_needle(database: &SearchDatabase, path: &Path) {
    insert_tagged(database, path, Vec::new(), "needle");
}

fn insert_tagged(database: &SearchDatabase, path: &Path, tags: Vec<Tag>, content: &str) {
    database
        .upsert_file(&IndexedFile {
            path: path.to_path_buf(),
            parent_path: path.parent().unwrap().to_path_buf(),
            display_name: path.file_name().unwrap().to_string_lossy().into_owned(),
            kind: SearchFileKind::File,
            size: 6,
            modified_ms: Some(1),
            accessed_ms: None,
            created_ms: None,
            mime_type: Some("text/plain".to_owned()),
            stage_state: crate::IndexedEntryStageState {
                metadata: crate::EntryStageProgress::Complete,
                content: crate::EntryStageProgress::Complete,
            },
            content: Some(content.to_owned()),
            extraction_status: ExtractionStatus::Indexed,
            mtime_ns: Some(1),
            ctime_ns: Some(1),
            tags,
        })
        .unwrap();
}

/// 界面每翻一页都重新连接服务：定格必须跨连接可取，失效时客户端拿到结构化的过期失败。
#[tokio::test]
async fn ranked_pages_continue_across_connections_and_report_expiry() {
    let temp_dir = tempfile::tempdir().unwrap();
    let socket_path = temp_dir.path().join("search.sock");
    let db_path = temp_dir.path().join("search.sqlite");
    let writer_db = SearchDatabase::open(&db_path).unwrap();
    for index in 0..3 {
        insert_needle(
            &writer_db,
            &temp_dir.path().join(format!("note-{index}.txt")),
        );
    }
    let server = tokio::spawn(serve_search_socket(
        socket_path.clone(),
        db_path,
        IndexStatus {
            phase: IndexPhase::Complete,
            visible_indexed_files: 3,
            health: IndexHealth::Healthy,
            capabilities: Vec::new(),
            path_configuration: Default::default(),
        },
    ));
    for _ in 0..50 {
        if socket_path.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    // 标着同一个标签的比一页多，一个不漏、一个不重。
    let files = MAX_QUERY_RESULTS + 5;
    for index in 0..files {
        let tags = vec![Tag {
            name: TagName::parse("工作/发票").unwrap(),
            color: TagColor::Red,
        }];
        let path = temp_dir.path().join(format!("tagged-{index}"));
        insert_tagged(&writer_db, &path, tags, "");
    }
    let work = TagFilter {
        name: "工作".to_owned(),
        color: None,
    };
    let mut paths = tagged_paths_via_socket(&socket_path, work).await.unwrap();
    paths.sort();
    paths.dedup();
    assert_eq!(paths.len(), files);

    let mut query = SearchQuery::global(1, "needle");
    query.limit = 1;
    let mut names = Vec::new();
    let mut first_snapshot = None;
    loop {
        let batch = search_via_socket(&socket_path, query.clone())
            .await
            .unwrap();
        names.extend(batch.hits.into_iter().map(|hit| hit.display_name));
        let Some(cursor) = batch.next_cursor else {
            break;
        };
        if let SearchCursor::Snapshot { snapshot_id, .. } = cursor {
            first_snapshot.get_or_insert(snapshot_id);
        }
        query.query_id += 1;
        query.cursor = Some(cursor);
    }
    names.sort();
    assert_eq!(names, ["note-0.txt", "note-1.txt", "note-2.txt"]);

    let mut expired = SearchQuery::global(9, "needle");
    expired.cursor = Some(SearchCursor::Snapshot {
        snapshot_id: first_snapshot.unwrap().wrapping_add(1_000),
        position: 1,
    });
    let error = search_via_socket(&socket_path, expired).await.unwrap_err();
    assert!(matches!(
        error,
        SearchError::SearchFailed {
            query_id: 9,
            failure: SearchProviderFailure::SnapshotExpired,
        }
    ));

    drop(writer_db);
    server.abort();
    let _ = server.await;
}

/// 每次提交后都要重数一遍标签：十万个带标签的文件多久。只有优化构建的耗时有意义，所以平时不跑：
/// `cargo test --profile fast -p file-search-daemon --lib counting_the_tags_of -- --ignored --nocapture`。
#[test]
#[ignore = "只在优化构建里量"]
fn counting_the_tags_of_a_hundred_thousand_files() {
    let database = SearchDatabase::in_memory().unwrap();
    database.begin_write_batch().unwrap();
    for index in 0..100_000_u32 {
        let tags = [index % 30, index % 7].map(|each| Tag {
            name: TagName::parse(&format!("组{}/标签{each}", each % 5)).unwrap(),
            color: TagColor::ALL[each as usize % TagColor::ALL.len()],
        });
        let path = format!("/files/{}/{index}.txt", index % 1000);
        insert_tagged(&database, Path::new(&path), tags.to_vec(), "x");
    }
    let started = std::time::Instant::now();
    let known = database.known_tags().unwrap();
    println!("{} 个标签：{:.1?}", known.tags.len(), started.elapsed());
}
