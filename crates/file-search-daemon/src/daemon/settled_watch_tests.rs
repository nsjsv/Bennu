use std::fs;
use std::thread;
use std::time::{Duration, Instant};

use rusqlite::Connection;
use tempfile::tempdir;

use crate::SearchIndexConfig;

use super::tests::{search_path_file_beside, wait_for_global_hit_count};
use super::SearchDaemonCore;

/// 别的连接每提交一次，这个值就变一次。
fn data_version(connection: &Connection) -> i64 {
    connection
        .query_row("PRAGMA data_version", [], |row| row.get(0))
        .unwrap()
}

#[test]
fn files_created_and_deleted_before_settling_never_reach_the_index() {
    let directory = tempdir().unwrap();
    let home = directory.path().join("home");
    let temporary = home.join("temp");
    fs::create_dir_all(&temporary).unwrap();
    fs::write(home.join("startup-note.txt"), "startup").unwrap();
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
    wait_for_global_hit_count(&database_path, "startup-note", 1);
    thread::sleep(Duration::from_millis(500));
    let observer = Connection::open(&database_path).unwrap();
    let before = data_version(&observer);

    // 写完、关掉，留一秒再删：一个聊天程序解密临时文件就是这样。只合并一小段时间的事件时，
    // 文件在这一秒里已经安静下来，会被收录再删掉。
    for index in 0..3 {
        let path = temporary.join(format!("Xhc61SZJZ{index}"));
        fs::write(&path, vec![b'x'; 64 * 1024]).unwrap();
        thread::sleep(Duration::from_secs(1));
        fs::remove_file(&path).unwrap();
    }
    thread::sleep(Duration::from_secs(3));
    assert_eq!(
        data_version(&observer),
        before,
        "short-lived files must not cause a single index commit"
    );

    fs::write(home.join("settled-note.txt"), "settled").unwrap();
    wait_for_global_hit_count(&database_path, "settled-note", 1);
    core.shutdown().unwrap();
}

/// 客户端说刚改了标签：不等监听的静默（2 秒），已知标签马上换；同一个文件紧接着再改也不退避。
#[test]
fn paths_a_client_changed_skip_settling_and_backoff() {
    let directory = tempdir().unwrap();
    let home = directory.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let file = home.join("tagged-note.txt");
    fs::write(&file, "note").unwrap();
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
    wait_for_global_hit_count(&database_path, "tagged-note", 1);
    let known_tags = core.known_tags();

    for name in ["工作", "发票"] {
        xattr::set(&file, file_core::TAGS_ATTRIBUTE, name.as_bytes()).unwrap();
        let started = Instant::now();
        core.observe_changed_paths(vec![file.clone()]);
        while known_tags
            .borrow()
            .tags
            .iter()
            .map(|tag| tag.name.as_str())
            .ne([name])
        {
            assert!(
                started.elapsed() < Duration::from_millis(1500),
                "{name} waited like a watched change"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }
    core.shutdown().unwrap();
}

/// 运行中一次建好一串目录，只有最上层有事件。最深那层后来新写的文件也要能搜到：它的监听由接入
/// 线程在交出最上层时连同已有子目录一起补上，不靠每次目录变化后从快照重读全部目录。
#[test]
fn a_directory_tree_created_at_once_is_watched_all_the_way_down() {
    let directory = tempdir().unwrap();
    let home = directory.path().join("home");
    fs::create_dir_all(&home).unwrap();
    fs::write(home.join("startup-note.txt"), "startup").unwrap();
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
    wait_for_global_hit_count(&database_path, "startup-note", 1);

    let deep = home.join("project/src/module");
    fs::create_dir_all(&deep).unwrap();
    fs::write(deep.join("first-file.txt"), "first").unwrap();
    wait_for_global_hit_count(&database_path, "first-file", 1);

    fs::write(deep.join("second-file.txt"), "second").unwrap();
    wait_for_global_hit_count(&database_path, "second-file", 1);
    core.shutdown().unwrap();
}

/// 监听到的变化交给维护时按所在文件夹记数；客户端自己报的改动不算（那是用户在 Bennu 里做的）。
#[test]
fn busiest_directories_count_watched_changes_by_folder() {
    let directory = tempdir().unwrap();
    let home = directory.path().join("home");
    let busy = home.join("build");
    let quiet = home.join("notes");
    fs::create_dir_all(&busy).unwrap();
    fs::create_dir_all(&quiet).unwrap();
    fs::write(home.join("startup-note.txt"), "startup").unwrap();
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
    wait_for_global_hit_count(&database_path, "startup-note", 1);
    // 新库里爬虫刚发现的文件夹稍后才按快照补上监听；之前的变化由补监听的核对收进来，不算监听到的变化。
    thread::sleep(Duration::from_millis(500));

    for index in 0..4 {
        fs::write(busy.join(format!("object-{index}.o")), "o").unwrap();
    }
    fs::write(quiet.join("todo.txt"), "todo").unwrap();
    core.observe_changed_paths(vec![quiet.join("tagged.txt")]);

    let deadline = Instant::now() + Duration::from_secs(10);
    let busiest = loop {
        let busiest = core.busiest_directories();
        let counted: u64 = busiest.directories.iter().map(|entry| entry.changes).sum();
        if counted >= 5 || Instant::now() >= deadline {
            break busiest;
        }
        thread::sleep(Duration::from_millis(100));
    };
    let counts = busiest
        .directories
        .iter()
        .map(|entry| (entry.path.clone(), entry.changes))
        .collect::<Vec<_>>();
    assert_eq!(counts, [(busy, 4), (quiet, 1)]);
    core.shutdown().unwrap();
}
