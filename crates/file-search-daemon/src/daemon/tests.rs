use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use rusqlite::Connection;
use tempfile::tempdir;

use crate::crawler::IndexMaintenanceProgress;
use crate::model::{
    IndexHealth, IndexPhase, IndexStatus, SearchQuery, SearchRootAvailability, SearchRootStatus,
};
use crate::query_state::QueryState;
use crate::SearchIndexConfig;

use super::lifecycle::UPDATING_REPORT_DELAY;
use super::path_configuration::root_statuses_from_mount_observation_with_identities;
use super::root_mount::MOUNT_OBSERVATIONS;
use super::watch_coverage::WatchCoverageHealth;
use super::*;

/// 测试把搜索路径偏好文件放在数据库旁边,不碰真实的用户配置目录。
pub(super) fn search_path_file_beside(database_path: &Path) -> PathBuf {
    database_path.with_file_name("search-paths.json")
}

fn idle_snapshot() -> DaemonLifecycleSnapshot {
    let (_, visible_files) = tokio::sync::watch::channel(41);
    DaemonLifecycleSnapshot::starting(visible_files, None, SearchPathConfigurationPhase::Ready)
}

fn incomplete(message: &str) -> IndexCompleteness {
    IndexCompleteness::Incomplete {
        message: message.to_owned(),
    }
}

#[test]
fn semantic_sidecar_failure_keeps_the_last_effective_configuration() {
    let directory = tempdir().unwrap();
    let home = directory.path().join("home");
    fs::create_dir(&home).unwrap();
    let database_path = directory.path().join("search.sqlite");
    let database = SearchDatabase::open(&database_path).unwrap();
    let effective = VersionedSearchPathPreferences {
        revision: 3,
        preferences: SearchPathPreferences::default(),
    };
    database
        .initialize_search_path_configuration(&effective)
        .unwrap();
    let path_store = SearchPathStore::at(directory.path().join("search-paths.json"));
    path_store
        .replace(&VersionedSearchPathPreferences {
            revision: 4,
            preferences: SearchPathPreferences {
                custom_roots: vec![PathBuf::from("relative")],
                exclusions: Vec::new(),
                ..Default::default()
            },
        })
        .unwrap();
    let base_config = SearchIndexConfig {
        roots: vec![home.clone()],
        ..SearchIndexConfig::default()
    };

    let (runtime, phase) =
        initialize_path_configuration(&database, &base_config, Some(&home), Some(&path_store))
            .unwrap();

    assert_eq!(runtime.desired.revision, 4);
    assert_eq!(runtime.effective, effective);
    assert!(matches!(phase, SearchPathConfigurationPhase::Failed { .. }));
    assert_eq!(
        runtime.policy.unwrap().preferences(),
        &effective.preferences
    );
}

#[test]
fn startup_repairs_an_older_sidecar_from_the_newer_effective_snapshot() {
    let directory = tempdir().unwrap();
    let home = directory.path().join("home");
    fs::create_dir(&home).unwrap();
    let database_path = directory.path().join("search.sqlite");
    let database = SearchDatabase::open(&database_path).unwrap();
    let effective = VersionedSearchPathPreferences {
        revision: 5,
        preferences: SearchPathPreferences {
            custom_roots: Vec::new(),
            exclusions: vec![home.join("private")],
            ..Default::default()
        },
    };
    database
        .initialize_search_path_configuration(&effective)
        .unwrap();
    let store = SearchPathStore::at(database_path.with_file_name("search-paths.json"));
    store
        .replace(&VersionedSearchPathPreferences {
            revision: 4,
            preferences: SearchPathPreferences::default(),
        })
        .unwrap();

    let (runtime, _) = initialize_path_configuration(
        &database,
        &SearchIndexConfig::default(),
        Some(&home),
        Some(&store),
    )
    .unwrap();

    assert_eq!(runtime.desired, effective);
    assert_eq!(runtime.effective, effective);
    assert_eq!(store.load().unwrap(), Some(effective));
}

#[test]
fn retry_repairs_a_damaged_sidecar_without_advancing_the_revision() {
    let directory = tempdir().unwrap();
    let home = directory.path().join("home");
    fs::create_dir(&home).unwrap();
    let database_path = directory.path().join("search.sqlite");
    let database = SearchDatabase::open(&database_path).unwrap();
    let effective = VersionedSearchPathPreferences {
        revision: 3,
        preferences: SearchPathPreferences::default(),
    };
    database
        .initialize_search_path_configuration(&effective)
        .unwrap();
    drop(database);
    let sidecar = database_path.with_file_name("search-paths.json");
    fs::write(&sidecar, b"not-json").unwrap();
    let core = SearchDaemonCore::new(
        database_path.clone(),
        search_path_file_beside(&database_path),
        SearchIndexConfig {
            roots: vec![home],
            ..SearchIndexConfig::default()
        },
    )
    .unwrap();

    let applied = core
        .configure_search_paths(3, SearchPathPreferences::default())
        .unwrap();

    assert_eq!(applied.revision, 3);
    assert_eq!(
        SearchPathStore::at(sidecar).load().unwrap(),
        Some(effective)
    );
    core.shutdown().unwrap();
}

