use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use tempfile::tempdir;

use crate::{SearchIndexConfig, SearchPathPreferences};

use super::tests::{search_path_file_beside, wait_for_global_hit_count};
use super::SearchDaemonCore;

fn content_switched(content_indexing_enabled: bool) -> SearchPathPreferences {
    SearchPathPreferences {
        content_indexing_enabled,
        ..Default::default()
    }
}

fn stored_preview_count(database_path: &Path) -> i64 {
    Connection::open(database_path)
        .unwrap()
        .query_row("SELECT COUNT(*) FROM file_search_snippets", [], |row| {
            row.get(0)
        })
        .unwrap()
}

fn core_for(home: &Path, database_path: &Path) -> SearchDaemonCore {
    SearchDaemonCore::new(
        database_path.to_path_buf(),
        search_path_file_beside(database_path),
        SearchIndexConfig {
            roots: vec![home.to_path_buf()],
            ..SearchIndexConfig::default()
        },
    )
    .unwrap()
}

fn home_with_a_note(directory: &Path) -> PathBuf {
    let home = directory.join("home");
    fs::create_dir(&home).unwrap();
    fs::write(home.join("memo.txt"), "quartzneedle inside").unwrap();
    home
}

#[test]
fn switching_content_off_removes_indexed_text_and_switching_it_on_reads_it_again() {
    let directory = tempdir().unwrap();
    let home = home_with_a_note(directory.path());
    let database_path = directory.path().join("search.sqlite");
    let core = core_for(&home, &database_path);
    core.start_index_maintenance().unwrap();
    wait_for_global_hit_count(&database_path, "quartzneedle", 1);

    core.configure_search_paths(0, content_switched(false))
        .unwrap();
    wait_for_global_hit_count(&database_path, "quartzneedle", 0);
    wait_for_global_hit_count(&database_path, "memo", 1);
    assert_eq!(stored_preview_count(&database_path), 0);

    core.configure_search_paths(1, content_switched(true))
        .unwrap();
    wait_for_global_hit_count(&database_path, "quartzneedle", 1);
    core.shutdown().unwrap();
}

#[test]
fn a_content_switch_saved_while_the_service_was_down_applies_at_the_next_start() {
    let directory = tempdir().unwrap();
    let home = home_with_a_note(directory.path());
    let database_path = directory.path().join("search.sqlite");
    let core = core_for(&home, &database_path);
    core.start_index_maintenance().unwrap();
    wait_for_global_hit_count(&database_path, "quartzneedle", 1);
    core.shutdown().unwrap();
    drop(core);

    crate::search_path_store::SearchPathStore::at(search_path_file_beside(&database_path))
        .replace(&crate::VersionedSearchPathPreferences {
            revision: 1,
            preferences: content_switched(false),
        })
        .unwrap();
    let core = core_for(&home, &database_path);
    core.start_index_maintenance().unwrap();

    wait_for_global_hit_count(&database_path, "quartzneedle", 0);
    wait_for_global_hit_count(&database_path, "memo", 1);
    core.shutdown().unwrap();
}
