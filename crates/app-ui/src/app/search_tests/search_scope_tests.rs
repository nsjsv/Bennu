use file_search::{SearchFileKind, SearchScope};
use tempfile::tempdir;

use super::*;
use crate::model::SearchDirectoryScope;

#[test]
fn all_indexed_locations_uses_global_query_without_directory_fallback() {
    let roots = tempdir().unwrap();
    let current_folder = roots.path().join("current");
    let home = roots.path().join("home");
    std::fs::create_dir(&current_folder).unwrap();
    std::fs::create_dir(&home).unwrap();
    let mut browser = browser_for_search_tests(current_folder);
    browser.home_dir = home;

    stabilize_search_input(&mut browser, "report");
    let stale_request = pending_indexed_request(&browser);
    drop(browser.select_search_directory_scope(SearchDirectoryScope::AllIndexedLocations));
    let global_request = pending_indexed_request(&browser);
    let workspace = browser.active_search().unwrap();
    assert!(global_request.run.generation > stale_request.run.generation);
    assert_eq!(
        workspace.root.selected_scope(),
        SearchDirectoryScope::AllIndexedLocations
    );
    assert!(matches!(
        workspace.run.active_query.as_ref().unwrap().scope,
        SearchScope::Global
    ));

    drop(browser.accept_search_results(
        global_request,
        IndexedSearchOutcome::ProviderUnavailable("index unavailable".to_owned()),
    ));
    let workspace = browser.active_search().unwrap();
    assert!(workspace.window.failure.is_some());
}

#[test]
fn opening_search_from_home_exposes_home_and_global_scopes() {
    let home = tempdir().unwrap().keep();
    let mut browser = browser_for_search_tests(home.clone());
    browser.home_dir = home.clone();

    stabilize_search_input(&mut browser, "report");
    let generation = browser.active_search().unwrap().run.generation;
    drop(browser.select_search_directory_scope(SearchDirectoryScope::CurrentFolder));

    let workspace = browser.active_search().unwrap();
    assert_eq!(workspace.root.selected_scope(), SearchDirectoryScope::Home);
    assert_eq!(
        workspace.root.available_scopes(),
        [
            SearchDirectoryScope::Home,
            SearchDirectoryScope::AllIndexedLocations,
        ]
    );
    assert_eq!(workspace.run.generation, generation);
    assert!(matches!(
        workspace.run.active_query.as_ref().unwrap().scope,
        SearchScope::Directory(ref root) if root == &home
    ));
}

/// 服务好好的、只是起点不在索引里：和服务不可用一样当场遍历，但不显示失败。
#[test]
fn folder_outside_the_index_is_scanned_instead_of_showing_no_results() {
    let mut browser = browser_for_search_tests(PathBuf::from("/mnt/disk"));
    stabilize_search_input(&mut browser, "report");
    let request = pending_indexed_request(&browser);

    drop(browser.accept_search_results(request, IndexedSearchOutcome::ScopeNotIndexed));
    assert!(browser.active_search().unwrap().window.failure.is_none());
    start_default_directory_fallback(&mut browser, request.run, "This folder is not indexed");
    drop(browser.accept_directory_search_batch(
        request.run,
        found(vec![search_hit(
            PathBuf::from("/mnt/disk/report.txt"),
            SearchFileKind::File,
        )]),
    ));

    let workspace = browser.active_search().unwrap();
    assert_eq!(
        workspace.run.provider,
        Some(SearchProvider::DirectoryFallback)
    );
    assert!(workspace.window.failure.is_none());
    assert_eq!(browser.tab().entries.len(), 1);
}
