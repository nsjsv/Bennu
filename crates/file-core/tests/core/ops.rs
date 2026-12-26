use super::*;

#[tokio::test]
async fn create_directory_and_rename_entry_update_filesystem() {
    let dir = tempdir().unwrap();
    let folder = dir.path().join("folder");

    let created = create_directory(&folder).await.unwrap();
    assert!(created.is_dir());

    let renamed = rename_entry(folder.clone(), OsString::from("renamed"))
        .await
        .unwrap();
    assert_eq!(renamed, dir.path().join("renamed"));
    assert!(renamed.is_dir());
    assert!(!folder.exists());
}

#[tokio::test]
async fn batch_rename_paths_updates_all_items() {
    let dir = tempdir().unwrap();
    let first = dir.path().join("first.txt");
    let second = dir.path().join("second.txt");
    let alpha = dir.path().join("alpha.txt");
    let beta = dir.path().join("beta.txt");
    fs::write(&first, b"one").unwrap();
    fs::write(&second, b"two").unwrap();

    let completed = batch_rename_paths(vec![
        BatchRenameItem {
            from: first.clone(),
            to: alpha.clone(),
        },
        BatchRenameItem {
            from: second.clone(),
            to: beta.clone(),
        },
    ])
    .await
    .unwrap();

    assert_eq!(completed.len(), 2);
    assert_eq!(fs::read(&alpha).unwrap(), b"one");
    assert_eq!(fs::read(&beta).unwrap(), b"two");
    assert!(!first.exists());
    assert!(!second.exists());
}

#[tokio::test]
async fn batch_rename_paths_rejects_duplicate_targets() {
    let dir = tempdir().unwrap();
    let first = dir.path().join("first.txt");
    let second = dir.path().join("second.txt");
    let target = dir.path().join("target.txt");
    fs::write(&first, b"one").unwrap();
    fs::write(&second, b"two").unwrap();

    let error = batch_rename_paths(vec![
        BatchRenameItem {
            from: first.clone(),
            to: target.clone(),
        },
        BatchRenameItem {
            from: second.clone(),
            to: target.clone(),
        },
    ])
    .await
    .unwrap_err();

    match error {
        FileError::InvalidInput { path, message } => {
            assert_eq!(path, target);
            assert_eq!(message, "target appears more than once");
        }
        other => panic!("unexpected error: {other:?}"),
    }
    assert_eq!(fs::read(&first).unwrap(), b"one");
    assert_eq!(fs::read(&second).unwrap(), b"two");
}

#[tokio::test]
async fn batch_rename_paths_rejects_existing_unrelated_target() {
    let dir = tempdir().unwrap();
    let source_path = dir.path().join("source.txt");
    let target = dir.path().join("target.txt");
    fs::write(&source_path, b"source").unwrap();
    fs::write(&target, b"target").unwrap();

    let error = batch_rename_paths(vec![BatchRenameItem {
        from: source_path.clone(),
        to: target.clone(),
    }])
    .await
    .unwrap_err();

    match error {
        FileError::EntryNameTaken { path } => assert_eq!(path, target),
        other => panic!("unexpected error: {other:?}"),
    }
    assert_eq!(fs::read(&source_path).unwrap(), b"source");
    assert_eq!(fs::read(&target).unwrap(), b"target");
}

#[tokio::test]
async fn batch_rename_paths_allows_swapping_names() {
    let dir = tempdir().unwrap();
    let first = dir.path().join("first.txt");
    let second = dir.path().join("second.txt");
    fs::write(&first, b"one").unwrap();
    fs::write(&second, b"two").unwrap();

    batch_rename_paths(vec![
        BatchRenameItem {
            from: first.clone(),
            to: second.clone(),
        },
        BatchRenameItem {
            from: second.clone(),
            to: first.clone(),
        },
    ])
    .await
    .unwrap();

    assert_eq!(fs::read(&first).unwrap(), b"two");
    assert_eq!(fs::read(&second).unwrap(), b"one");
}

#[tokio::test]
async fn create_empty_file_writes_zero_length_file() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("empty.txt");

    let created = create_empty_file(&file).await.unwrap();

    assert_eq!(created, file);
    assert!(created.is_file());
    assert_eq!(fs::metadata(&created).unwrap().len(), 0);
}

