use super::*;
use rusqlite::{params, Connection};
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(unix)]
use std::os::unix::ffi::{OsStrExt, OsStringExt};

use crate::browser_session::BROWSER_SESSION_KEY;

static NEXT_TEST_ID: AtomicU64 = AtomicU64::new(0);

fn test_root() -> PathBuf {
    std::env::temp_dir().join(format!(
        "bennu-state-test-{}-{}-{}",
        std::process::id(),
        crate::database::current_time_ms(),
        NEXT_TEST_ID.fetch_add(1, Ordering::Relaxed)
    ))
}

fn settings(database: &StateDatabase) -> UserSettingsStore {
    database.clone().into()
}

fn sessions(database: &StateDatabase) -> BrowserSessionStore {
    database.clone().into()
}

fn test_store() -> (StateDatabase, PathBuf) {
    let root = test_root();
    let database = StateDatabase::open(root.join("state.sqlite")).unwrap();
    (database, root)
}

/// 旧版本留下的库：任务表、日志、清单表都在，清单里塞了一大堆行；用裸连接写，再用本版本打开。
fn old_database_with_tasks(manifest_rows: usize) -> PathBuf {
    let root = test_root();
    fs::create_dir_all(&root).unwrap();
    let path = root.join("state.sqlite");
    let connection = Connection::open(&path).unwrap();
    connection
        .pragma_update(None, "journal_mode", "WAL")
        .unwrap();
    for schema in [
        crate::user_settings::SCHEMA_SQL,
        crate::browser_session::SCHEMA_SQL,
        crate::transfer_history::SCHEMA_SQL,
        crate::command_outputs::SCHEMA_SQL,
        "CREATE TABLE task_queue (id INTEGER PRIMARY KEY AUTOINCREMENT, payload_json TEXT);
         CREATE TABLE transfer_journal (task_id INTEGER, checkpoint_json TEXT);
         CREATE TABLE transfer_manifest (task_id INTEGER, relative_path_json TEXT, identity_json TEXT);
         CREATE TABLE transfer_replacement_manifest (task_id INTEGER, identity_json TEXT);
         CREATE TABLE transfer_merge_completion (task_id INTEGER, completion_json TEXT);",
    ] {
        connection.execute_batch(schema).unwrap();
    }
    connection
        .execute("INSERT INTO task_queue (payload_json) VALUES ('{}')", [])
        .unwrap();
    let identity = "x".repeat(1_000);
    for index in 0..manifest_rows {
        connection
            .execute(
                "INSERT INTO transfer_manifest VALUES (1, ?1, ?2)",
                params![format!("file-{index}"), identity],
            )
            .unwrap();
    }
    path
}

fn table_names(database: &StateDatabase) -> Vec<String> {
    let connection = database.read();
    let mut statement = connection
        .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name")
        .unwrap();
    let names = statement
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    names
}

/// 打开旧库：任务、日志、清单表连同没做完的任务删掉，空出来的页还给文件系统。
#[test]
fn opening_an_old_database_drops_the_task_tables_and_returns_their_space() {
    let path = old_database_with_tasks(2_000);
    let before = fs::metadata(&path).unwrap().len();

    let database = StateDatabase::open(&path).unwrap();

    let names = table_names(&database);
    for retired in [
        "task_queue",
        "transfer_journal",
        "transfer_manifest",
        "transfer_replacement_manifest",
        "transfer_merge_completion",
    ] {
        assert!(
            !names.iter().any(|name| name == retired),
            "{retired} in {names:?}"
        );
    }
    let connection = database.read();
    let free: i64 = connection
        .pragma_query_value(None, "freelist_count", |row| row.get(0))
        .unwrap();
    let pages: i64 = connection
        .pragma_query_value(None, "page_count", |row| row.get(0))
        .unwrap();
    assert_eq!(free, 0);
    assert!(
        pages * 4096 < before as i64 / 10,
        "{pages} pages, {before} bytes before"
    );
    drop(connection);
    let _ = fs::remove_dir_all(path.parent().unwrap());
}

