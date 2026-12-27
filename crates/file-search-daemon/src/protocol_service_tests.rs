//! 搜索以外的请求：标签、报来的变化、最忙的文件夹、不在索引里的文件夹。

use crate::protocol::MAX_ACTIVE_CLIENTS;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use file_search::{report_changed_paths_via_socket, search_via_socket, version_via_socket};

use crate::database::SearchDatabase;
use crate::error::SearchError;
use crate::model::{
    IndexedQueryAvailability, SearchProviderFailure, SearchQuery, SearchScope, SearchServicePhase,
    SearchServiceStatus,
};

use super::super::{serve_bound_search_socket, BoundSearchSocket, SearchSocketService};
use super::{complete_index_status, missing_recently_used_file, UnavailableSearchService};

/// 只索引 /indexed 的服务；记下有没有去开库。
struct ScopedSearchService {
    opened_reader: Mutex<bool>,
}

impl SearchSocketService for ScopedSearchService {
    fn status(&self) -> SearchServiceStatus {
        SearchServiceStatus {
            phase: SearchServicePhase::Ready,
            query_availability: IndexedQueryAvailability::Available,
            index_status: Some(complete_index_status(0)),
        }
    }

    fn indexes_directory(&self, directory: &std::path::Path) -> bool {
        directory.starts_with("/indexed")
    }

    fn open_query_reader(&self) -> Result<SearchDatabase, SearchProviderFailure> {
        *self.opened_reader.lock().unwrap() = true;
        SearchDatabase::in_memory().map_err(|error| SearchProviderFailure::Fatal {
            message: error.to_string(),
        })
    }
}

#[tokio::test]
async fn directory_outside_the_index_is_answered_as_not_indexed_without_reading_the_index() {
    let temp_dir = tempfile::tempdir().unwrap();
    let socket_path = temp_dir.path().join("search.sock");
    let service = Arc::new(ScopedSearchService {
        opened_reader: Mutex::new(false),
    });
    let server = tokio::spawn(serve_bound_search_socket(
        BoundSearchSocket::bind(socket_path.clone()).unwrap(),
        Arc::clone(&service) as Arc<dyn SearchSocketService>,
        missing_recently_used_file(),
        || async { Ok(()) },
    ));
    let mut outside = SearchQuery::global(31, "needle");
    outside.scope = SearchScope::Directory("/mnt/disk".into());

    let error = search_via_socket(&socket_path, outside).await.unwrap_err();

    assert!(matches!(
        error,
        SearchError::SearchFailed {
            query_id: 31,
            failure: SearchProviderFailure::ScopeNotIndexed
        }
    ));
    assert!(!*service.opened_reader.lock().unwrap());
    let mut inside = SearchQuery::global(32, "needle");
    inside.scope = SearchScope::Directory("/indexed/work".into());
    search_via_socket(&socket_path, inside).await.unwrap();
    assert!(*service.opened_reader.lock().unwrap());
    server.abort();
    let _ = server.await;
}

struct TaggedSearchService {
    known_tags: tokio::sync::watch::Receiver<file_search::KnownTags>,
}

impl SearchSocketService for TaggedSearchService {
    fn status(&self) -> SearchServiceStatus {
        UnavailableSearchService.status()
    }

    fn open_query_reader(&self) -> Result<SearchDatabase, SearchProviderFailure> {
        UnavailableSearchService.open_query_reader()
    }

    fn known_tags(&self) -> Option<tokio::sync::watch::Receiver<file_search::KnownTags>> {
        Some(self.known_tags.clone())
    }
}

#[derive(Default)]
struct ChangedPathRecorder {
    paths: Mutex<Vec<std::path::PathBuf>>,
}

impl SearchSocketService for ChangedPathRecorder {
    fn status(&self) -> SearchServiceStatus {
        UnavailableSearchService.status()
    }

    fn open_query_reader(&self) -> Result<SearchDatabase, SearchProviderFailure> {
        UnavailableSearchService.open_query_reader()
    }

    fn observe_changed_paths(&self, paths: Vec<std::path::PathBuf>) {
        self.paths.lock().unwrap().extend(paths);
    }
}