#[tokio::test]
async fn create_file_with_contents_writes_exact_bytes() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("clipboard.bin");

    let created = create_file_with_contents(&file, b"clipboard bytes")
        .await
        .unwrap();

    assert_eq!(created, file);
    assert_eq!(fs::read(&created).unwrap(), b"clipboard bytes");
}

#[tokio::test]
async fn delete_path_permanently_removes_files_and_directories() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("remove.txt");
    let folder = dir.path().join("folder");
    fs::write(&file, b"delete").unwrap();
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("child.txt"), b"delete").unwrap();

    delete_path_permanently(&file).await.unwrap();
    delete_path_permanently(&folder).await.unwrap();

    assert!(!file.exists());
    assert!(!folder.exists());
}

#[tokio::test]
async fn delete_path_permanently_missing_path_returns_structured_error() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("missing.txt");

    let error = delete_path_permanently(&path).await.unwrap_err();

    match error {
        FileError::Delete {
            path: error_path,
            source,
        } => {
            assert_eq!(error_path, path);
            assert_eq!(source.kind(), io::ErrorKind::NotFound);
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[tokio::test]
async fn create_empty_file_existing_path_returns_structured_error() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("existing.txt");
    fs::write(&file, b"taken").unwrap();

    let error = create_empty_file(&file).await.unwrap_err();

    match error {
        FileError::CreateFile { path, source } => {
            assert_eq!(path, file);
            assert_eq!(source.kind(), io::ErrorKind::AlreadyExists);
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[tokio::test]
async fn copy_file_operation_updates_filesystem() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("source.txt");
    let copied = dir.path().join("copied.txt");
    fs::write(&source, b"copy me").unwrap();

    copy_path(
        &source,
        &copied,
        tokio_util::sync::CancellationToken::new(),
        None,
    )
    .await
    .unwrap();
    assert_eq!(fs::read(&copied).unwrap(), b"copy me");
}

#[tokio::test]
async fn copy_conflict_replace_overwrites_existing_file() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("source.txt");
    let target = dir.path().join("target.txt");
    fs::write(&source, b"new").unwrap();
    fs::write(&target, b"old").unwrap();

    copy_path_with_options(
        &source,
        &target,
        FileTransferOptions::running(tokio_util::sync::CancellationToken::new())
            .with_conflict_strategy(TransferConflictStrategy::Replace),
    )
    .await
    .unwrap();

    assert_eq!(fs::read(&target).unwrap(), b"new");
}

#[tokio::test]
async fn copy_conflict_skip_preserves_existing_file() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("source.txt");
    let target = dir.path().join("target.txt");
    fs::write(&source, b"new").unwrap();
    fs::write(&target, b"old").unwrap();

    copy_path_with_options(
        &source,
        &target,
        FileTransferOptions::running(tokio_util::sync::CancellationToken::new())
            .with_conflict_strategy(TransferConflictStrategy::Skip),
    )
    .await
    .unwrap();

    assert_eq!(fs::read(&target).unwrap(), b"old");
}

#[tokio::test]
async fn copy_conflict_keep_both_writes_alternate_path() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("source.txt");
    let target = dir.path().join("target.txt");
    let alternate = dir.path().join("target 2.txt");
    fs::write(&source, b"new").unwrap();
    fs::write(&target, b"old").unwrap();

    copy_path_with_options(
        &source,
        &target,
        FileTransferOptions::running(tokio_util::sync::CancellationToken::new())
            .with_conflict_strategy(TransferConflictStrategy::KeepBoth),
    )
    .await
    .unwrap();

    assert_eq!(fs::read(&target).unwrap(), b"old");
    assert_eq!(fs::read(&alternate).unwrap(), b"new");
}

#[tokio::test]
async fn copy_conflict_keep_both_numbers_a_dotted_directory_after_its_whole_name() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("source");
    let target = dir.path().join("photos.2024");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("new.txt"), b"new").unwrap();
    fs::create_dir(&target).unwrap();

    copy_path_with_options(
        &source,
        &target,
        FileTransferOptions::running(tokio_util::sync::CancellationToken::new())
            .with_conflict_strategy(TransferConflictStrategy::KeepBoth),
    )
    .await
    .unwrap();

    assert_eq!(
        fs::read(dir.path().join("photos.2024 2").join("new.txt")).unwrap(),
        b"new"
    );
    assert!(!dir.path().join("photos 2.2024").exists());
}

