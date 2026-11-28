use std::fs::File;
use std::path::{Path, PathBuf};

use rusqlite::params;
use tempfile::tempdir;

use super::*;

fn recoverable_copy(transfers: Vec<StoredTransfer>) -> StoredOperation {
    StoredOperation::Copy {
        transfers,
        recovery_version: Some(TRANSFER_JOURNAL_VERSION),
    }
}

fn transfer(source: &Path, target: &Path) -> StoredTransfer {
    StoredTransfer {
        source: StoredPath::from_path(source),
        target: StoredPath::from_path(target),
        conflict_strategy: StoredTransferConflictStrategy::KeepBoth,
    }
}

fn identity(size: u64) -> StoredFileIdentity {
    StoredFileIdentity {
        device: 10,
        inode: size + 20,
        object_kind: StoredFileObjectKind::RegularFile,
        size,
        modified_seconds: 100,
        modified_nanoseconds: 200,
        changed_seconds: 300,
        changed_nanoseconds: 400,
        symbolic_link_target: None,
    }
}

fn stored_checkpoint(kind: StoredTransferCheckpointKind) -> StoredTransferCheckpoint {
    StoredTransferCheckpoint::new(
        kind,
        format!(r#"{{"state":"{}"}}"#, kind.serde_state_name()),
    )
    .unwrap()
}

fn completed_checkpoint() -> StoredTransferCheckpoint {
    stored_checkpoint(StoredTransferCheckpointKind::Completed)
}

fn apply_one(
    store: &TaskQueueStore,
    task_id: u64,
    key: &StoredTransferWorkKey,
    expected_revision: u64,
    change: StoredTransferChange,
) -> StoreResult<u64> {
    store
        .apply_transfer_mutations(&[StoredTransferMutation {
            task_id,
            key: key.clone(),
            expected_revision,
            change,
        }])
        .map(|revisions| revisions[0])
}

fn install_manifests(
    manifest: &[StoredManifestEntry],
    replacement_manifest: &[StoredManifestEntry],
    checkpoint: &StoredTransferCheckpoint,
) -> StoredTransferChange {
    StoredTransferChange::ManifestAndCheckpoint {
        manifest_entries: manifest.to_vec(),
        replacement_manifest_entries: replacement_manifest.to_vec(),
        checkpoint: checkpoint.clone(),
    }
}

fn persist_initial_checkpoint(
    store: &TaskQueueStore,
    task_id: u64,
    checkpoint: &StoredTransferCheckpoint,
) {
    apply_one(
        store,
        task_id,
        &StoredTransferWorkKey::top_level(0),
        0,
        StoredTransferChange::Checkpoint(checkpoint.clone()),
    )
    .unwrap();
}

#[test]
fn connections_enable_durable_journal_settings() {
    let directory = tempdir().unwrap();
    let store = TaskQueueStore::new(directory.path().join("state.sqlite")).unwrap();

    for connection in [store.database.write(), store.database.read()] {
        let journal_mode: String = connection
            .pragma_query_value(None, "journal_mode", |row| row.get(0))
            .unwrap();
        let synchronous: i64 = connection
            .pragma_query_value(None, "synchronous", |row| row.get(0))
            .unwrap();
        let foreign_keys: i64 = connection
            .pragma_query_value(None, "foreign_keys", |row| row.get(0))
            .unwrap();

        assert_eq!(journal_mode, "wal");
        assert_eq!(synchronous, 2);
        assert_eq!(foreign_keys, 1);
    }
}

#[test]
fn recoverable_task_runner_lease_is_exclusive_until_owner_drops() {
    let directory = tempdir().unwrap();
    let database_path = directory.path().join("state.sqlite");
    let store = TaskQueueStore::new(&database_path).unwrap();
    let operation = recoverable_copy(vec![transfer(
        Path::new("/tmp/source"),
        Path::new("/tmp/target"),
    )]);
    let claimed = store
        .insert_claimed_recoverable_transfer_task(&operation)
        .unwrap();
    let second_store = TaskQueueStore::new(database_path).unwrap();

    assert!(second_store
        .try_acquire_recoverable_task_runner(claimed.task_id)
        .unwrap()
        .is_none());
    let task_id = claimed.task_id;
    drop(claimed);
    assert!(second_store
        .try_acquire_recoverable_task_runner(task_id)
        .unwrap()
        .is_some());
}

#[test]
fn restore_coordinator_lease_prevents_split_task_claims() {
    let directory = tempdir().unwrap();
    let database_path = directory.path().join("state.sqlite");
    let first_store = TaskQueueStore::new(&database_path).unwrap();
    let second_store = TaskQueueStore::new(database_path).unwrap();
    let coordinator = first_store
        .try_acquire_recoverable_restore_coordinator()
        .unwrap()
        .unwrap();

    assert!(second_store
        .try_acquire_recoverable_restore_coordinator()
        .unwrap()
        .is_none());
    drop(coordinator);
    assert!(second_store
        .try_acquire_recoverable_restore_coordinator()
        .unwrap()
        .is_some());
}

/// 所有锁在同一个文件里：各任务、协调者互不挡，同一把锁同进程里第二次拿不到。
#[test]
fn every_lease_is_one_byte_of_a_single_lock_file() {
    let directory = tempdir().unwrap();
    let store = TaskQueueStore::new(directory.path().join("state.sqlite")).unwrap();
    let coordinator = store
        .try_acquire_recoverable_restore_coordinator()
        .unwrap()
        .unwrap();
    let first = store
        .try_acquire_recoverable_task_runner(1)
        .unwrap()
        .unwrap();
    let second = store
        .try_acquire_recoverable_task_runner(2)
        .unwrap()
        .unwrap();
    assert!(store
        .try_acquire_recoverable_task_runner(2)
        .unwrap()
        .is_none());

    let lock_files = std::fs::read_dir(directory.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(".lock"))
        .collect::<Vec<_>>();
    assert_eq!(lock_files, ["state.sqlite.lock"]);
    drop((coordinator, first, second));
}

/// 放手的锁叫醒等着的人。
#[test]
fn waiting_for_a_lease_returns_once_its_holder_lets_go() {
    let directory = tempdir().unwrap();
    let store = TaskQueueStore::new(directory.path().join("state.sqlite")).unwrap();
    let lease = store
        .try_acquire_recoverable_task_runner(7)
        .unwrap()
        .unwrap();
    let waiter = {
        let store = store.clone();
        std::thread::spawn(move || store.wait_for_recoverable_task_runner_release(7))
    };
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert!(!waiter.is_finished());
    drop(lease);
    waiter.join().unwrap().unwrap();
}

/// 旧版本留下的每任务锁文件和协调者锁文件，打开库时删掉；还被拿着的留下。
#[test]
fn opening_the_database_removes_unheld_legacy_lock_files() {
    let directory = tempdir().unwrap();
    let legacy = |name: &str| directory.path().join(name);
    for name in [
        "state.sqlite.task-3.runner.lock",
        "state.sqlite.task-40.runner.lock",
        "state.sqlite.restore-coordinator.lock",
        "other.sqlite.task-3.runner.lock",
    ] {
        std::fs::write(legacy(name), b"").unwrap();
    }
    let held = File::open(legacy("state.sqlite.task-40.runner.lock")).unwrap();
    rustix::fs::flock(&held, rustix::fs::FlockOperation::LockExclusive).unwrap();

    TaskQueueStore::new(directory.path().join("state.sqlite")).unwrap();

    assert!(!legacy("state.sqlite.task-3.runner.lock").exists());
    assert!(!legacy("state.sqlite.restore-coordinator.lock").exists());
    assert!(legacy("state.sqlite.task-40.runner.lock").exists());
    assert!(legacy("other.sqlite.task-3.runner.lock").exists());
}

#[test]
fn task_and_initial_transfer_journal_commit_atomically() {
    let directory = tempdir().unwrap();
    let store = TaskQueueStore::new(directory.path().join("state.sqlite")).unwrap();
    let connection = rusqlite::Connection::open(store.db_path()).unwrap();
    connection
        .execute_batch(
            "CREATE TRIGGER reject_transfer_journal
             BEFORE INSERT ON transfer_journal
             BEGIN
                 SELECT RAISE(ABORT, 'injected journal failure');
             END;",
        )
        .unwrap();
    drop(connection);

    let operation = recoverable_copy(vec![transfer(
        Path::new("/tmp/source"),
        Path::new("/tmp/target"),
    )]);
    assert!(store.insert_recoverable_transfer_task(&operation).is_err());

    let connection = rusqlite::Connection::open(store.db_path()).unwrap();
    let task_count: i64 = connection
        .query_row("SELECT COUNT(*) FROM task_queue", [], |row| row.get(0))
        .unwrap();
    let journal_count: i64 = connection
        .query_row("SELECT COUNT(*) FROM transfer_journal", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(task_count, 0);
    assert_eq!(journal_count, 0);
}

#[test]
fn initial_journal_preserves_transfer_semantics() {
    let directory = tempdir().unwrap();
    let store = TaskQueueStore::new(directory.path().join("state.sqlite")).unwrap();
    let operation = recoverable_copy(vec![
        transfer(Path::new("/tmp/a"), Path::new("/target/a")),
        StoredTransfer {
            source: StoredPath::from_path(Path::new("/tmp/b")),
            target: StoredPath::from_path(Path::new("/target/b")),
            conflict_strategy: StoredTransferConflictStrategy::Replace,
        },
    ]);

    let task_id = store.insert_recoverable_transfer_task(&operation).unwrap();
    let snapshot = store.read_transfer_recovery(task_id).unwrap();

    assert_eq!(snapshot.journal_entries.len(), 2);
    assert_eq!(snapshot.journal_entries[0].key.transfer_index, 0);
    assert_eq!(
        snapshot.journal_entries[0].conflict_strategy,
        StoredTransferConflictStrategy::KeepBoth
    );
    assert_eq!(
        snapshot.journal_entries[1].conflict_strategy,
        StoredTransferConflictStrategy::Replace
    );
    assert_eq!(
        snapshot.journal_entries[1].checkpoint,
        StoredTransferCheckpoint::awaiting_manifest()
    );
    assert_eq!(snapshot.journal_entries[1].revision, 0);
}

#[test]
fn manifest_and_checkpoint_update_are_atomic() {
    let directory = tempdir().unwrap();
    let store = TaskQueueStore::new(directory.path().join("state.sqlite")).unwrap();
    let operation = recoverable_copy(vec![transfer(
        Path::new("/tmp/source"),
        Path::new("/tmp/target"),
    )]);
    let task_id = store.insert_recoverable_transfer_task(&operation).unwrap();
    let key = StoredTransferWorkKey::top_level(0);
    let duplicate_path = StoredPath::from_path(Path::new("file.txt"));
    let manifest = vec![
        StoredManifestEntry {
            transfer_index: 0,
            relative_path: duplicate_path.clone(),
            identity: identity(1),
        },
        StoredManifestEntry {
            transfer_index: 0,
            relative_path: duplicate_path,
            identity: identity(2),
        },
    ];
    let checkpoint = stored_checkpoint(StoredTransferCheckpointKind::StageCreationIntent);

    assert!(apply_one(
        &store,
        task_id,
        &key,
        0,
        install_manifests(&manifest, &[], &checkpoint)
    )
    .is_err());

    let snapshot = store.read_transfer_recovery(task_id).unwrap();
    assert!(snapshot.manifest_entries.is_empty());
    assert_eq!(snapshot.journal_entries[0].revision, 0);
    assert_eq!(
        snapshot.journal_entries[0].checkpoint,
        StoredTransferCheckpoint::awaiting_manifest()
    );
}

#[test]
fn interrupted_manifest_transaction_rolls_back_checkpoint_and_entries() {
    let directory = tempdir().unwrap();
    let store = TaskQueueStore::new(directory.path().join("state.sqlite")).unwrap();
    let task_id = store
        .insert_recoverable_transfer_task(&recoverable_copy(vec![transfer(
            Path::new("/tmp/source"),
            Path::new("/tmp/target"),
        )]))
        .unwrap();
    let key = StoredTransferWorkKey::top_level(0);
    let manifest = (0..100)
        .map(|index| StoredManifestEntry {
            transfer_index: 0,
            relative_path: StoredPath::from_path(Path::new(&format!("file-{index}"))),
            identity: identity(index),
        })
        .collect::<Vec<_>>();
    let checkpoint = stored_checkpoint(StoredTransferCheckpointKind::StageCreationIntent);
    let mut checks = 0;

    let revision = store
        .apply_transfer_mutations_while(
            &[StoredTransferMutation {
                task_id,
                key: key.clone(),
                expected_revision: 0,
                change: install_manifests(&manifest, &[], &checkpoint),
            }],
            || {
                checks += 1;
                checks < 8
            },
        )
        .unwrap();

    assert_eq!(revision, None);
    let snapshot = store.read_transfer_recovery(task_id).unwrap();
    assert!(snapshot.manifest_entries.is_empty());
    assert_eq!(snapshot.journal_entries[0].revision, 0);
    assert_eq!(
        snapshot.journal_entries[0].checkpoint,
        StoredTransferCheckpoint::awaiting_manifest()
    );
}

#[test]
fn replacement_manifest_and_checkpoint_commit_atomically() {
    let directory = tempdir().unwrap();
    let store = TaskQueueStore::new(directory.path().join("state.sqlite")).unwrap();
    let source = PathBuf::from("/tmp/source");
    let target = PathBuf::from("/tmp/target");
    let task_id = store
        .insert_recoverable_transfer_task(&recoverable_copy(vec![transfer(&source, &target)]))
        .unwrap();
    let key = StoredTransferWorkKey::top_level(0);
    let manifest = vec![StoredManifestEntry {
        transfer_index: 0,
        relative_path: StoredPath::from_path(Path::new("")),
        identity: identity(11),
    }];
    let replacement_manifest = vec![StoredManifestEntry {
        transfer_index: 0,
        relative_path: StoredPath::from_path(Path::new("")),
        identity: identity(22),
    }];
    let checkpoint = StoredTransferCheckpoint::awaiting_manifest();
    let connection = rusqlite::Connection::open(store.db_path()).unwrap();
    connection
        .execute_batch(
            "CREATE TRIGGER reject_replacement_manifest
             BEFORE INSERT ON transfer_replacement_manifest
             BEGIN SELECT RAISE(ABORT, 'injected replacement failure'); END;",
        )
        .unwrap();

    assert!(apply_one(
        &store,
        task_id,
        &key,
        0,
        install_manifests(&manifest, &replacement_manifest, &checkpoint),
    )
    .is_err());
    let unchanged = store.read_transfer_recovery(task_id).unwrap();
    assert_eq!(unchanged.journal_entries[0].revision, 0);
    assert!(unchanged.manifest_entries.is_empty());
    assert!(unchanged.replacement_manifest_entries.is_empty());

    connection
        .execute_batch("DROP TRIGGER reject_replacement_manifest")
        .unwrap();
    apply_one(
        &store,
        task_id,
        &key,
        0,
        install_manifests(&manifest, &replacement_manifest, &checkpoint),
    )
    .unwrap();
    let snapshot = store.read_transfer_recovery(task_id).unwrap();
    assert_eq!(snapshot.manifest_entries, manifest);
    assert_eq!(snapshot.replacement_manifest_entries, replacement_manifest);
}

#[test]
fn checkpoint_compare_and_swap_rejects_stale_revision() {
    let directory = tempdir().unwrap();
    let store = TaskQueueStore::new(directory.path().join("state.sqlite")).unwrap();
    let operation = recoverable_copy(vec![transfer(
        Path::new("/tmp/source"),
        Path::new("/tmp/target"),
    )]);
    let task_id = store.insert_recoverable_transfer_task(&operation).unwrap();
    let key = StoredTransferWorkKey::top_level(0);
    let staging = stored_checkpoint(StoredTransferCheckpointKind::Staging);

    assert_eq!(
        apply_one(
            &store,
            task_id,
            &key,
            0,
            StoredTransferChange::Checkpoint(staging.clone()),
        )
        .unwrap(),
        1
    );
    let error = apply_one(
        &store,
        task_id,
        &key,
        0,
        StoredTransferChange::Checkpoint(staging.clone()),
    )
    .unwrap_err();
    assert!(matches!(
        error,
        StoreError::StaleTransferRevision {
            task_id: stale_task_id,
            transfer_index: 0,
            expected_revision: 0,
        } if stale_task_id == task_id
    ));

    let snapshot = store.read_transfer_recovery(task_id).unwrap();
    assert_eq!(snapshot.journal_entries[0].revision, 1);
    assert_eq!(snapshot.journal_entries[0].checkpoint, staging);
}

#[test]
fn merge_completion_and_cursor_commit_atomically_and_reload_identity_fact() {
    let directory = tempdir().unwrap();
    let store = TaskQueueStore::new(directory.path().join("state.sqlite")).unwrap();
    let source = Path::new("/tmp/source");
    let target = Path::new("/tmp/target");
    let task_id = store
        .insert_recoverable_transfer_task(&recoverable_copy(vec![transfer(source, target)]))
        .unwrap();
    let key = StoredTransferWorkKey::top_level(0);
    let manifest = vec![StoredManifestEntry {
        transfer_index: 0,
        relative_path: StoredPath::from_path(Path::new("")),
        identity: identity(10),
    }];
    let initial_merge = StoredTransferCheckpoint::new(
        StoredTransferCheckpointKind::Merging,
        r#"{"state":"merging","fields":{"cursor":0}}"#.to_owned(),
    )
    .unwrap();
    assert_eq!(
        apply_one(
            &store,
            task_id,
            &key,
            0,
            install_manifests(&manifest, &[], &initial_merge),
        )
        .unwrap(),
        1
    );

    let completion = StoredMergeChildCompletion {
        transfer_index: 0,
        child_relative_path: StoredPath::from_path(Path::new("child")),
        completion_json: r#"{"target_identity":{"device":1,"inode":2}}"#.to_owned(),
    };
    let completed_merge = StoredTransferCheckpoint::new(
        StoredTransferCheckpointKind::Merging,
        r#"{"state":"merging","fields":{"cursor":1}}"#.to_owned(),
    )
    .unwrap();
    let connection = rusqlite::Connection::open(store.db_path()).unwrap();
    connection
        .execute_batch(
            "CREATE TRIGGER reject_merge_completion
             BEFORE INSERT ON transfer_merge_completion
             BEGIN SELECT RAISE(ABORT, 'injected merge completion failure'); END;",
        )
        .unwrap();
    assert!(apply_one(
        &store,
        task_id,
        &key,
        1,
        StoredTransferChange::MergeCompletionAndCheckpoint {
            completion: completion.clone(),
            checkpoint: completed_merge.clone(),
        },
    )
    .is_err());
    connection
        .execute_batch("DROP TRIGGER reject_merge_completion;")
        .unwrap();
    let unchanged = store.read_transfer_recovery(task_id).unwrap();
    assert_eq!(unchanged.journal_entries[0].revision, 1);
    assert!(unchanged.merge_completions.is_empty());

    assert_eq!(
        apply_one(
            &store,
            task_id,
            &key,
            1,
            StoredTransferChange::MergeCompletionAndCheckpoint {
                completion: completion.clone(),
                checkpoint: completed_merge.clone(),
            },
        )
        .unwrap(),
        2
    );
    assert!(matches!(
        apply_one(
            &store,
            task_id,
            &key,
            1,
            StoredTransferChange::MergeCompletionAndCheckpoint {
                completion: completion.clone(),
                checkpoint: completed_merge.clone(),
            },
        ),
        Err(StoreError::StaleTransferRevision { .. })
    ));

    let snapshot = store.read_transfer_recovery(task_id).unwrap();
    assert_eq!(snapshot.merge_completions, vec![completion]);
    assert_eq!(snapshot.journal_entries[0].checkpoint, completed_merge);

    store.delete_recoverable_transfer_task(task_id).unwrap();
    assert!(store
        .read_transfer_recovery(task_id)
        .unwrap()
        .merge_completions
        .is_empty());
}

#[test]
fn manifest_roundtrips_and_is_removed_with_its_task() {
    let directory = tempdir().unwrap();
    let store = TaskQueueStore::new(directory.path().join("state.sqlite")).unwrap();
    let operation = recoverable_copy(vec![transfer(
        Path::new("/tmp/source"),
        Path::new("/tmp/target"),
    )]);
    let task_id = store.insert_recoverable_transfer_task(&operation).unwrap();
    let key = StoredTransferWorkKey::top_level(0);
    let entries = vec![StoredManifestEntry {
        transfer_index: 0,
        relative_path: StoredPath::from_path(Path::new("nested/file.txt")),
        identity: identity(42),
    }];
    let checkpoint = stored_checkpoint(StoredTransferCheckpointKind::StageCreationIntent);

    apply_one(
        &store,
        task_id,
        &key,
        0,
        install_manifests(&entries, &[], &checkpoint),
    )
    .unwrap();
    assert_eq!(
        store
            .read_transfer_recovery(task_id)
            .unwrap()
            .manifest_entries,
        entries
    );

    store.delete_recoverable_transfer_task(task_id).unwrap();
    assert_eq!(
        store.read_transfer_recovery(task_id).unwrap(),
        StoredTransferRecoverySnapshot {
            journal_entries: Vec::new(),
            manifest_entries: Vec::new(),
            replacement_manifest_entries: Vec::new(),
            merge_completions: Vec::new(),
        }
    );
    assert!(store.read_task(task_id).unwrap().is_none());
}

/// 任务行和它的日志在同一个事务里删：日志删不掉，任务行也留着。
#[test]
fn a_finished_task_keeps_its_row_when_its_journal_cannot_be_deleted() {
    let directory = tempdir().unwrap();
    let store = TaskQueueStore::new(directory.path().join("state.sqlite")).unwrap();
    let operation = recoverable_copy(vec![transfer(
        Path::new("/tmp/source"),
        Path::new("/tmp/target"),
    )]);
    let task_id = store.insert_recoverable_transfer_task(&operation).unwrap();
    persist_initial_checkpoint(&store, task_id, &completed_checkpoint());
    let connection = rusqlite::Connection::open(store.db_path()).unwrap();
    connection
        .execute_batch(
            "CREATE TRIGGER reject_recovery_cleanup
             BEFORE DELETE ON transfer_journal
             BEGIN
                 SELECT RAISE(ABORT, 'injected recovery cleanup failure');
             END;",
        )
        .unwrap();
    drop(connection);

    assert!(store.delete_recoverable_transfer_task(task_id).is_err());

    assert!(store.read_task(task_id).unwrap().is_some());
    assert_eq!(
        store
            .read_transfer_recovery(task_id)
            .unwrap()
            .journal_entries
            .len(),
        1
    );
}

#[test]
fn legacy_transfer_payload_defaults_to_nonrecoverable_semantics() {
    // 旧版本还写过校验模式字段,读取时忽略。
    let decoded: StoredOperation = serde_json::from_str(
        r#"{"kind":"copy","transfers":[{"source":{"encoding":"utf8","value":"a"},"target":{"encoding":"utf8","value":"b"}}],"verification":"strong"}"#,
    )
    .unwrap();

    let StoredOperation::Copy {
        transfers,
        recovery_version,
    } = decoded
    else {
        panic!("expected copy operation");
    };
    assert_eq!(
        transfers[0].conflict_strategy,
        StoredTransferConflictStrategy::Fail
    );
    assert_eq!(recovery_version, None);
}

#[cfg(unix)]
#[test]
fn recovery_paths_preserve_non_utf8_bytes() {
    use std::os::unix::ffi::OsStringExt;

    let directory = tempdir().unwrap();
    let store = TaskQueueStore::new(directory.path().join("state.sqlite")).unwrap();
    let source = PathBuf::from(std::ffi::OsString::from_vec(vec![b's', 0xff]));
    let target = PathBuf::from(std::ffi::OsString::from_vec(vec![b't', 0xfe]));
    let relative = PathBuf::from(std::ffi::OsString::from_vec(vec![b'r', 0xfd]));
    let operation = recoverable_copy(vec![transfer(&source, &target)]);
    let task_id = store.insert_recoverable_transfer_task(&operation).unwrap();
    let key = StoredTransferWorkKey::top_level(0);
    let manifest = vec![StoredManifestEntry {
        transfer_index: 0,
        relative_path: StoredPath::from_path(&relative),
        identity: identity(1),
    }];
    apply_one(
        &store,
        task_id,
        &key,
        0,
        install_manifests(
            &manifest,
            &[],
            &stored_checkpoint(StoredTransferCheckpointKind::StageCreationIntent),
        ),
    )
    .unwrap();

    let snapshot = store.read_transfer_recovery(task_id).unwrap();
    assert_eq!(snapshot.journal_entries[0].source.to_path_buf(), source);
    assert_eq!(
        snapshot.journal_entries[0].requested_target.to_path_buf(),
        target
    );
    assert_eq!(
        snapshot.manifest_entries[0].relative_path.to_path_buf(),
        relative
    );
}

#[test]
fn deleting_task_cascades_recovery_rows() {
    let directory = tempdir().unwrap();
    let store = TaskQueueStore::new(directory.path().join("state.sqlite")).unwrap();
    let operation = recoverable_copy(vec![transfer(
        Path::new("/tmp/source"),
        Path::new("/tmp/target"),
    )]);
    let task_id = store.insert_recoverable_transfer_task(&operation).unwrap();

    store.delete_tasks(&[task_id]).unwrap();

    let connection = rusqlite::Connection::open(store.db_path()).unwrap();
    let journal_count: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM transfer_journal WHERE task_id = ?1",
            params![task_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(journal_count, 0);
}

#[test]
fn mutation_batch_updates_every_record_in_one_transaction() {
    let directory = tempdir().unwrap();
    let store = TaskQueueStore::new(directory.path().join("state.sqlite")).unwrap();
    let operation = recoverable_copy(vec![
        transfer(Path::new("/tmp/source-0"), Path::new("/tmp/target-0")),
        transfer(Path::new("/tmp/source-1"), Path::new("/tmp/target-1")),
    ]);
    let claimed = store
        .insert_claimed_recoverable_transfer_task(&operation)
        .unwrap();
    let task_id = claimed.task_id;
    drop(claimed);

    let manifest = vec![StoredManifestEntry {
        transfer_index: 1,
        relative_path: StoredPath::from_path(Path::new("")),
        identity: identity(5),
    }];
    let batch = [
        StoredTransferMutation {
            task_id,
            key: StoredTransferWorkKey::top_level(0),
            expected_revision: 0,
            change: StoredTransferChange::Checkpoint(completed_checkpoint()),
        },
        StoredTransferMutation {
            task_id,
            key: StoredTransferWorkKey::top_level(1),
            expected_revision: 0,
            change: install_manifests(&manifest, &[], &completed_checkpoint()),
        },
    ];
    let revisions = store.apply_transfer_mutations(&batch).unwrap();
    assert_eq!(revisions, vec![1, 1]);

    let snapshot = store.read_transfer_recovery(task_id).unwrap();
    assert!(snapshot.journal_entries.iter().all(|entry| {
        entry.revision == 1 && entry.checkpoint.kind == StoredTransferCheckpointKind::Completed
    }));
    assert_eq!(snapshot.manifest_entries, manifest);

    // One stale revision rolls back every mutation in the batch.
    let mut stale = batch.clone();
    stale[0].expected_revision = 1;
    assert!(store.apply_transfer_mutations(&stale).is_err());
    let snapshot = store.read_transfer_recovery(task_id).unwrap();
    assert!(snapshot
        .journal_entries
        .iter()
        .all(|entry| entry.revision == 1));
    assert_eq!(snapshot.manifest_entries, manifest);
    let snapshot = store.read_transfer_recovery(task_id).unwrap();
    assert!(snapshot
        .journal_entries
        .iter()
        .all(|entry| entry.revision == 1));
}
