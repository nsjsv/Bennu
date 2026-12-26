//! 被索引的文件夹没了、换了、挂上卸下。

use super::*;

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