#[tokio::test]
async fn copy_conflict_merge_directory_adds_missing_children() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("source");
    let target = dir.path().join("target");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&target).unwrap();
    fs::write(source.join("same.txt"), b"new").unwrap();
    fs::write(source.join("new.txt"), b"added").unwrap();
    fs::write(target.join("same.txt"), b"old").unwrap();

    copy_path_with_options(
        &source,
        &target,
        FileTransferOptions::running(tokio_util::sync::CancellationToken::new())
            .with_conflict_strategy(TransferConflictStrategy::Merge),
    )
    .await
    .unwrap();

    assert_eq!(fs::read(target.join("same.txt")).unwrap(), b"old");
    assert_eq!(fs::read(target.join("new.txt")).unwrap(), b"added");
}

#[tokio::test]
async fn copy_conflict_replace_rejects_target_directory_containing_source_path() {
    let dir = tempdir().unwrap();
    let outer = dir.path().join("nest");
    let inner = outer.join("nest");
    let source = inner.join("nest");
    let payload = source.join("payload.txt");
    fs::create_dir_all(&source).unwrap();
    fs::write(&payload, b"payload").unwrap();

    let error = copy_path_with_options(
        &source,
        &inner,
        FileTransferOptions::running(tokio_util::sync::CancellationToken::new())
            .with_conflict_strategy(TransferConflictStrategy::Replace),
    )
    .await
    .unwrap_err();

    match error.error {
        FileError::InvalidInput { path, message } => {
            assert_eq!(path, inner);
            assert_eq!(
                message,
                "cannot replace a target directory that contains the source path"
            );
        }
        other => panic!("unexpected error: {other:?}"),
    }
    assert!(inner.is_dir());
    assert_eq!(fs::read(&payload).unwrap(), b"payload");
}

#[tokio::test]
async fn transfer_conflict_check_ignores_missing_target() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("source.txt");
    let target = dir.path().join("target.txt");
    fs::write(&source, b"source").unwrap();

    let conflicts = check_transfer_conflicts(vec![TransferConflictCheck::new(source, target)])
        .await
        .unwrap();

    assert!(conflicts.is_empty());
}

#[cfg(unix)]
#[tokio::test]
async fn transfer_conflict_check_reports_an_unreadable_target_instead_of_no_conflict() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempdir().unwrap();
    let source = dir.path().join("source.txt");
    let locked = dir.path().join("locked");
    let target = locked.join("target.txt");
    fs::write(&source, b"source").unwrap();
    fs::create_dir(&locked).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    // root 不受目录权限限制，读得到就测不出这条路径。
    let unreadable = fs::symlink_metadata(&target)
        .is_err_and(|error| error.kind() == std::io::ErrorKind::PermissionDenied);

    let outcome =
        check_transfer_conflicts(vec![TransferConflictCheck::new(source, target.clone())]).await;
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();

    if unreadable {
        assert!(matches!(
            outcome,
            Err(file_core::FileError::Metadata { path, .. }) if path == target
        ));
    }
}

#[tokio::test]
async fn transfer_conflict_check_detects_file_conflict() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("source.txt");
    let target = dir.path().join("target.txt");
    fs::write(&source, b"new bytes").unwrap();
    fs::write(&target, b"old").unwrap();

    let conflicts = check_transfer_conflicts(vec![TransferConflictCheck::new(
        source.clone(),
        target.clone(),
    )])
    .await
    .unwrap();

    assert_eq!(conflicts.len(), 1);
    let conflict = &conflicts[0];
    assert_eq!(conflict.source, source);
    assert_eq!(conflict.target, target);
    assert!(!conflict.can_merge());
    assert!(!conflict.source_metadata.is_directory);
    assert!(!conflict.target_metadata.is_directory);
    assert_eq!(conflict.source_metadata.len, 9);
    assert_eq!(conflict.target_metadata.len, 3);
}

