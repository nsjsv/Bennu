//! 结果从哪来：索引一页一页读，没有索引时自己扫文件夹，两边的结果不混。

use std::path::PathBuf;

use file_search::SearchFileKind;
use tempfile::tempdir;

use crate::app::FileBrowser;
use crate::model::search::{SearchProvider, SearchRunId, SEARCH_RESULT_WINDOW};
use crate::model::{
    DirectoryFallbackOutcome, IndexedSearchOutcome, SearchResultCompletion,
    SEARCH_RESULT_TOTAL_LIMIT,
};
use crate::search_filter_labels::search_notices;

use super::{
    browser_for_search_tests, found, indexed_batch, pending_indexed_request, scroll_search_list_to,
    search_hit, stabilize_search_input, submit_search,
};

pub(super) fn start_default_directory_fallback(
    browser: &mut FileBrowser,
    run: SearchRunId,
    unavailable_message: &str,
) {
    drop(browser.start_verified_directory_fallback(
        run,
        unavailable_message.to_owned(),
        Ok(file_search::SearchPathPreferences::default()),
    ));
}

#[test]
fn indexed_window_truth_comes_from_provider_completion() {
    let mut browser = browser_for_search_tests(PathBuf::from("/workspace"));
    stabilize_search_input(&mut browser, "report");
    let request = pending_indexed_request(&browser);
    let generation = request.run.generation;
    let hits = (0..SEARCH_RESULT_WINDOW)
        .map(|index| {
            search_hit(
                PathBuf::from(format!("/workspace/result-{index}.txt")),
                SearchFileKind::File,
            )
        })
        .collect();
    drop(browser.accept_search_results(
        request,
        IndexedSearchOutcome::Batch(indexed_batch(generation, hits, true)),
    ));

    assert_eq!(
        browser.active_search().unwrap().window.completion,
        Some(SearchResultCompletion::Complete)
    );
}

#[test]
fn approaching_loaded_end_requests_and_appends_one_indexed_page() {
    let mut browser = browser_for_search_tests(PathBuf::from("/workspace"));
    stabilize_search_input(&mut browser, "report");
    let first_request = pending_indexed_request(&browser);
    let generation = first_request.run.generation;
    let first_hits = (0..SEARCH_RESULT_WINDOW)
        .map(|index| {
            search_hit(
                PathBuf::from(format!("/workspace/result-{index}.txt")),
                SearchFileKind::File,
            )
        })
        .collect();
    drop(browser.accept_search_results(
        first_request,
        IndexedSearchOutcome::Batch(indexed_batch(generation, first_hits, false)),
    ));

    let near_end = crate::list_view::LIST_ROW_HEIGHT * 96.0;
    scroll_search_list_to(&mut browser, near_end);
    let next_request = pending_indexed_request(&browser);
    assert_eq!(
        next_request.cursor,
        Some(file_search::SearchCursor::Offset {
            offset: SEARCH_RESULT_WINDOW,
        })
    );
    scroll_search_list_to(&mut browser, near_end);
    assert_eq!(pending_indexed_request(&browser), next_request);

    let second_hits = (SEARCH_RESULT_WINDOW..SEARCH_RESULT_WINDOW * 2)
        .map(|index| {
            search_hit(
                PathBuf::from(format!("/workspace/result-{index}.txt")),
                SearchFileKind::File,
            )
        })
        .collect();
    drop(browser.accept_search_results(
        next_request,
        IndexedSearchOutcome::Batch(indexed_batch(generation, second_hits, true)),
    ));

    let workspace = browser.active_search().unwrap();
    assert_eq!(browser.tab().entries.len(), SEARCH_RESULT_WINDOW * 2);
    assert_eq!(
        workspace.window.completion,
        Some(SearchResultCompletion::Complete)
    );
    assert!(workspace.run.pending_indexed_request.is_none());
}

#[test]
fn unavailable_before_first_batch_switches_to_directory_fallback() {
    let mut browser = browser_for_search_tests(PathBuf::from("/workspace"));
    stabilize_search_input(&mut browser, "report");
    let request = pending_indexed_request(&browser);

    drop(browser.accept_search_results(
        request,
        IndexedSearchOutcome::ProviderUnavailable("index is starting".to_owned()),
    ));
    start_default_directory_fallback(&mut browser, request.run, "index is starting");

    let workspace = browser.active_search().unwrap();
    assert_eq!(
        workspace.run.provider,
        Some(SearchProvider::DirectoryFallback)
    );
    assert!(workspace.window.is_loading);
    assert!(workspace.window.failure.is_none());
}

/// 没有搜索服务也没有 socket：回退经正式读取函数直接读配置目录里服务同一份文件。
#[tokio::test]
async fn directory_fallback_starts_without_the_search_service() {
    let config_directory = tempdir().unwrap();
    let preferences =
        crate::commands::read_directory_fallback_preferences(config_directory.path().to_path_buf())
            .await;
    let mut browser = browser_for_search_tests(PathBuf::from("/workspace"));
    stabilize_search_input(&mut browser, "report");
    let request = pending_indexed_request(&browser);
    drop(browser.accept_search_results(
        request,
        IndexedSearchOutcome::TransportUnavailable("search service is not running".to_owned()),
    ));

    drop(browser.start_verified_directory_fallback(
        request.run,
        "search service is not running".to_owned(),
        preferences,
    ));

    let workspace = browser.active_search().unwrap();
    assert_eq!(
        workspace.run.provider,
        Some(SearchProvider::DirectoryFallback)
    );
    assert!(workspace.window.failure.is_none());
}