/// 只读的旧库：打开时的清理做不了就跳过，库照样打得开、读得出。
#[cfg(unix)]
#[test]
fn a_read_only_old_database_still_opens() {
    use std::os::unix::fs::PermissionsExt;

    let path = old_database_with_tasks(1);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();

    let database = StateDatabase::open(&path).unwrap();

    assert!(settings(&database).read_column_widths().unwrap().is_empty());
    // 后来加的表在只读的旧库里建不了：当没记过。
    let window_sizes = crate::WindowSizeStore::from(database.clone());
    assert!(window_sizes.read("settings").unwrap().is_empty());
    let folder_sorts = crate::FolderSortStore::from(database.clone());
    assert!(folder_sorts.read().unwrap().is_empty());
    let _ = fs::remove_dir_all(path.parent().unwrap());
}

/// 旧版本的任务锁文件，打开库时删掉；还被拿着的留下，别的库的不碰。
#[test]
fn opening_the_database_removes_unheld_task_lock_files() {
    let root = test_root();
    fs::create_dir_all(&root).unwrap();
    let file = |name: &str| root.join(name);
    for name in [
        "state.sqlite.task-3.runner.lock",
        "state.sqlite.task-40.runner.lock",
        "state.sqlite.restore-coordinator.lock",
        "state.sqlite.lock",
        "other.sqlite.task-3.runner.lock",
    ] {
        fs::write(file(name), b"").unwrap();
    }
    let held = fs::File::open(file("state.sqlite.task-40.runner.lock")).unwrap();
    rustix::fs::flock(&held, rustix::fs::FlockOperation::LockExclusive).unwrap();

    StateDatabase::open(root.join("state.sqlite")).unwrap();

    assert!(!file("state.sqlite.task-3.runner.lock").exists());
    assert!(!file("state.sqlite.restore-coordinator.lock").exists());
    assert!(!file("state.sqlite.lock").exists());
    assert!(file("state.sqlite.task-40.runner.lock").exists());
    assert!(file("other.sqlite.task-3.runner.lock").exists());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn column_widths_roundtrip_replace_and_clear() {
    let (store, root) = test_store();
    settings(&store)
        .replace_column_widths(HashMap::from([(0, 240.5), (2, 360.0)]), Some(1_920.0))
        .unwrap();

    assert_eq!(
        settings(&store).read_column_widths().unwrap(),
        HashMap::from([(0, 240.5), (2, 360.0)])
    );
    assert_eq!(
        settings(&store)
            .read_column_width_reference_content_width()
            .unwrap(),
        Some(1_920.0)
    );

    settings(&store)
        .replace_column_widths(HashMap::from([(1, 128.0)]), Some(1_280.0))
        .unwrap();

    assert_eq!(
        settings(&store).read_column_widths().unwrap(),
        HashMap::from([(1, 128.0)])
    );
    assert_eq!(
        settings(&store)
            .read_column_width_reference_content_width()
            .unwrap(),
        Some(1_280.0)
    );

    settings(&store)
        .replace_column_widths(HashMap::new(), None)
        .unwrap();

    assert!(settings(&store).read_column_widths().unwrap().is_empty());
    assert_eq!(
        settings(&store)
            .read_column_width_reference_content_width()
            .unwrap(),
        None
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn column_width_reference_roundtrip_without_widths() {
    let (store, root) = test_store();
    settings(&store)
        .replace_column_widths(HashMap::new(), Some(800.0))
        .unwrap();

    assert!(settings(&store).read_column_widths().unwrap().is_empty());
    assert_eq!(
        settings(&store)
            .read_column_width_reference_content_width()
            .unwrap(),
        Some(800.0)
    );
    let _ = fs::remove_dir_all(root);
}

fn stored_browser_session(path: &Path) -> StoredBrowserSession {
    StoredBrowserSession {
        panes: vec![StoredBrowserPane {
            id: 0,
            tabs: vec![StoredBrowserTab {
                id: 0,
                location: StoredBrowserLocation::Directory {
                    path: StoredPath::from_path(path),
                },
                selected: None,
                selected_paths: Vec::new(),
                deepest_open_column_directory: None,
                expanded_directories: Vec::new(),
                view_mode: StoredBrowserViewMode::List,
                back_stack: Vec::new(),
                forward_stack: Vec::new(),
            }],
            active_tab_id: 0,
            column_browser_viewport: StoredColumnBrowserViewport {
                offset_x: 0.0,
                width: 800.0,
            },
            column_viewports: Vec::new(),
            list_viewport: None,
        }],
        layout: StoredBrowserPaneLayout::Single { active: 0 },
    }
}

fn newest_first() -> StoredFolderSort {
    StoredFolderSort {
        place: b"/tmp/final-session".to_vec(),
        field: "modified".to_owned(),
        direction: "descending".to_owned(),
    }
}

#[test]
fn application_shutdown_commits_session_and_preferences_together() {
    let (store, root) = test_store();
    let session = stored_browser_session(Path::new("/tmp/final-session"));
    let sort = newest_first();

    store
        .commit_application_shutdown(StoredApplicationShutdown {
            browser_session: StoredBrowserSessionShutdown::Persist(session.clone()),
            user_preferences: Some(PreferencesChange {
                seen: SettingsDocument::default(),
                current: SettingsDocument {
                    search_history: vec!["report".to_owned()],
                },
            }),
            folder_sorts: vec![FolderSortChange::Remember(sort.clone())],
        })
        .unwrap();

    assert_eq!(
        sessions(&store).read_browser_session().unwrap(),
        Some(session)
    );
    assert_eq!(
        stored_preferences(&store).unwrap().search_history,
        ["report"]
    );
    assert_eq!(FolderSortStore::from(store).read().unwrap(), [sort]);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn application_shutdown_rolls_back_preferences_when_session_write_fails() {
    let (store, root) = test_store();
    let connection = rusqlite::Connection::open(root.join("state.sqlite")).unwrap();
    connection
        .execute_batch(
            "CREATE TRIGGER reject_shutdown_session
             BEFORE INSERT ON browser_session
             BEGIN
                 SELECT RAISE(FAIL, 'injected shutdown session failure');
             END;",
        )
        .unwrap();

    let error = store
        .commit_application_shutdown(StoredApplicationShutdown {
            browser_session: StoredBrowserSessionShutdown::Persist(stored_browser_session(
                Path::new("/tmp/new-session"),
            )),
            user_preferences: Some(PreferencesChange {
                seen: SettingsDocument::default(),
                current: SettingsDocument {
                    search_history: vec!["report".to_owned()],
                },
            }),
            folder_sorts: vec![FolderSortChange::Remember(newest_first())],
        })
        .unwrap_err();

    assert!(matches!(error, StoreError::Sqlite(_)));
    assert!(sessions(&store).read_browser_session().unwrap().is_none());
    assert!(stored_preferences(&store).is_none());
    assert!(FolderSortStore::from(store).read().unwrap().is_empty());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn browser_session_roundtrip_replace_and_clear() {
    let (store, root) = test_store();
    let first = StoredBrowserSession {
        panes: vec![StoredBrowserPane {
            id: 0,
            tabs: vec![StoredBrowserTab {
                id: 0,
                location: StoredBrowserLocation::Directory {
                    path: StoredPath::from_path(Path::new("/home/user")),
                },
                selected: Some(StoredPath::from_path(Path::new("/home/user/file.txt"))),
                selected_paths: vec![StoredPath::from_path(Path::new("/home/user/file.txt"))],
                deepest_open_column_directory: Some(StoredPath::from_path(Path::new(
                    "/home/user/Documents",
                ))),
                expanded_directories: vec![StoredPath::from_path(Path::new("/home/user/Projects"))],
                view_mode: StoredBrowserViewMode::Icons,
                back_stack: vec![StoredPath::from_path(Path::new("/home/user/Downloads"))],
                forward_stack: Vec::new(),
            }],
            active_tab_id: 0,
            column_browser_viewport: StoredColumnBrowserViewport {
                offset_x: 320.0,
                width: 900.0,
            },
            column_viewports: vec![StoredColumnViewport {
                directory: StoredPath::from_path(Path::new("/home/user")),
                offset_y: 2.0,
                height: 400.0,
            }],
            list_viewport: Some(StoredListViewport {
                offset_y: 36.0,
                height: 400.0,
            }),
        }],
        layout: StoredBrowserPaneLayout::Single { active: 0 },
    };

    sessions(&store).replace_browser_session(&first).unwrap();
    assert_eq!(
        sessions(&store).read_browser_session().unwrap(),
        Some(first.clone())
    );

    let second = StoredBrowserSession {
        panes: Vec::new(),
        layout: StoredBrowserPaneLayout::Single { active: 0 },
    };
    sessions(&store).replace_browser_session(&second).unwrap();
    assert_eq!(
        sessions(&store).read_browser_session().unwrap(),
        Some(second)
    );

    sessions(&store).clear_browser_session().unwrap();
    assert_eq!(sessions(&store).read_browser_session().unwrap(), None);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn icon_browser_view_mode_uses_stable_json_value() {
    assert_eq!(
        serde_json::to_string(&StoredBrowserViewMode::Icons).unwrap(),
        "\"icons\""
    );
    assert_eq!(
        serde_json::from_str::<StoredBrowserViewMode>("\"icons\"").unwrap(),
        StoredBrowserViewMode::Icons
    );
}

/// 设置文档的最小替身：存储层只关心"一个 JSON 对象"，具体字段由应用定义。
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
struct SettingsDocument {
    #[serde(default)]
    search_history: Vec<String>,
}

fn stored_preferences(store: &StateDatabase) -> Option<SettingsDocument> {
    settings(store)
        .read_user_preferences(&SettingsDocument::default())
        .unwrap()
        .map(|read| read.preferences)
}

#[test]
fn browser_session_missing_column_browser_viewport_defaults_to_start() {
    let (store, root) = test_store();
    let session = StoredBrowserSession {
        panes: vec![StoredBrowserPane {
            id: 0,
            tabs: vec![StoredBrowserTab {
                id: 0,
                location: StoredBrowserLocation::Directory {
                    path: StoredPath::from_path(Path::new("/home/user")),
                },
                selected: None,
                selected_paths: Vec::new(),
                deepest_open_column_directory: None,
                expanded_directories: Vec::new(),
                view_mode: StoredBrowserViewMode::Columns,
                back_stack: Vec::new(),
                forward_stack: Vec::new(),
            }],
            active_tab_id: 0,
            column_browser_viewport: StoredColumnBrowserViewport {
                offset_x: 480.0,
                width: 900.0,
            },
            column_viewports: Vec::new(),
            list_viewport: None,
        }],
        layout: StoredBrowserPaneLayout::Single { active: 0 },
    };
    let mut payload = serde_json::to_value(&session).unwrap();
    payload["panes"][0]
        .as_object_mut()
        .unwrap()
        .remove("column_browser_viewport");
    let payload_json = serde_json::to_string(&payload).unwrap();
    let connection = Connection::open(store.path()).unwrap();
    connection
        .execute(
            "INSERT INTO browser_session (session_key, payload_json, updated_at_ms)
             VALUES (?1, ?2, ?3)",
            params![BROWSER_SESSION_KEY, payload_json, 1_i64],
        )
        .unwrap();
    drop(connection);

    let restored = sessions(&store).read_browser_session().unwrap().unwrap();

    assert_eq!(
        restored.panes[0].column_browser_viewport,
        StoredColumnBrowserViewport::default()
    );
    let _ = fs::remove_dir_all(root);
}

#[cfg(unix)]
#[test]
fn browser_session_preserves_non_utf8_unix_paths() {
    let (store, root) = test_store();
    let path = PathBuf::from(OsString::from_vec(b"/tmp/session-\xFF".to_vec()));
    let session = StoredBrowserSession {
        panes: vec![StoredBrowserPane {
            id: 0,
            tabs: vec![StoredBrowserTab {
                id: 0,
                location: StoredBrowserLocation::Directory {
                    path: StoredPath::from_path(&path),
                },
                selected: None,
                selected_paths: Vec::new(),
                deepest_open_column_directory: None,
                expanded_directories: Vec::new(),
                view_mode: StoredBrowserViewMode::Columns,
                back_stack: Vec::new(),
                forward_stack: Vec::new(),
            }],
            active_tab_id: 0,
            column_browser_viewport: StoredColumnBrowserViewport::default(),
            column_viewports: Vec::new(),
            list_viewport: None,
        }],
        layout: StoredBrowserPaneLayout::Single { active: 0 },
    };

    sessions(&store).replace_browser_session(&session).unwrap();

    let restored = sessions(&store).read_browser_session().unwrap().unwrap();
    let StoredBrowserLocation::Directory {
        path: restored_path,
    } = &restored.panes[0].tabs[0].location
    else {
        panic!("expected a directory tab");
    };
    let restored_path = restored_path.to_path_buf();
    assert_eq!(
        restored_path.as_os_str().as_bytes(),
        path.as_os_str().as_bytes()
    );
    let _ = fs::remove_dir_all(root);
}