#[tokio::test]
async fn transfer_conflict_check_marks_directories_mergeable() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("source");
    let target = dir.path().join("target");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&target).unwrap();

    let conflicts = check_transfer_conflicts(vec![TransferConflictCheck::new(source, target)])
        .await
        .unwrap();

    assert_eq!(conflicts.len(), 1);
    assert!(conflicts[0].can_merge());
    assert!(conflicts[0].source_metadata.is_directory);
    assert!(conflicts[0].target_metadata.is_directory);
}

#[tokio::test]
async fn transfer_target_availability_reports_taken_and_free_paths() {
    let dir = tempdir().unwrap();
    let target = dir.path().join("target.txt");
    let free = dir.path().join("target 2.txt");
    fs::write(&target, b"old").unwrap();

    assert!(!is_transfer_target_available(&target).await.unwrap());
    assert!(is_transfer_target_available(&free).await.unwrap());
}

#[tokio::test]
async fn copy_directory_recursively_copies_children() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("source");
    let nested = source.join("nested");
    let empty = source.join("empty");
    let copied = dir.path().join("copied");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&nested).unwrap();
    fs::create_dir(&empty).unwrap();
    fs::write(source.join("root.txt"), b"root").unwrap();
    fs::write(nested.join("child.txt"), b"child").unwrap();

    copy_path(
        &source,
        &copied,
        tokio_util::sync::CancellationToken::new(),
        None,
    )
    .await
    .unwrap();

    assert!(copied.join("empty").is_dir());
    assert_eq!(fs::read(copied.join("root.txt")).unwrap(), b"root");
    assert_eq!(
        fs::read(copied.join("nested").join("child.txt")).unwrap(),
        b"child"
    );
}

#[tokio::test]
async fn copy_directory_rejects_target_inside_source() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("source");
    let copied = source.join("copied");
    fs::create_dir(&source).unwrap();

    let error = copy_path(
        &source,
        &copied,
        tokio_util::sync::CancellationToken::new(),
        None,
    )
    .await
    .unwrap_err();

    match error {
        FileError::InvalidInput { path, message } => {
            assert_eq!(path, copied);
            assert_eq!(message, "cannot copy a directory into itself");
        }
        other => panic!("unexpected error: {other:?}"),
    }
    assert!(!source.join("copied").exists());
}

/// 目标经符号链接写成字面上不在源里的样子，实际在源里面：复制、移动都要认出来，什么都不建。
#[tokio::test]
async fn a_directory_is_not_placed_inside_itself_through_a_symlink() {
    let dir = tempdir().unwrap();
    let project = dir.path().join("project");
    fs::create_dir_all(project.join("sub")).unwrap();
    fs::write(project.join("a.txt"), b"a").unwrap();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&project, &link).unwrap();
    let inside = link.join("sub/project");

    let copied = copy_path_with_options(
        &project,
        &inside,
        FileTransferOptions::running(tokio_util::sync::CancellationToken::new()),
    )
    .await
    .unwrap_err();
    let moved = move_path_with_options(
        &project,
        &inside,
        FileTransferOptions::running(tokio_util::sync::CancellationToken::new()),
        &file_core::MovedSources::new(Default::default()),
    )
    .await
    .unwrap_err();

    for error in [copied, moved] {
        match error.error {
            FileError::InvalidInput { path, message } => {
                assert_eq!(path, inside);
                assert_eq!(message, "cannot copy a directory into itself");
            }
            other => panic!("unexpected error: {other:?}"),
        }
    }
    assert_eq!(
        fs::read_dir(project.join("sub")).unwrap().count(),
        0,
        "nothing is created inside the source"
    );
    assert_eq!(fs::read(project.join("a.txt")).unwrap(), b"a");
}

async fn assert_moving_onto_itself_is_refused(
    from: &Path,
    to: &Path,
    strategy: TransferConflictStrategy,
) {
    let error = move_path_with_options(
        from,
        to,
        FileTransferOptions::running(tokio_util::sync::CancellationToken::new())
            .with_conflict_strategy(strategy),
        &file_core::MovedSources::new(Default::default()),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&error.error, FileError::InvalidInput { path, message }
            if path == to && message == "the source and the target are the same item"),
        "{error:?}"
    );
}

