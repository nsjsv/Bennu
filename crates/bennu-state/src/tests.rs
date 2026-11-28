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
        current_time_ms(),
        NEXT_TEST_ID.fetch_add(1, Ordering::Relaxed)
    ))
}

fn settings(store: &TaskQueueStore) -> UserSettingsStore {
    store.database().clone().into()
}

fn sessions(store: &TaskQueueStore) -> BrowserSessionStore {
    store.database().clone().into()
}

fn test_store() -> (TaskQueueStore, PathBuf) {
    let root = test_root();
    let store = TaskQueueStore::new(root.join("state.sqlite")).unwrap();
    (store, root)
}

fn recoverable_copy_row(store: &TaskQueueStore) -> u64 {
    let claimed = store
        .insert_claimed_recoverable_transfer_task(&stored_recoverable_copy())
        .unwrap();
    claimed.task_id
}

#[test]
fn recoverable_task_rows_read_update_and_delete() {
    let (store, root) = test_store();
    let id = recoverable_copy_row(&store);
    let task = store.read_task(id).unwrap().unwrap();
    assert_eq!(task.operation, stored_recoverable_copy());
    assert_eq!(task.status, StoredTaskStatus::Pending);
    assert_eq!(task.progress, StoredProgress::pending());

    store
        .update_task_state(
            id,
            StoredTaskStatus::RecoveryPending,
            StoredProgress::with_fraction(0.5),
            Some("boom"),
        )
        .unwrap();
    let updated = store.read_task(id).unwrap().unwrap();
    assert_eq!(updated.status, StoredTaskStatus::RecoveryPending);
    assert_eq!(updated.progress, StoredProgress::with_fraction(0.5));
    assert_eq!(updated.error.as_deref(), Some("boom"));

    let kept = recoverable_copy_row(&store);
    let third = recoverable_copy_row(&store);
    store.delete_tasks(&[id, third]).unwrap();
    assert_eq!(store.read_task_ids().unwrap(), [kept]);
    assert!(store
        .read_transfer_recovery(id)
        .unwrap()
        .journal_entries
        .is_empty());

    assert!(store.delete_tasks(&[kept, u64::MAX]).is_err());
    assert_eq!(store.read_task_ids().unwrap(), [kept]);
    let _ = fs::remove_dir_all(root);
}

/// 旧版本写下的库：建表、写行都用裸连接，再用本版本打开。
fn old_database(rows: &[(&str, &str)]) -> PathBuf {
    let root = test_root();
    fs::create_dir_all(&root).unwrap();
    let path = root.join("state.sqlite");
    let connection = Connection::open(&path).unwrap();
    connection
        .pragma_update(None, "journal_mode", "WAL")
        .unwrap();
    for schema in [
        crate::task_queue::SCHEMA_SQL,
        crate::recoverable_transfer::SCHEMA_SQL,
        crate::user_settings::SCHEMA_SQL,
        crate::browser_session::SCHEMA_SQL,
        crate::transfer_history::SCHEMA_SQL,
        crate::command_outputs::SCHEMA_SQL,
    ] {
        connection.execute_batch(schema).unwrap();
    }
    for (kind, status) in rows {
        connection
            .execute(
                "INSERT INTO task_queue (
                    operation_kind, payload_json, status, created_at_ms, updated_at_ms
                 ) VALUES (?1, ?2, ?3, 0, 0)",
                params![
                    kind,
                    serde_json::to_string(&stored_recoverable_copy()).unwrap(),
                    status
                ],
            )
            .unwrap();
    }
    path
}