/// 客户端说改了哪些路径：多到要分好几帧也一条不少、按顺序交给服务，不用等回复。
#[tokio::test]
async fn changed_paths_from_a_client_reach_the_service_across_frames() {
    let temporary_directory = tempfile::tempdir().unwrap();
    let socket_path = temporary_directory.path().join("search.sock");
    let bound_socket = BoundSearchSocket::bind(socket_path.clone()).unwrap();
    let recorder = Arc::new(ChangedPathRecorder::default());
    let server = tokio::spawn(serve_bound_search_socket(
        bound_socket,
        Arc::clone(&recorder) as Arc<dyn SearchSocketService>,
        missing_recently_used_file(),
        || async { Ok(()) },
    ));
    let paths = (0..64)
        .map(|index| std::path::PathBuf::from(format!("/home/me/{index}/{}", "长".repeat(1000))))
        .collect::<Vec<_>>();

    report_changed_paths_via_socket(&socket_path, paths.clone())
        .await
        .unwrap();

    tokio::time::timeout(Duration::from_secs(5), async {
        while recorder.paths.lock().unwrap().len() < paths.len() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("every frame arrives");
    assert_eq!(*recorder.paths.lock().unwrap(), paths);
    server.abort();
    let _ = server.await;
}

/// 订阅连接先收到一份，集合变了再收到一份；订阅一直开着也不占查询的名额。
#[tokio::test]
async fn tag_watchers_get_updates_without_taking_query_slots() {
    let temporary_directory = tempfile::tempdir().unwrap();
    let socket_path = temporary_directory.path().join("search.sock");
    let bound_socket = BoundSearchSocket::bind(socket_path.clone()).unwrap();
    let tag = |name: &str| file_core::Tag {
        name: file_core::TagName::parse(name).unwrap(),
        color: file_core::TagColor::Gray,
    };
    let known = |names: &[&str]| file_search::KnownTags {
        tags: names.iter().map(|name| tag(name)).collect(),
        ..Default::default()
    };
    let (publisher, known_tags) = tokio::sync::watch::channel(known(&["工作"]));
    let server = tokio::spawn(serve_bound_search_socket(
        bound_socket,
        Arc::new(TaggedSearchService { known_tags }),
        missing_recently_used_file(),
        || async { Ok(()) },
    ));

    let mut watchers = Vec::new();
    for _ in 0..MAX_ACTIVE_CLIENTS + 1 {
        let mut watcher = file_search::KnownTagsWatch::connect(&socket_path)
            .await
            .unwrap();
        assert_eq!(watcher.next().await.unwrap(), known(&["工作"]));
        watchers.push(watcher);
    }
    assert!(
        tokio::time::timeout(Duration::from_secs(1), version_via_socket(&socket_path))
            .await
            .expect("a query client still gets a slot")
            .is_ok()
    );

    publisher.send_replace(known(&["发票", "工作"]));
    for watcher in &mut watchers {
        assert_eq!(watcher.next().await.unwrap(), known(&["发票", "工作"]));
    }

    server.abort();
    let _ = server.await;
}

struct BusyFolderService;

fn non_utf8_busy_folder() -> std::path::PathBuf {
    use std::os::unix::ffi::OsStringExt;
    std::ffi::OsString::from_vec(b"/home/me/\xffcache".to_vec()).into()
}

impl SearchSocketService for BusyFolderService {
    fn status(&self) -> SearchServiceStatus {
        UnavailableSearchService.status()
    }

    fn open_query_reader(&self) -> Result<SearchDatabase, SearchProviderFailure> {
        UnavailableSearchService.open_query_reader()
    }

    fn busiest_directories(&self) -> file_search::BusiestDirectories {
        file_search::BusiestDirectories {
            since_unix_seconds: 1_765_000_000,
            directories: vec![file_search::BusyDirectory {
                path: non_utf8_busy_folder(),
                changes: 42,
            }],
        }
    }
}

/// 变化最多的文件夹原样到客户端，不是 UTF-8 的路径也不丢字节。
#[tokio::test]
async fn busiest_directories_reach_the_client_with_raw_paths() {
    let temporary_directory = tempfile::tempdir().unwrap();
    let socket_path = temporary_directory.path().join("search.sock");
    let bound_socket = BoundSearchSocket::bind(socket_path.clone()).unwrap();
    let server = tokio::spawn(serve_bound_search_socket(
        bound_socket,
        Arc::new(BusyFolderService),
        missing_recently_used_file(),
        || async { Ok(()) },
    ));

    let busiest = file_search::busiest_directories_via_socket(&socket_path)
        .await
        .unwrap();

    assert_eq!(busiest, BusyFolderService.busiest_directories());
    assert_eq!(busiest.directories[0].path, non_utf8_busy_folder());
    server.abort();
    let _ = server.await;
}