/// 跳过规则读不懂时不回退：不能扫进用户排除的目录。
#[tokio::test]
async fn unreadable_search_exclusions_stop_the_directory_fallback() {
    let config_directory = tempdir().unwrap();
    let sidecar = file_search::search_path_file_in(config_directory.path());
    std::fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
    std::fs::write(&sidecar, b"{").unwrap();
    let preferences =
        crate::commands::read_directory_fallback_preferences(config_directory.path().to_path_buf())
            .await;
    let mut browser = browser_for_search_tests(PathBuf::from("/workspace"));
    stabilize_search_input(&mut browser, "report");
    let request = pending_indexed_request(&browser);
    drop(browser.accept_search_results(
        request,
        IndexedSearchOutcome::TransportUnavailable("search service is not running".to_owned()),
    ));

    drop(browser.start_verified_directory_fallback(
        request.run,
        "search service is not running".to_owned(),
        preferences,
    ));

    let workspace = browser.active_search().unwrap();
    assert!(workspace
        .window
        .failure
        .as_deref()
        .is_some_and(|failure| failure.contains("could not read search exclusions")));
}

#[test]
fn unavailable_after_indexed_batch_does_not_mix_providers() {
    let mut browser = browser_for_search_tests(PathBuf::from("/workspace"));
    stabilize_search_input(&mut browser, "report");
    drop(submit_search(&mut browser));
    let request = browser
        .active_search()
        .unwrap()
        .run
        .pending_indexed_request
        .expect("new indexed request");
    let generation = request.run.generation;
    drop(browser.accept_search_results(
        request,
        IndexedSearchOutcome::Batch(indexed_batch(
            generation,
            vec![search_hit(
                PathBuf::from("/workspace/report.txt"),
                SearchFileKind::File,
            )],
            false,
        )),
    ));
    scroll_search_list_to(&mut browser, f32::MAX);
    let next_request = browser
        .active_search()
        .unwrap()
        .run
        .pending_indexed_request
        .expect("next indexed request");
    drop(browser.accept_search_results(
        next_request,
        IndexedSearchOutcome::TransportUnavailable("socket closed".to_owned()),
    ));

    let workspace = browser.active_search().unwrap();
    assert_eq!(workspace.run.provider, Some(SearchProvider::Indexed));
    assert_eq!(browser.tab().entries.len(), 1);
    assert_eq!(workspace.window.failure.as_deref(), Some("socket closed"));
}

#[test]
fn fallback_completion_and_overflow_have_distinct_truthful_states() {
    let mut browser = browser_for_search_tests(PathBuf::from("/workspace"));
    stabilize_search_input(&mut browser, "partial");
    let request = pending_indexed_request(&browser);
    let run = request.run;
    drop(browser.accept_search_results(
        request,
        IndexedSearchOutcome::ProviderUnavailable("not ready".to_owned()),
    ));
    start_default_directory_fallback(&mut browser, run, "not ready");
    drop(browser.accept_directory_search_batch(
        run,
        found(vec![search_hit(
            PathBuf::from("/workspace/partial.txt"),
            SearchFileKind::File,
        )]),
    ));
    drop(browser.accept_directory_search_finished(run, DirectoryFallbackOutcome::Completed));
    assert_eq!(
        browser.active_search().unwrap().window.completion,
        Some(SearchResultCompletion::Complete)
    );

    stabilize_search_input(&mut browser, "overflow");
    let request = pending_indexed_request(&browser);
    let run = request.run;
    drop(browser.accept_search_results(
        request,
        IndexedSearchOutcome::ProviderUnavailable("not ready".to_owned()),
    ));
    start_default_directory_fallback(&mut browser, run, "not ready");
    let hits = (0..=SEARCH_RESULT_WINDOW)
        .map(|index| {
            search_hit(
                PathBuf::from(format!("/workspace/result-{index}.txt")),
                SearchFileKind::File,
            )
        })
        .collect();
    drop(browser.accept_directory_search_batch(run, found(hits)));
    assert_eq!(browser.tab().entries.len(), SEARCH_RESULT_WINDOW + 1);
}

/// 当场找的够多了就停：先找到的留着，不被后找到的挤掉，也不再白找。
#[tokio::test]
async fn a_scan_stops_at_the_total_limit_and_keeps_what_it_found_first() {
    let folder = tempdir().unwrap();
    for index in 0..SEARCH_RESULT_TOTAL_LIMIT + 3 {
        std::fs::File::create(folder.path().join(format!("report {index}"))).unwrap();
    }
    let mut browser = browser_for_search_tests(folder.path().to_path_buf());
    stabilize_search_input(&mut browser, "report");
    let request = pending_indexed_request(&browser);
    drop(browser.accept_search_results(request, IndexedSearchOutcome::ScopeNotIndexed));
    let scan = browser.start_verified_directory_fallback(
        request.run,
        "not indexed".to_owned(),
        Ok(file_search::SearchPathPreferences::default()),
    );
    crate::app::task_driving_tests::drive(&mut browser, scan).await;

    let search = browser.active_search().unwrap();
    assert_eq!(browser.tab().entries.len(), SEARCH_RESULT_TOTAL_LIMIT);
    assert_eq!(search.detail_count(), SEARCH_RESULT_TOTAL_LIMIT);
    assert_eq!(
        search.window.completion,
        Some(SearchResultCompletion::LimitReached)
    );
    assert_eq!(search_notices(search, SEARCH_RESULT_TOTAL_LIMIT).len(), 2);
}