#[test]
fn failed_transition_retries_the_same_desired_revision() {
    let directory = tempdir().unwrap();
    let home = directory.path().join("home");
    let archive = directory.path().join("archive");
    fs::create_dir(&home).unwrap();
    fs::create_dir(&archive).unwrap();
    let database_path = directory.path().join("search.sqlite");
    let core = SearchDaemonCore::new(
        database_path.clone(),
        search_path_file_beside(&database_path),
        SearchIndexConfig {
            roots: vec![home],
            ..SearchIndexConfig::default()
        },
    )
    .unwrap();
    let preferences = SearchPathPreferences {
        custom_roots: vec![archive],
        exclusions: Vec::new(),
        ..Default::default()
    };
    let schema_connection = Connection::open(&database_path).unwrap();
    schema_connection
        .execute_batch("ALTER TABLE files RENAME TO files_unavailable")
        .unwrap();

    assert!(core.configure_search_paths(0, preferences.clone()).is_err());
    assert_eq!(core.current_path_preferences().revision, 1);
    assert!(matches!(
        core.current_status().path_configuration.phase,
        SearchPathConfigurationPhase::Failed { .. }
    ));

    schema_connection
        .execute_batch("ALTER TABLE files_unavailable RENAME TO files")
        .unwrap();
    let applied = core.configure_search_paths(1, preferences).unwrap();

    assert_eq!(applied.revision, 1);
    assert_eq!(
        core.current_status().path_configuration.effective_revision,
        1
    );
    core.shutdown().unwrap();
}

#[test]
fn maintenance_keeps_running_after_a_failed_configuration_change() {
    let directory = tempdir().unwrap();
    let home = directory.path().join("home");
    fs::create_dir(&home).unwrap();
    fs::write(home.join("before-change-note.txt"), "before").unwrap();
    let database_path = directory.path().join("search.sqlite");
    let core = SearchDaemonCore::new(
        database_path.clone(),
        search_path_file_beside(&database_path),
        SearchIndexConfig {
            roots: vec![home.clone()],
            ..SearchIndexConfig::default()
        },
    )
    .unwrap();
    core.start_index_maintenance().unwrap();
    wait_for_global_hit_count(&database_path, "before-change-note", 1);

    // 只让路径配置的写入失败；表结构不动，重启后的全量检查和监听照常打开数据库。
    Connection::open(&database_path)
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER reject_path_configuration_insert
                 BEFORE INSERT ON search_path_configuration
                 BEGIN SELECT RAISE(ABORT, 'injected path configuration failure'); END;
             CREATE TRIGGER reject_path_configuration_update
                 BEFORE UPDATE ON search_path_configuration
                 BEGIN SELECT RAISE(ABORT, 'injected path configuration failure'); END;",
        )
        .unwrap();
    assert!(core
        .configure_search_paths(
            0,
            SearchPathPreferences {
                custom_roots: Vec::new(),
                exclusions: vec![home.join("private")],
                ..Default::default()
            },
        )
        .is_err());
    assert!(matches!(
        core.current_status().path_configuration.phase,
        SearchPathConfigurationPhase::Failed { .. }
    ));

    fs::write(home.join("after-failure-note.txt"), "after").unwrap();
    wait_for_global_hit_count(&database_path, "after-failure-note", 1);
    core.shutdown().unwrap();
}

#[test]
fn restarting_maintenance_clears_a_previous_watch_failure() {
    let directory = tempdir().unwrap();
    let home = directory.path().join("home");
    let later = directory.path().join("later");
    fs::create_dir(&home).unwrap();
    let database_path = directory.path().join("search.sqlite");
    let core = SearchDaemonCore::new(
        database_path.clone(),
        search_path_file_beside(&database_path),
        SearchIndexConfig {
            roots: vec![home],
            ..SearchIndexConfig::default()
        },
    )
    .unwrap();
    core.configure_search_paths(
        0,
        SearchPathPreferences {
            custom_roots: vec![later.clone()],
            exclusions: Vec::new(),
            ..Default::default()
        },
    )
    .unwrap();
    core.start_index_maintenance().unwrap();
    core.state
        .lifecycle_snapshot
        .lock()
        .unwrap()
        .record_maintenance_failure("watch backend unavailable".to_owned());

    fs::create_dir(&later).unwrap();
    let recovered = |status: &IndexStatus| {
        matches!(
            status.path_configuration.roots[0].availability,
            SearchRootAvailability::Available
        ) && status.health == IndexHealth::Healthy
    };
    wait_for_status(&core, "the root is back without the old failure", recovered);
    core.shutdown().unwrap();
}