/// 拿一个文件去替换它的另一个硬链接：改名什么也不做却说做成了，源还在原处。
#[tokio::test]
async fn moving_over_a_hard_link_of_the_same_file_is_refused() {
    let dir = tempdir().unwrap();
    let (from, to) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    fs::write(&from, b"same").unwrap();
    fs::hard_link(&from, &to).unwrap();

    assert_moving_onto_itself_is_refused(&from, &to, TransferConflictStrategy::Replace).await;

    assert!(from.exists() && to.exists());
}

/// 经链接目录写成两条路径的同一个文件夹：合并进它自己时，里面的空文件夹不能当搬空了的删掉。
#[tokio::test]
async fn merging_a_folder_into_itself_keeps_its_empty_folders() {
    let dir = tempdir().unwrap();
    let real = dir.path().join("real");
    let empty = real.join("project/empty");
    fs::create_dir_all(&empty).unwrap();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();

    assert_moving_onto_itself_is_refused(
        &real.join("project"),
        &link.join("project"),
        TransferConflictStrategy::Merge,
    )
    .await;

    assert!(empty.is_dir());
}

/// 源经符号链接写成字面上不在被替换的目录里，实际在：替换前就拒绝，旧目标和源都不动。
#[tokio::test]
async fn replace_rejects_a_target_containing_the_source_through_a_symlink() {
    let dir = tempdir().unwrap();
    let target = dir.path().join("nest");
    fs::create_dir_all(target.join("nest")).unwrap();
    fs::write(target.join("nest/payload.txt"), b"payload").unwrap();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let source = link.join("nest");

    let error = copy_path_with_options(
        &source,
        &target,
        FileTransferOptions::running(tokio_util::sync::CancellationToken::new())
            .with_conflict_strategy(TransferConflictStrategy::Replace),
    )
    .await
    .unwrap_err();

    match error.error {
        FileError::InvalidInput { path, message } => {
            assert_eq!(path, target);
            assert_eq!(
                message,
                "cannot replace a target directory that contains the source path"
            );
        }
        other => panic!("unexpected error: {other:?}"),
    }
    assert_eq!(
        fs::read(target.join("nest/payload.txt")).unwrap(),
        b"payload"
    );
}

#[tokio::test]
async fn copy_operation_honors_pre_cancelled_token() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("source.txt");
    let copied = dir.path().join("copied.txt");
    fs::write(&source, b"copy me").unwrap();
    let token = tokio_util::sync::CancellationToken::new();
    token.cancel();

    let error = copy_path(&source, &copied, token, None).await.unwrap_err();

    assert!(matches!(error, FileError::Cancelled));
    assert!(!copied.exists());
}

#[tokio::test]
async fn copy_operation_waits_while_paused_and_resumes() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("source.txt");
    let copied = dir.path().join("copied.txt");
    fs::write(&source, b"pause me").unwrap();
    let token = tokio_util::sync::CancellationToken::new();
    let (run_state_sender, run_state_receiver) =
        tokio::sync::watch::channel(FileOperationRunState::Paused);
    let controls = FileOperationControls::new(token, run_state_receiver);

    let copy = tokio::spawn(copy_path_with_options(
        source.clone(),
        copied.clone(),
        FileTransferOptions::new(controls),
    ));
    tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    assert!(!copied.exists());

    run_state_sender
        .send(FileOperationRunState::Running)
        .unwrap();
    copy.await.unwrap().unwrap();

    assert_eq!(fs::read(copied).unwrap(), b"pause me");
}

#[tokio::test]
async fn application_stopping_takes_precedence_over_user_cancellation() {
    let cancel = tokio_util::sync::CancellationToken::new();
    cancel.cancel();
    let (_run_state_sender, run_state_receiver) =
        tokio::sync::watch::channel(FileOperationRunState::ApplicationStopping);
    let mut controls = FileOperationControls::new(cancel, run_state_receiver);

    let error = controls.wait_until_running().await.unwrap_err();

    assert!(matches!(error, FileError::ApplicationStopping));
}