/// 打开旧库时只留以后还要接着做的复制、移动；终态行和别的任务的行连同日志一起删掉。
#[test]
fn opening_an_old_database_keeps_only_unfinished_copies_and_moves() {
    let path = old_database(&[
        ("copy", "completed"),
        ("move", "failed"),
        ("copy", "canceled"),
        ("rename", "pending"),
        ("trash", "completed"),
        ("copy", "running"),
        ("move", "recovery_pending"),
    ]);
    let connection = Connection::open(&path).unwrap();
    connection
        .execute(
            "INSERT INTO transfer_manifest (task_id, transfer_index, relative_path_json, identity_json)
             VALUES (1, 0, '\"a\"', '{}')",
            [],
        )
        .unwrap();
    drop(connection);

    let store = TaskQueueStore::new(&path).unwrap();

    assert_eq!(store.read_task_ids().unwrap(), [6, 7]);
    let manifest_rows: i64 = store
        .database()
        .read()
        .query_row("SELECT COUNT(*) FROM transfer_manifest", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(manifest_rows, 0);
    let _ = fs::remove_dir_all(path.parent().unwrap());
}

/// 只读的旧库：打开时的清理做不了就跳过，库照样打得开、读得出。
#[cfg(unix)]
#[test]
fn a_read_only_old_database_still_opens() {
    use std::os::unix::fs::PermissionsExt;

    let path = old_database(&[("copy", "running"), ("rename", "completed")]);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();

    let store = TaskQueueStore::new(&path).unwrap();

    assert_eq!(store.read_task_ids().unwrap(), [1, 2]);
    let _ = fs::remove_dir_all(path.parent().unwrap());
}

fn page_counts(store: &TaskQueueStore) -> (i64, i64) {
    let connection = store.database().read();
    let pages = connection
        .pragma_query_value(None, "page_count", |row| row.get(0))
        .unwrap();
    let free = connection
        .pragma_query_value(None, "freelist_count", |row| row.get(0))
        .unwrap();
    (pages, free)
}

fn fill_manifest(store: &TaskQueueStore, task_id: u64) {
    let connection = store.database().write();
    let identity = "x".repeat(1_000);
    for index in 0..2_000 {
        connection
            .execute(
                "INSERT INTO transfer_manifest (task_id, transfer_index, relative_path_json, identity_json)
                 VALUES (?1, 0, ?2, ?3)",
                params![task_id as i64, format!("\"file-{index}\""), identity],
            )
            .unwrap();
    }
}

/// 旧库没开 auto_vacuum：打开时转一次，删掉的大清单留下的空页还给文件系统。
#[test]
fn opening_an_old_database_returns_its_free_pages() {
    let path = old_database(&[("copy", "completed")]);
    let connection = Connection::open(&path).unwrap();
    let identity = "x".repeat(1_000);
    for index in 0..2_000 {
        connection
            .execute(
                "INSERT INTO transfer_manifest (task_id, transfer_index, relative_path_json, identity_json)
                 VALUES (1, 0, ?1, ?2)",
                params![format!("\"file-{index}\""), identity],
            )
            .unwrap();
    }
    drop(connection);
    let before = fs::metadata(&path).unwrap().len();

    let store = TaskQueueStore::new(&path).unwrap();

    let auto_vacuum: i64 = store
        .database()
        .read()
        .pragma_query_value(None, "auto_vacuum", |row| row.get(0))
        .unwrap();
    assert_eq!(auto_vacuum, 2);
    let (pages, free) = page_counts(&store);
    assert_eq!(free, 0);
    assert!(
        pages * 4096 < before as i64 / 10,
        "{pages} pages, {before} bytes before"
    );
    let _ = fs::remove_dir_all(path.parent().unwrap());
}

/// 做完的可恢复任务：行、日志、清单一起删，空页当场还回去。
#[test]
fn deleting_a_finished_transfer_returns_its_pages() {
    let (store, root) = test_store();
    let id = recoverable_copy_row(&store);
    let (empty_pages, _) = page_counts(&store);
    fill_manifest(&store, id);
    assert!(page_counts(&store).0 > empty_pages * 10);

    store.delete_recoverable_transfer_task(id).unwrap();

    assert!(store.read_task(id).unwrap().is_none());
    assert!(store
        .read_transfer_recovery(id)
        .unwrap()
        .journal_entries
        .is_empty());
    let (pages, free) = page_counts(&store);
    assert_eq!(free, 0);
    assert!(
        pages <= empty_pages + 1,
        "{pages} pages, {empty_pages} before the manifest"
    );
    let _ = fs::remove_dir_all(root);
}

/// 读不懂的行（比如旧版本进程刚写下的终态）读的时候删掉，不让整次读取失败。
#[test]
fn unreadable_rows_are_deleted_on_read() {
    let (store, root) = test_store();
    let kept = recoverable_copy_row(&store);
    {
        let connection = store.database().write();
        connection
            .execute(
                "INSERT INTO task_queue (operation_kind, payload_json, status, created_at_ms, updated_at_ms)
                 VALUES ('copy', ?1, 'completed', 0, 0)",
                params![serde_json::to_string(&stored_recoverable_copy()).unwrap()],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO task_queue (operation_kind, payload_json, status, created_at_ms, updated_at_ms)
                 VALUES ('copy', '{\"kind\":\"empty_trash\"}', 'pending', 0, 0)",
                [],
            )
            .unwrap();
    }

    let tasks = store.read_tasks().unwrap();

    assert_eq!(tasks.iter().map(|task| task.id).collect::<Vec<_>>(), [kept]);
    assert_eq!(store.read_task_ids().unwrap(), [kept]);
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

fn stored_recoverable_copy() -> StoredOperation {
    StoredOperation::Copy {
        transfers: vec![StoredTransfer {
            source: StoredPath::from_path(Path::new("/tmp/source")),
            target: StoredPath::from_path(Path::new("/tmp/target")),
            conflict_strategy: StoredTransferConflictStrategy::Fail,
        }],
        recovery_version: Some(TRANSFER_JOURNAL_VERSION),
    }
}

#[test]
fn application_shutdown_commits_session_and_recovery_atomically() {
    let (store, root) = test_store();
    let claimed = store
        .insert_claimed_recoverable_transfer_task(&stored_recoverable_copy())
        .unwrap();
    let recoverable_task_id = claimed.task_id;
    drop(claimed.runner_lease);
    let session = stored_browser_session(Path::new("/tmp/final-session"));

    store
        .database()
        .commit_application_shutdown(StoredApplicationShutdown {
            browser_session: StoredBrowserSessionShutdown::Persist(session.clone()),
            user_preferences: Some(PreferencesChange {
                seen: SettingsDocument::default(),
                current: SettingsDocument {
                    search_history: vec!["report".to_owned()],
                },
            }),
            interrupted_recoverable_tasks: vec![StoredInterruptedRecoverableTask {
                task_id: recoverable_task_id,
                status: StoredTaskStatus::RecoveryPending,
                progress: StoredProgress::with_fraction(0.25),
                error: Some("application stopped".to_owned()),
            }],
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
    assert_eq!(
        store
            .read_task(recoverable_task_id)
            .unwrap()
            .unwrap()
            .status,
        StoredTaskStatus::RecoveryPending
    );
    assert!(!store
        .read_transfer_recovery(recoverable_task_id)
        .unwrap()
        .journal_entries
        .is_empty());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn application_shutdown_rolls_back_prior_task_writes_when_session_write_fails() {
    let (store, root) = test_store();
    let claimed = store
        .insert_claimed_recoverable_transfer_task(&stored_recoverable_copy())
        .unwrap();
    let recoverable_task_id = claimed.task_id;
    drop(claimed.runner_lease);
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
        .database()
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
            interrupted_recoverable_tasks: vec![StoredInterruptedRecoverableTask {
                task_id: recoverable_task_id,
                status: StoredTaskStatus::RecoveryPending,
                progress: StoredProgress::with_fraction(0.5),
                error: Some("application stopped".to_owned()),
            }],
        })
        .unwrap_err();

    assert!(matches!(error, StoreError::Sqlite(_)));
    assert_eq!(
        store
            .read_task(recoverable_task_id)
            .unwrap()
            .unwrap()
            .status,
        StoredTaskStatus::Pending
    );
    assert!(sessions(&store).read_browser_session().unwrap().is_none());
    assert!(stored_preferences(&store).is_none());
    assert!(!store
        .read_transfer_recovery(recoverable_task_id)
        .unwrap()
        .journal_entries
        .is_empty());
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

fn stored_preferences(store: &TaskQueueStore) -> Option<SettingsDocument> {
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
    let connection = Connection::open(store.db_path()).unwrap();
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

#[test]
fn unreadable_old_task_payload_rows_are_deleted_on_read() {
    let (store, root) = test_store();
    let connection = Connection::open(store.db_path()).unwrap();
    connection
        .execute(
            "INSERT INTO task_queue (
                operation_kind, payload_json, status, progress_fraction, error,
                created_at_ms, updated_at_ms
             ) VALUES (?1, ?2, ?3, NULL, NULL, 1, 1)",
            params![
                "search_index",
                r#"{"kind":"search_index","root":{"encoding":"utf8","value":"/workspace"},"index_dir":{"encoding":"utf8","value":"/cache/old"},"selected_paths":[],"include_hidden":false}"#,
                StoredTaskStatus::Pending.as_str(),
            ],
        )
        .unwrap();
    drop(connection);

    assert!(store.read_tasks().unwrap().is_empty());
    let connection = Connection::open(store.db_path()).unwrap();
    let task_count: i64 = connection
        .query_row("SELECT COUNT(*) FROM task_queue", [], |row| row.get(0))
        .unwrap();
    assert_eq!(task_count, 0);
    let _ = fs::remove_dir_all(root);
}

#[cfg(unix)]
#[test]
fn non_utf8_unix_path_roundtrips_through_json_and_database() {
    let (store, root) = test_store();
    let path = PathBuf::from(OsString::from_vec(b"/tmp/non-utf8-\xFF".to_vec()));
    let operation = StoredOperation::Copy {
        transfers: vec![StoredTransfer {
            source: StoredPath::from_path(&path),
            target: StoredPath::from_path(Path::new("/tmp/target")),
            conflict_strategy: StoredTransferConflictStrategy::Fail,
        }],
        recovery_version: Some(TRANSFER_JOURNAL_VERSION),
    };
    let json = serde_json::to_string(&operation).unwrap();
    let decoded: StoredOperation = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded, operation);

    let id = store
        .insert_claimed_recoverable_transfer_task(&operation)
        .unwrap()
        .task_id;
    let task = store.read_task(id).unwrap().unwrap();
    let StoredOperation::Copy { transfers, .. } = task.operation else {
        panic!("expected copy operation");
    };
    assert_eq!(
        transfers[0].source.to_path_buf().as_os_str().as_bytes(),
        path.as_os_str().as_bytes()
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