/// 查状态是纯读，测试反复读不会推动任何事；变化只能由监视线程带来。
fn wait_for_status(
    core: &SearchDaemonCore,
    expectation: &str,
    matches_expectation: impl Fn(&IndexStatus) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let status = core.current_status();
        if matches_expectation(&status) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "status never showed that {expectation}: {status:?}"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn status_queries_and_path_reads_are_pure_reads() {
    let directory = tempdir().unwrap();
    let home = directory.path().join("home");
    let archive = directory.path().join("archive");
    fs::create_dir(&home).unwrap();
    fs::create_dir(&archive).unwrap();
    let database_path = directory.path().join("search.sqlite");
    let core = SearchDaemonCore::new(
        database_path.clone(),
        search_path_file_beside(&database_path),
        SearchIndexConfig {
            roots: vec![home],
            ..SearchIndexConfig::default()
        },
    )
    .unwrap();
    core.configure_search_paths(
        0,
        SearchPathPreferences {
            custom_roots: vec![archive],
            exclusions: Vec::new(),
            ..Default::default()
        },
    )
    .unwrap();
    core.start_index_maintenance().unwrap();

    let observations_before = MOUNT_OBSERVATIONS.with(std::cell::Cell::get);
    for _ in 0..3 {
        core.current_status();
        core.open_query_reader().unwrap();
        core.current_path_preferences();
    }
    assert_eq!(
        MOUNT_OBSERVATIONS.with(std::cell::Cell::get),
        observations_before
    );

    // 改状态的操作正占着操作锁时，读不用等它。
    let core = &core;
    thread::scope(|scope| {
        let operation = core.state.operation_serialization.lock().unwrap();
        let (finished, reads_finished) = std::sync::mpsc::channel();
        scope.spawn(move || {
            core.current_status();
            core.open_query_reader().unwrap();
            core.current_path_preferences();
            finished.send(()).unwrap();
        });
        let reads = reads_finished.recv_timeout(Duration::from_secs(5));
        drop(operation);
        assert!(reads.is_ok(), "reads waited for the operation lock");
    });
    core.shutdown().unwrap();
}

#[cfg(unix)]
#[test]
fn symlink_root_is_reported_unavailable_at_the_status_boundary() {
    use std::os::unix::fs::symlink;

    let directory = tempdir().unwrap();
    let target = directory.path().join("target");
    let root = directory.path().join("root-link");
    fs::create_dir(&target).unwrap();
    symlink(&target, &root).unwrap();

    let statuses = root_statuses_from_mount_observation_with_identities(
        std::slice::from_ref(&root),
        &[],
        &Ok(Vec::new()),
        &[],
    );

    assert!(matches!(
        statuses.as_slice(),
        [SearchRootStatus {
            availability: SearchRootAvailability::Unavailable { .. },
            ..
        }]
    ));
}

#[test]
fn a_missing_root_is_indexed_once_created_without_anyone_polling_status() {
    let directory = tempdir().unwrap();
    let home = directory.path().join("home");
    let missing = directory.path().join("later").join("deeper");
    fs::create_dir(&home).unwrap();
    let database_path = directory.path().join("search.sqlite");
    let core = SearchDaemonCore::new(
        database_path.clone(),
        search_path_file_beside(&database_path),
        SearchIndexConfig {
            roots: vec![home],
            ..SearchIndexConfig::default()
        },
    )
    .unwrap();

    core.configure_search_paths(
        0,
        SearchPathPreferences {
            custom_roots: vec![missing.clone()],
            exclusions: Vec::new(),
            ..Default::default()
        },
    )
    .unwrap();
    core.start_index_maintenance().unwrap();
    assert!(matches!(
        core.current_status().path_configuration.roots[0].availability,
        SearchRootAvailability::Unavailable { .. }
    ));

    // 先建中间一层再建位置本身：监视要从最近的上级一路跟下来。
    fs::create_dir(missing.parent().unwrap()).unwrap();
    thread::sleep(Duration::from_millis(100));
    fs::create_dir(&missing).unwrap();
    fs::write(missing.join("later-root-note.txt"), "later").unwrap();
    wait_for_global_hit_count(&database_path, "later-root-note", 1);
    assert!(matches!(
        core.current_status().path_configuration.roots[0].availability,
        SearchRootAvailability::Available
    ));

    core.shutdown().unwrap();
}

#[test]
fn a_deleted_root_turns_unavailable_and_comes_back_when_recreated() {
    let directory = tempdir().unwrap();
    let home = directory.path().join("home");
    let archive = directory.path().join("archive");
    fs::create_dir(&home).unwrap();
    fs::create_dir(&archive).unwrap();
    fs::write(archive.join("first-archive-note.txt"), "first").unwrap();
    let database_path = directory.path().join("search.sqlite");
    let core = SearchDaemonCore::new(
        database_path.clone(),
        search_path_file_beside(&database_path),
        SearchIndexConfig {
            roots: vec![home],
            ..SearchIndexConfig::default()
        },
    )
    .unwrap();
    core.configure_search_paths(
        0,
        SearchPathPreferences {
            custom_roots: vec![archive.clone()],
            exclusions: Vec::new(),
            ..Default::default()
        },
    )
    .unwrap();
    core.start_index_maintenance().unwrap();
    wait_for_global_hit_count(&database_path, "first-archive-note", 1);

    fs::remove_dir_all(&archive).unwrap();
    wait_for_status(&core, "the deleted root is unavailable", |status| {
        matches!(
            status.path_configuration.roots[0].availability,
            SearchRootAvailability::Unavailable { .. }
        )
    });
    wait_for_global_hit_count(&database_path, "first-archive-note", 0);

    fs::create_dir(&archive).unwrap();
    fs::write(archive.join("second-archive-note.txt"), "second").unwrap();
    wait_for_global_hit_count(&database_path, "second-archive-note", 1);
    wait_for_status(&core, "the recreated root is available", |status| {
        matches!(
            status.path_configuration.roots[0].availability,
            SearchRootAvailability::Available
        )
    });
    core.shutdown().unwrap();
}

/// 配置里留着一个没了的位置：每次挂载、卸载别的盘都不该把维护停掉重来（那要把别的位置从头核对一遍）。
#[test]
fn a_root_that_stays_missing_is_not_a_change_every_time_the_mount_table_moves() {
    let directory = tempdir().unwrap();
    let home = directory.path().join("home");
    fs::create_dir(&home).unwrap();
    let database_path = directory.path().join("search.sqlite");
    let core = SearchDaemonCore::new(
        database_path.clone(),
        search_path_file_beside(&database_path),
        SearchIndexConfig {
            roots: vec![home],
            ..SearchIndexConfig::default()
        },
    )
    .unwrap();
    core.configure_search_paths(
        0,
        SearchPathPreferences {
            custom_roots: vec![directory.path().join("gone")],
            ..Default::default()
        },
    )
    .unwrap();
    let observer = Connection::open(&database_path).unwrap();
    let commits = || {
        observer
            .query_row("PRAGMA data_version", [], |row| row.get::<_, i64>(0))
            .unwrap()
    };

    let before = commits();
    core.state
        .reconcile_root_availability(super::root_monitor::RootChange::MountTable)
        .unwrap();

    assert_eq!(commits(), before);
    core.shutdown().unwrap();
}

#[test]
fn an_empty_root_replacement_hides_but_keeps_the_previous_index() {
    let directory = tempdir().unwrap();
    let home = directory.path().join("home");
    let root = directory.path().join("archive");
    let saved = directory.path().join("archive-saved");
    let empty = directory.path().join("archive-empty");
    fs::create_dir(&home).unwrap();
    fs::create_dir(&root).unwrap();
    fs::write(root.join("first-archive-note.txt"), "old-archive-content").unwrap();
    let database_path = directory.path().join("search.sqlite");
    let core = SearchDaemonCore::new(
        database_path.clone(),
        search_path_file_beside(&database_path),
        SearchIndexConfig {
            roots: vec![home],
            ..SearchIndexConfig::default()
        },
    )
    .unwrap();
    core.configure_search_paths(
        0,
        SearchPathPreferences {
            custom_roots: vec![root.clone()],
            exclusions: Vec::new(),
            ..Default::default()
        },
    )
    .unwrap();
    core.state.start_requested_maintenance().unwrap();
    wait_for_global_hit_count(&database_path, "first-archive-note", 1);

    fs::create_dir(&empty).unwrap();
    fs::rename(&root, &saved).unwrap();
    fs::rename(&empty, &root).unwrap();
    core.state
        .reconcile_root_availability(RootChange::RootEntries)
        .unwrap();
    wait_for_status(
        &core,
        "the replacement root is temporarily unavailable",
        |status| {
            matches!(
                status.path_configuration.roots[0].availability,
                SearchRootAvailability::Unavailable { .. }
            )
        },
    );
    wait_for_global_hit_count(&database_path, "first-archive-note", 0);
    assert_eq!(
        stored_path_count(&database_path, &root.join("first-archive-note.txt")),
        1
    );

    fs::rename(
        saved.join("first-archive-note.txt"),
        saved.join("changed-archive-note.txt"),
    )
    .unwrap();
    fs::rename(&root, &empty).unwrap();
    fs::rename(&saved, &root).unwrap();
    core.state
        .reconcile_root_availability(RootChange::RootEntries)
        .unwrap();
    wait_for_global_hit_count(&database_path, "first-archive-note", 0);
    wait_for_global_hit_count(&database_path, "changed-archive-note", 1);
    core.shutdown().unwrap();
}

#[test]
fn mount_observation_failure_reports_all_roots_unavailable() {
    let directory = tempdir().unwrap();
    let root = directory.path().join("root");
    fs::create_dir(&root).unwrap();

    let statuses = root_statuses_from_mount_observation_with_identities(
        std::slice::from_ref(&root),
        &[],
        &Err(SearchError::InvalidConfiguration(
            "mountinfo unreadable".to_owned(),
        )),
        &[],
    );

    assert!(matches!(
        statuses.as_slice(),
        [SearchRootStatus {
            availability: SearchRootAvailability::Unavailable { message },
            ..
        }] if message.contains("could not be verified")
    ));
}

#[test]
fn mount_replacement_hides_retains_recrawls_and_explicit_removal_purges() {
    if std::env::var_os("FILE_MANAGER_RUN_MOUNT_TESTS").as_deref()
        != Some(std::ffi::OsStr::new("1"))
    {
        return;
    }

    let directory = tempdir().unwrap();
    let home = directory.path().join("home");
    let mount_root = directory.path().join("mounted");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir(&mount_root).unwrap();
    run_mount_command(&[
        "-t",
        "tmpfs",
        "-o",
        "size=4m,nosuid,nodev,noexec",
        "tmpfs",
        mount_root.to_str().unwrap(),
    ]);
    fs::write(mount_root.join("first-volume-note.txt"), "first").unwrap();

    let database_path = directory.path().join("search.sqlite");
    let core = SearchDaemonCore::new(
        database_path.clone(),
        search_path_file_beside(&database_path),
        SearchIndexConfig {
            roots: vec![home],
            ..SearchIndexConfig::default()
        },
    )
    .unwrap();
    core.configure_search_paths(
        0,
        SearchPathPreferences {
            custom_roots: vec![mount_root.clone()],
            exclusions: Vec::new(),
            ..Default::default()
        },
    )
    .unwrap();
    core.start_index_maintenance().unwrap();
    wait_for_global_hit_count(&database_path, "first-volume-note", 1);

    run_unmount_command(&mount_root);
    fs::write(
        mount_root.join("underlying-decoy.txt"),
        "must stay outside index",
    )
    .unwrap();
    wait_for_status(&core, "the unmounted root changed filesystem", |status| {
        matches!(
            status.path_configuration.roots[0].availability,
            SearchRootAvailability::MountChanged { .. }
        )
    });
    wait_for_global_hit_count(&database_path, "first-volume-note", 0);
    wait_for_global_hit_count(&database_path, "underlying-decoy", 0);
    assert_eq!(
        stored_path_count(&database_path, &mount_root.join("first-volume-note.txt")),
        1
    );

    run_mount_command(&[
        "-t",
        "tmpfs",
        "-o",
        "size=4m,nosuid,nodev,noexec",
        "tmpfs",
        mount_root.to_str().unwrap(),
    ]);
    fs::write(
        mount_root.join("replacement-volume-note.txt"),
        "replacement",
    )
    .unwrap();
    wait_for_global_hit_count(&database_path, "replacement-volume-note", 1);
    wait_for_global_hit_count(&database_path, "first-volume-note", 0);
    assert_eq!(
        stored_path_count(&database_path, &mount_root.join("first-volume-note.txt")),
        0
    );

    core.configure_search_paths(1, SearchPathPreferences::default())
        .unwrap();
    wait_for_global_hit_count(&database_path, "replacement-volume-note", 0);
    assert_eq!(
        stored_path_count(
            &database_path,
            &mount_root.join("replacement-volume-note.txt")
        ),
        0
    );
    core.shutdown().unwrap();
    run_unmount_command(&mount_root);
}

fn run_mount_command(arguments: &[&str]) {
    let output = Command::new("mount").args(arguments).output().unwrap();
    assert!(
        output.status.success(),
        "mount failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn run_unmount_command(path: &Path) {
    let output = Command::new("umount").arg(path).output().unwrap();
    assert!(
        output.status.success(),
        "unmount failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn stored_path_count(database_path: &Path, path: &Path) -> i64 {
    Connection::open(database_path)
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM files WHERE path = ?1",
            [crate::path_encoding::storage_bytes(path)],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn removing_an_exclusion_explicitly_recrawls_the_newly_included_frontier() {
    let directory = tempdir().unwrap();
    let home = directory.path().join("home");
    let private = home.join("private");
    let note = private.join("frontier-note.txt");
    fs::create_dir_all(&private).unwrap();
    fs::write(&note, "needle").unwrap();
    let database_path = directory.path().join("search.sqlite");
    let core = SearchDaemonCore::new(
        database_path.clone(),
        search_path_file_beside(&database_path),
        SearchIndexConfig {
            roots: vec![home.clone()],
            ..SearchIndexConfig::default()
        },
    )
    .unwrap();
    core.start_index_maintenance().unwrap();
    wait_for_global_hit_count(&database_path, "frontier-note", 1);

    core.configure_search_paths(
        0,
        SearchPathPreferences {
            custom_roots: Vec::new(),
            exclusions: vec![private.clone()],
            ..Default::default()
        },
    )
    .unwrap();
    wait_for_global_hit_count(&database_path, "frontier-note", 0);

    core.configure_search_paths(1, SearchPathPreferences::default())
        .unwrap();
    wait_for_global_hit_count(&database_path, "frontier-note", 1);
    core.shutdown().unwrap();
}

pub(super) fn wait_for_global_hit_count(database_path: &Path, terms: &str, expected: usize) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let database = SearchDatabase::open_read_only(database_path).unwrap();
        let mut query = SearchQuery::global(1, terms);
        query.limit = 10;
        let actual = database
            .search(&query, &QueryState::default())
            .unwrap()
            .hits
            .len();
        if actual == expected {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "search hit count did not converge: expected {expected}, got {actual}"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn public_status_reports_only_lasting_work_and_the_latest_committed_count() {
    let (visible_files_sender, visible_files) = tokio::sync::watch::channel(41);
    let mut snapshot =
        DaemonLifecycleSnapshot::starting(visible_files, None, SearchPathConfigurationPhase::Ready);
    let started_at = Instant::now();
    snapshot.begin_work(started_at);
    snapshot.apply_progress(IndexMaintenanceProgress {
        examined_entries: 128,
        current_directory: PathBuf::from("/tmp/root/docs"),
    });
    // 不到一秒就做完的工作不报：改一个文件不让设置页闪一下。
    assert_eq!(
        snapshot.to_index_status(started_at).phase,
        IndexPhase::Starting
    );

    let lasting = started_at + UPDATING_REPORT_DELAY;
    assert_eq!(
        snapshot.to_index_status(lasting).phase,
        IndexPhase::Updating {
            examined_entries: 128,
            current_directory: PathBuf::from("/tmp/root/docs"),
        }
    );
    // 工作还没结束，写库线程已经提交了一批；看过的条目也只增不减地往上报。
    visible_files_sender.send_replace(57);
    snapshot.apply_progress(IndexMaintenanceProgress {
        examined_entries: 256,
        current_directory: PathBuf::from("/tmp/root/docs"),
    });
    let updating = snapshot.to_index_status(lasting);
    assert_eq!(
        updating.phase,
        IndexPhase::Updating {
            examined_entries: 256,
            current_directory: PathBuf::from("/tmp/root/docs"),
        }
    );
    assert_eq!(updating.visible_indexed_files, 57);

    snapshot.finish_work(IndexCompleteness::Complete);
    assert_eq!(
        snapshot.to_index_status(lasting).phase,
        IndexPhase::Complete
    );
    snapshot.finish_work(incomplete("database unavailable"));
    let failed = snapshot.to_index_status(lasting);
    assert_eq!(
        failed.phase,
        IndexPhase::Failed {
            message: "database unavailable".to_owned(),
        }
    );
    assert_eq!(failed.visible_indexed_files, 57);
}

#[test]
fn an_incomplete_index_stays_failed_through_later_successful_work() {
    let mut snapshot = idle_snapshot();
    snapshot.publish_path_configuration(
        1,
        &VersionedSearchPathPreferences {
            revision: 1,
            preferences: SearchPathPreferences::default(),
        },
    );
    snapshot.begin_applying_path_configuration();

    snapshot.begin_work(Instant::now());
    snapshot.finish_work(incomplete("disk unavailable"));
    let failed = IndexPhase::Failed {
        message: "disk unavailable".to_owned(),
    };
    assert_eq!(snapshot.to_index_status(Instant::now()).phase, failed);
    // 全量检查失败不是搜索位置应用失败：保持"正在应用"，等重查。
    assert_eq!(
        snapshot.path_configuration_phase(),
        &SearchPathConfigurationPhase::Applying
    );

    // 队列推导出的完整度仍是不完整时，一次成功的小更新改不了它。
    snapshot.begin_work(Instant::now());
    snapshot.finish_work(incomplete("disk unavailable"));
    assert_eq!(snapshot.to_index_status(Instant::now()).phase, failed);
    assert_eq!(
        snapshot.path_configuration_phase(),
        &SearchPathConfigurationPhase::Applying
    );

    snapshot.begin_work(Instant::now());
    snapshot.finish_work(IndexCompleteness::Complete);
    assert_eq!(
        snapshot.to_index_status(Instant::now()).phase,
        IndexPhase::Complete
    );
    assert_eq!(
        snapshot.path_configuration_phase(),
        &SearchPathConfigurationPhase::Ready
    );
}

#[test]
fn cancelled_work_leaves_the_last_known_completeness() {
    let mut snapshot = idle_snapshot();
    snapshot.finish_work(incomplete("disk unavailable"));
    snapshot.begin_work(Instant::now());
    snapshot.end_cancelled_work();

    assert_eq!(
        snapshot.to_index_status(Instant::now()).phase,
        IndexPhase::Failed {
            message: "disk unavailable".to_owned(),
        }
    );
}

#[test]
fn watch_degradation_does_not_replace_active_phase() {
    let mut snapshot = idle_snapshot();
    let started_at = Instant::now();
    snapshot.begin_work(started_at);
    snapshot.apply_progress(IndexMaintenanceProgress {
        examined_entries: 7,
        current_directory: PathBuf::from("/tmp/root/docs"),
    });
    snapshot.update_watch_coverage(WatchCoverageHealth::Incomplete {
        gap_count: 1,
        message: "one watch unavailable".to_owned(),
    });

    assert_eq!(
        snapshot.to_index_status(started_at + UPDATING_REPORT_DELAY),
        IndexStatus {
            phase: IndexPhase::Updating {
                examined_entries: 7,
                current_directory: PathBuf::from("/tmp/root/docs"),
            },
            visible_indexed_files: 41,
            health: IndexHealth::Degraded {
                message: "one watch unavailable".to_owned(),
            },
            capabilities: Vec::new(),
            path_configuration: Default::default(),
        }
    );
}

#[test]
fn hybrid_watch_budget_patrol_is_a_healthy_maintenance_mode() {
    let mut snapshot = idle_snapshot();
    snapshot.finish_work(IndexCompleteness::Complete);
    snapshot.update_watch_coverage(WatchCoverageHealth::HybridPatrol { root_count: 1 });

    assert_eq!(
        snapshot.to_index_status(Instant::now()).health,
        IndexHealth::Healthy
    );
}

#[test]
fn ordinary_paths_arriving_during_startup_stay_local() {
    let root = PathBuf::from("/root");
    let changed = root.join("changed.txt");
    let now = Instant::now();
    let mut pending = PendingDaemonWork::new(vec![root]);
    pending.absorb_request(DaemonWorkRequest::StartupCheck, now);
    pending.absorb_request(
        DaemonWorkRequest::ChangedPaths {
            changed_paths: vec![changed.clone()],
        },
        now,
    );

    assert_eq!(
        pending.take_next_work(now),
        Some(DaemonWorkRequest::StartupCheck)
    );
    assert_eq!(
        pending.take_next_work(now),
        Some(DaemonWorkRequest::ChangedPaths {
            changed_paths: vec![changed],
        })
    );
    assert!(pending.dirty_roots.is_empty());
}

#[test]
fn pending_path_overflow_marks_one_root_dirty_after_the_quiet_window() {
    let first_root = PathBuf::from("/first");
    let second_root = PathBuf::from("/second");
    let now = Instant::now();
    let mut pending = PendingDaemonWork::new(vec![first_root.clone(), second_root]);
    pending.changed_watch_paths = BoundedPathSet::new(1, usize::MAX);
    pending.absorb_request(
        DaemonWorkRequest::ChangedPaths {
            changed_paths: vec![first_root.join("one"), first_root.join("two")],
        },
        now,
    );

    assert!(pending.take_next_work(now).is_none());
    assert_eq!(
        pending.take_next_work(now + DIRTY_ROOT_QUIET_WINDOW),
        Some(DaemonWorkRequest::DirtyRootRecovery {
            roots: vec![first_root],
        })
    );
}

#[test]
fn repeated_overflow_while_recovering_keeps_one_follow_up() {
    let root = PathBuf::from("/root");
    let now = Instant::now();
    let mut pending = PendingDaemonWork::new(vec![root.clone()]);
    pending.request_dirty_roots(vec![root.clone()], now);
    assert!(matches!(
        pending.take_next_work(now + DIRTY_ROOT_QUIET_WINDOW),
        Some(DaemonWorkRequest::DirtyRootRecovery { .. })
    ));

    pending.request_dirty_roots(vec![root.clone()], now + DIRTY_ROOT_QUIET_WINDOW);
    let first_finished_at = now + DIRTY_ROOT_QUIET_WINDOW;
    pending.finish_dirty_root_recovery(
        std::slice::from_ref(&root),
        &WorkOutcome::Succeeded {
            next_content_refresh: None,
        },
        first_finished_at,
    );

    assert!(pending
        .take_next_work(first_finished_at + DIRTY_ROOT_RETRY_BASE - Duration::from_millis(1))
        .is_none());
    assert_eq!(
        pending.take_next_work(first_finished_at + DIRTY_ROOT_RETRY_BASE),
        Some(DaemonWorkRequest::DirtyRootRecovery { roots: vec![root] })
    );
}

#[test]
fn new_overflow_does_not_shorten_an_existing_recovery_backoff() {
    let root = PathBuf::from("/root");
    let now = Instant::now();
    let mut pending = PendingDaemonWork::new(vec![root.clone()]);
    pending.request_dirty_roots(vec![root.clone()], now);
    let first_started_at = now + DIRTY_ROOT_QUIET_WINDOW;
    assert!(matches!(
        pending.take_next_work(first_started_at),
        Some(DaemonWorkRequest::DirtyRootRecovery { .. })
    ));
    pending.request_dirty_roots(vec![root.clone()], first_started_at);
    pending.finish_dirty_root_recovery(
        std::slice::from_ref(&root),
        &WorkOutcome::Succeeded {
            next_content_refresh: None,
        },
        first_started_at,
    );

    pending.request_dirty_roots(
        vec![root.clone()],
        first_started_at + Duration::from_secs(1),
    );

    assert!(pending
        .take_next_work(first_started_at + DIRTY_ROOT_QUIET_WINDOW)
        .is_none());
    assert!(matches!(
        pending.take_next_work(first_started_at + DIRTY_ROOT_RETRY_BASE),
        Some(DaemonWorkRequest::DirtyRootRecovery { roots }) if roots == vec![root]
    ));
}

#[test]
fn failed_dirty_recovery_uses_capped_backoff() {
    assert_eq!(dirty_root_retry_delay(1), Duration::from_secs(30));
    assert_eq!(dirty_root_retry_delay(2), Duration::from_secs(60));
    assert_eq!(dirty_root_retry_delay(6), Duration::from_secs(16 * 60));
    assert_eq!(dirty_root_retry_delay(7), Duration::from_secs(30 * 60));
    assert_eq!(dirty_root_retry_delay(100), DIRTY_ROOT_RETRY_MAX);
    assert_eq!(DIRTY_ROOT_RETRY_MAX, Duration::from_secs(30 * 60));
}

#[test]
fn healthy_idle_queue_has_no_periodic_work_even_after_twenty_four_hours() {
    let now = Instant::now();
    let mut pending = PendingDaemonWork::new(vec![PathBuf::from("/root")]);

    assert!(pending
        .take_next_work(now + Duration::from_secs(24 * 60 * 60))
        .is_none());
    assert!(pending.next_deadline().is_none());
}

#[test]
fn watch_budget_patrol_queue_allows_only_one_pending_or_running_batch() {
    let root = PathBuf::from("/root");
    let first = root.join("first");
    let second = root.join("second");
    let queue = DaemonWorkQueue::new(vec![root]);

    assert!(queue
        .try_enqueue_watch_budget_patrol(std::slice::from_ref(&first))
        .unwrap());
    assert!(!queue
        .try_enqueue_watch_budget_patrol(std::slice::from_ref(&second))
        .unwrap());
    assert_eq!(
        queue.wait_for_next_work(),
        DaemonWorkRequest::WatchBudgetPatrol {
            directories: vec![first]
        }
    );
    assert!(!queue
        .try_enqueue_watch_budget_patrol(std::slice::from_ref(&second))
        .unwrap());

    queue.finish_work(&WorkOutcome::Succeeded {
        next_content_refresh: None,
    });

    assert!(!queue
        .try_enqueue_watch_budget_patrol(std::slice::from_ref(&second))
        .unwrap());
}

#[test]
fn concurrent_core_shutdown_joins_worker_once() {
    let directory = tempdir().unwrap();
    let database_path = directory.path().join("search.sqlite");
    let core = Arc::new(
        SearchDaemonCore::new(
            database_path.clone(),
            search_path_file_beside(&database_path),
            SearchIndexConfig {
                roots: Vec::new(),
                ..SearchIndexConfig::default()
            },
        )
        .unwrap(),
    );

    let first = {
        let core = Arc::clone(&core);
        std::thread::spawn(move || core.shutdown())
    };
    let second = {
        let core = Arc::clone(&core);
        std::thread::spawn(move || core.shutdown())
    };

    first.join().unwrap().unwrap();
    second.join().unwrap().unwrap();
}

#[test]
fn daemon_rejects_configuration_outside_the_service_budget_before_opening_database() {
    let directory = tempdir().unwrap();
    let database_path = directory.path().join("search.sqlite");
    let invalid = SearchIndexConfig {
        roots: vec![PathBuf::from("/tmp"); crate::config::MAX_CONFIGURED_ROOTS + 1],
        ..SearchIndexConfig::default()
    };

    assert!(SearchDaemonCore::new(
        database_path.clone(),
        search_path_file_beside(&database_path),
        invalid
    )
    .is_err());
    assert!(!database_path.exists());
}

#[test]
fn corruption_recovery_stays_degraded_until_the_rebuild_cycle_finishes() {
    let directory = tempdir().unwrap();
    let database_path = directory.path().join("search.sqlite");
    fs::write(&database_path, b"not a sqlite database").unwrap();
    let core = SearchDaemonCore::new(
        database_path.clone(),
        search_path_file_beside(&database_path),
        SearchIndexConfig {
            roots: Vec::new(),
            ..SearchIndexConfig::default()
        },
    )
    .unwrap();

    assert!(matches!(
        core.current_status().health,
        IndexHealth::Degraded { ref message }
            if message.contains("SQLITE_NOTADB") && message.contains("quarantine")
    ));
    // 重建没完成（还有位置失败待重查）时，损坏提示不能消失。
    core.state
        .lifecycle_snapshot
        .lock()
        .unwrap()
        .finish_work(incomplete("rebuild failed"));
    assert!(matches!(
        core.current_status().health,
        IndexHealth::Degraded { .. }
    ));
    core.state
        .lifecycle_snapshot
        .lock()
        .unwrap()
        .finish_work(IndexCompleteness::Complete);
    assert_eq!(core.current_status().health, IndexHealth::Healthy);
    core.shutdown().unwrap();
}

/// 每次启动都执行 FTS optimize 会整库重写倒排索引（GB 级 IO 与内存峰值）；
/// 碎片由 FTS5 automerge 在写入时增量收敛，启动维护不得再做全量合并。
#[test]
fn startup_maintenance_leaves_full_text_compaction_to_automerge() {
    let directory = tempdir().unwrap();
    let database_path = directory.path().join("search.sqlite");
    drop(SearchDatabase::open(&database_path).unwrap());
    let connection = Connection::open(&database_path).unwrap();
    connection
        .execute(
            "INSERT INTO file_search_fts(file_search_fts, rank) VALUES('automerge', 0)",
            [],
        )
        .unwrap();
    for index in 0..4 {
        connection
            .execute(
                "INSERT INTO file_search_fts(rowid, name, content)
                 VALUES(?1, ?2, 'needle')",
                rusqlite::params![index + 1, format!("file-{index}")],
            )
            .unwrap();
    }
    let segment_count = || {
        connection
            .query_row(
                "SELECT COUNT(DISTINCT segid) FROM file_search_fts_idx",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap()
    };
    assert!(segment_count() > 1);

    let core = SearchDaemonCore::new(
        database_path.clone(),
        search_path_file_beside(&database_path),
        SearchIndexConfig {
            roots: Vec::new(),
            ..SearchIndexConfig::default()
        },
    )
    .unwrap();
    assert!(segment_count() > 1);

    core.start_index_maintenance().unwrap();
    let completion_deadline = Instant::now() + Duration::from_secs(5);
    while !matches!(core.current_status().phase, IndexPhase::Complete) {
        assert!(
            Instant::now() < completion_deadline,
            "startup maintenance did not finish"
        );
        std::thread::sleep(Duration::from_millis(10));
    }

    // 维护结束后仍保持多段：启动路径未触发 FTS optimize 整库合并。
    assert!(segment_count() > 1);
    core.shutdown().unwrap();
}
