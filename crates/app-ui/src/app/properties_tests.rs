use file_core::FileKind;

use super::*;
use crate::app::task_driving_tests::take_in;
use crate::model::{
    FilePropertiesFileDetails, FilePropertiesLookup, FilePropertiesOwner,
    FilePropertiesPermissionWriteOutcome, FilePropertiesPresentation, FilePropertiesSnapshot,
    PermissionBatchOutcome, PermissionBatchPathFailure,
};
use crate::tondo_windows::test_window::executor;

#[test]
fn application_multi_selection_opens_the_shared_target_set_loader() {
    let _runtime = executor().enter();
    let first = PathBuf::from("/workspace/first");
    let second = PathBuf::from("/workspace/second");
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.tab_mut().entries = vec![
        file_core::DirectoryEntry::new(
            first.clone(),
            FileKind::File,
            file_core::EntryMetadata::default(),
            false,
        ),
        file_core::DirectoryEntry::new(
            second.clone(),
            FileKind::File,
            file_core::EntryMetadata::default(),
            false,
        ),
    ]
    .into();
    browser.tab_mut().selected = Some(first.clone());
    browser
        .tab_mut()
        .selected_paths
        .replace(std::collections::HashSet::from([
            first.clone(),
            second.clone(),
        ]));

    let open = browser.open_selected_file_properties();
    take_in(&mut browser, open, |message| {
        matches!(
            message,
            Message::FileProperties(FilePropertiesMessage::TargetsChosen(_))
        )
    });

    let properties = browser.properties.as_ref().expect("properties opened");
    assert_eq!(properties.targets.paths().len(), 2);
    assert!(properties.targets.paths().contains(&first));
    assert!(properties.targets.paths().contains(&second));
    assert!(matches!(
        properties.load_state,
        FilePropertiesLoadState::Loading
    ));
}

#[test]
fn aggregate_progress_remains_non_terminal_until_recursive_scan_finishes() {
    let targets = FilePropertiesTargetSet::new(vec![
        PathBuf::from("/workspace/first"),
        PathBuf::from("/workspace/second"),
    ])
    .expect("target set");
    let request = FilePropertiesRequest {
        targets: targets.clone(),
        generation: 3,
    };
    let progress = aggregate_snapshot(2);
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.properties = Some(FilePropertiesState::loading(
        request.clone(),
        CancellationToken::new(),
    ));

    let _progress =
        browser.accept_file_properties_aggregate_progress(request.clone(), progress.clone());
    let _toggle = browser.toggle_file_properties_permission(
        FilePropertiesPermissionClass::Owner,
        FilePropertiesPermissionAccess::Write,
    );

    let properties = browser.properties.as_ref().expect("properties remain open");
    assert!(matches!(
        properties.load_state,
        FilePropertiesLoadState::LoadingAggregate(_)
    ));
    assert_eq!(
        properties.permission_update,
        FilePropertiesPermissionUpdate::Idle
    );

    let _completed = browser
        .accept_file_properties(request, Ok(FilePropertiesPresentation::Aggregate(progress)));
    assert!(matches!(
        browser.properties.as_ref().unwrap().load_state,
        FilePropertiesLoadState::Loaded(FilePropertiesPresentation::Aggregate(_))
    ));
}

#[test]
fn properties_directory_contents_rejects_stale_generation_for_same_targets() {
    let path = PathBuf::from("/workspace/project");
    let mut browser = browser_with_loaded_directory_properties(path.clone(), 2);
    let stale_request = properties_request(path, 1);

    let _command = browser
        .accept_file_properties_directory_contents(stale_request, Ok(directory_contents(9, 9, 9)));

    let snapshot = loaded_single_snapshot(&browser);
    assert!(matches!(
        snapshot.details,
        FilePropertiesKindDetails::Directory(FilePropertiesDirectoryContentsState::Loading(None))
    ));
    assert_eq!(snapshot.size_bytes, 0);
}

#[test]
fn properties_directory_contents_accepts_current_generation() {
    let path = PathBuf::from("/workspace/project");
    let mut browser = browser_with_loaded_directory_properties(path.clone(), 2);
    let request = properties_request(path, 2);

    let _command = browser
        .accept_file_properties_directory_contents(request, Ok(directory_contents(3, 2, 512)));

    let snapshot = loaded_single_snapshot(&browser);
    assert_eq!(snapshot.size_bytes, 512);
    assert!(matches!(
        snapshot.details,
        FilePropertiesKindDetails::Directory(FilePropertiesDirectoryContentsState::Loaded(
            FilePropertiesDirectoryContents {
                file_count: 3,
                directory_count: 2,
                ..
            }
        ))
    ));
}

#[test]
fn current_item_permission_save_updates_snapshot_permissions() {
    let path = PathBuf::from("/workspace/project");
    let mut browser = browser_with_loaded_directory_properties(path.clone(), 2);
    browser.properties.as_mut().unwrap().permission_update =
        FilePropertiesPermissionUpdate::SavingCurrentItem {
            permissions: FilePropertiesPermissions::from_mode(0o755),
        };

    let _command = browser.accept_file_properties_permissions(
        properties_request(path, 2),
        Ok(FilePropertiesPermissionWriteOutcome::Single(
            FilePropertiesPermissions::from_mode(0o700),
        )),
    );

    assert_eq!(
        loaded_single_snapshot(&browser).permissions,
        Some(FilePropertiesPermissions::from_mode(0o700))
    );
    assert_eq!(
        browser.properties.as_ref().unwrap().permission_update,
        FilePropertiesPermissionUpdate::Idle
    );
}

#[test]
fn target_set_permission_outcome_reloads_and_preserves_partial_fact() {
    let first = PathBuf::from("/workspace/first");
    let second = PathBuf::from("/workspace/second");
    let targets =
        FilePropertiesTargetSet::new(vec![first.clone(), second.clone()]).expect("target set");
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.properties = Some(FilePropertiesState::loading(
        FilePropertiesRequest {
            targets: targets.clone(),
            generation: 4,
        },
        CancellationToken::new(),
    ));
    browser.properties_load_generation = 4;

    let _command = browser.accept_file_properties_permissions(
        FilePropertiesRequest {
            targets,
            generation: 4,
        },
        Ok(FilePropertiesPermissionWriteOutcome::Batch(
            PermissionBatchOutcome {
                succeeded_paths: vec![first],
                failures: vec![PermissionBatchPathFailure {
                    path: second,
                    error: "identity changed".to_owned(),
                }],
            },
        )),
    );

    let properties = browser.properties.as_ref().expect("properties remain open");
    assert_eq!(properties.load_generation, 5);
    assert!(matches!(
        properties.load_state,
        FilePropertiesLoadState::Loading
    ));
    assert!(matches!(
        properties.permission_update,
        FilePropertiesPermissionUpdate::TargetSetCompleted {
            succeeded_count: 1,
            ref failures,
        } if failures.len() == 1
    ));
}

#[test]
fn enclosed_permission_result_rejects_stale_generation_for_same_targets() {
    let path = PathBuf::from("/workspace/project");
    let mut browser = browser_with_loaded_directory_properties(path.clone(), 2);
    browser.properties.as_mut().unwrap().permission_update =
        FilePropertiesPermissionUpdate::ApplyingToEnclosedItems {
            permissions: FilePropertiesPermissions::from_mode(0o755),
        };

    let _command = browser.accept_file_properties_enclosed_permissions(
        properties_request(path, 1),
        Ok(FilePropertiesPermissions::from_mode(0o700)),
    );

    assert_eq!(
        loaded_single_snapshot(&browser).permissions,
        Some(FilePropertiesPermissions::from_mode(0o755))
    );
    assert!(matches!(
        browser.properties.as_ref().unwrap().permission_update,
        FilePropertiesPermissionUpdate::ApplyingToEnclosedItems { .. }
    ));
}

#[test]
fn permission_actions_are_ignored_while_enclosed_permissions_are_applying() {
    let path = PathBuf::from("/workspace/project");
    let mut browser = browser_with_loaded_directory_properties(path, 2);
    browser.properties.as_mut().unwrap().permission_update =
        FilePropertiesPermissionUpdate::ApplyingToEnclosedItems {
            permissions: FilePropertiesPermissions::from_mode(0o755),
        };

    let _toggle = browser.toggle_file_properties_permission(
        FilePropertiesPermissionClass::Owner,
        FilePropertiesPermissionAccess::Write,
    );
    let _enclosed = browser.apply_file_properties_permissions_to_enclosed_items();

    assert!(matches!(
        browser.properties.as_ref().unwrap().permission_update,
        FilePropertiesPermissionUpdate::ApplyingToEnclosedItems { .. }
    ));
}

#[test]
fn opening_new_properties_cancels_previous_load() {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    let old_cancel = CancellationToken::new();
    browser.properties = Some(FilePropertiesState::loading(
        properties_request(PathBuf::from("/workspace/old"), 1),
        old_cancel.clone(),
    ));
    browser.properties_load_generation = 1;

    let (_request, _cancel) = browser.next_file_properties_request(
        FilePropertiesTargetSet::single(PathBuf::from("/workspace/new")),
    );

    assert!(old_cancel.is_cancelled());
    assert_eq!(browser.properties_load_generation, 2);
}

#[test]
fn slow_lookups_fill_in_only_for_the_current_request() {
    let path = PathBuf::from("/workspace/photo.png");
    let mut browser = browser_with_loaded_properties(path.clone(), 2, image_snapshot(path.clone()));
    let rows = vec![bennu_preview::info_overlay::InfoRow {
        label: "Dimensions".to_owned(),
        value: "4 × 3".to_owned(),
    }];

    let _stale =
        browser.accept_file_properties_message(FilePropertiesMessage::DefaultApplicationLoaded(
            properties_request(path.clone(), 1),
            Ok(Some("Old Viewer".to_owned())),
        ));
    let _stale = browser.accept_file_properties_message(FilePropertiesMessage::MediaDetailsLoaded(
        properties_request(path.clone(), 1),
        Ok(rows.clone()),
    ));
    assert_eq!(
        loaded_file_details(&browser).default_application,
        FilePropertiesLookup::Pending
    );
    assert_eq!(
        loaded_file_details(&browser).media_details,
        Some(FilePropertiesLookup::Pending)
    );

    let _current =
        browser.accept_file_properties_message(FilePropertiesMessage::DefaultApplicationLoaded(
            properties_request(path.clone(), 2),
            Ok(Some("Viewer".to_owned())),
        ));
    let _current =
        browser.accept_file_properties_message(FilePropertiesMessage::MediaDetailsLoaded(
            properties_request(path, 2),
            Err("ffprobe failed".to_owned()),
        ));
    assert_eq!(
        loaded_file_details(&browser).default_application,
        FilePropertiesLookup::Ready(Some("Viewer".to_owned()))
    );
    assert_eq!(
        loaded_file_details(&browser).media_details,
        Some(FilePropertiesLookup::Failed("ffprobe failed".to_owned()))
    );
}

#[test]
fn folder_contents_never_turn_a_file_into_a_folder() {
    let path = PathBuf::from("/workspace/photo.png");
    let mut browser = browser_with_loaded_properties(path.clone(), 2, image_snapshot(path.clone()));

    let _command = browser.accept_file_properties_directory_contents(
        properties_request(path, 2),
        Ok(directory_contents(3, 2, 512)),
    );

    let snapshot = loaded_single_snapshot(&browser);
    assert!(matches!(
        snapshot.details,
        FilePropertiesKindDetails::File(_)
    ));
    assert_eq!(snapshot.size_bytes, 0);
}

fn browser_with_loaded_directory_properties(path: PathBuf, generation: u64) -> FileBrowser {
    let snapshot = directory_snapshot(path.clone());
    browser_with_loaded_properties(path, generation, snapshot)
}

fn browser_with_loaded_properties(
    path: PathBuf,
    generation: u64,
    snapshot: FilePropertiesSnapshot,
) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.properties = Some(FilePropertiesState {
        targets: FilePropertiesTargetSet::single(path),
        load_state: FilePropertiesLoadState::Loaded(FilePropertiesPresentation::Single(snapshot)),
        permission_update: FilePropertiesPermissionUpdate::Idle,
        load_generation: generation,
        load_cancel: CancellationToken::new(),
        unsettled_changes: None,
        folder_style_failure: None,
        icon_picker: None,
    });
    browser.properties_load_generation = generation;
    browser
}

fn properties_request(path: PathBuf, generation: u64) -> FilePropertiesRequest {
    FilePropertiesRequest {
        targets: FilePropertiesTargetSet::single(path),
        generation,
    }
}

fn loaded_single_snapshot(browser: &FileBrowser) -> &FilePropertiesSnapshot {
    let FilePropertiesLoadState::Loaded(FilePropertiesPresentation::Single(snapshot)) =
        &browser.properties.as_ref().unwrap().load_state
    else {
        panic!("single properties should remain loaded");
    };
    snapshot
}

fn directory_snapshot(path: PathBuf) -> FilePropertiesSnapshot {
    snapshot(
        path,
        FilePropertiesKindDetails::Directory(FilePropertiesDirectoryContentsState::Loading(None)),
    )
}

/// 刚读完的图片：打开方式和详细信息都还在读。
fn image_snapshot(path: PathBuf) -> FilePropertiesSnapshot {
    snapshot(
        path,
        FilePropertiesKindDetails::File(FilePropertiesFileDetails {
            mime_type: "image/png".to_owned(),
            description: Some("PNG image".to_owned()),
            default_application: FilePropertiesLookup::Pending,
            media_details: Some(FilePropertiesLookup::Pending),
        }),
    )
}

fn snapshot(path: PathBuf, details: FilePropertiesKindDetails) -> FilePropertiesSnapshot {
    FilePropertiesSnapshot {
        name: path.file_name().unwrap().to_os_string(),
        location: path.parent().unwrap().to_path_buf(),
        created: None,
        modified: None,
        accessed: None,
        changed: None,
        size_bytes: 0,
        disk_size_bytes: 0,
        details,
        owner: FilePropertiesOwner {
            user: "alice".to_owned(),
            group: "staff".to_owned(),
        },
        volume: Err("not measured".to_owned()),
        permissions: Some(FilePropertiesPermissions::from_mode(0o755)),
        tags: Ok(Vec::new()),
        folder_style: Ok(file_core::FolderStyle::default()),
    }
}

fn loaded_file_details(browser: &FileBrowser) -> &FilePropertiesFileDetails {
    let FilePropertiesKindDetails::File(file) = &loaded_single_snapshot(browser).details else {
        panic!("a file should stay a file");
    };
    file
}

fn aggregate_snapshot(target_count: usize) -> FilePropertiesAggregateSnapshot {
    FilePropertiesAggregateSnapshot {
        target_count,
        file_count: target_count,
        directory_count: 0,
        symlink_count: 0,
        other_count: 0,
        total_size_bytes: 0,
        total_disk_size_bytes: 0,
        recursive_contents: directory_contents(0, 0, 0),
        common_parent: Some(PathBuf::from("/workspace")),
        common_kind: Some(FileKind::File),
        common_created: None,
        common_modified: None,
        common_accessed: None,
        common_changed: None,
        permissions: Some(FilePropertiesPermissions::from_mode(0o644)),
        permission_baselines: Vec::new(),
    }
}

fn directory_contents(
    file_count: usize,
    directory_count: usize,
    total_size_bytes: u64,
) -> FilePropertiesDirectoryContents {
    FilePropertiesDirectoryContents {
        file_count,
        directory_count,
        total_size_bytes,
        total_disk_size_bytes: total_size_bytes,
        unreadable_entries: 0,
    }
}

fn discovered(path: &std::path::Path) -> file_core::DiscoveredDirectoryEntry {
    let metadata = std::fs::symlink_metadata(path).unwrap();
    let kind = if metadata.is_dir() {
        FileKind::Directory
    } else {
        FileKind::File
    };
    file_core::DiscoveredDirectoryEntry::with_complete_filesystem_metadata(
        path.to_path_buf(),
        path.file_name().unwrap().to_os_string(),
        kind,
        false,
        &metadata,
    )
}

fn disk_changed(
    browser: &mut FileBrowser,
    directory: &std::path::Path,
    changes: Vec<file_core::ResolvedEntryChange>,
) {
    drop(
        browser.accept_file_properties_message(FilePropertiesMessage::DiskChanged(
            file_core::DirectoryEntryChanges {
                directory: directory.to_path_buf(),
                changes,
            },
        )),
    );
}

fn settle(browser: &mut FileBrowser) {
    drop(browser.accept_file_properties_message(FilePropertiesMessage::ChangesSettled));
}

fn measured(total_size_bytes: u64) -> crate::model::FilePropertiesDirectoryContents {
    crate::model::FilePropertiesDirectoryContents {
        file_count: 1,
        directory_count: 0,
        total_size_bytes,
        total_disk_size_bytes: total_size_bytes,
        unreadable_entries: 0,
    }
}

/// 看着目标所在的文件夹；单个文件夹读出来以后还看着它自己。
#[test]
fn properties_watch_the_folders_of_their_targets_and_a_single_folder_itself() {
    let file = PathBuf::from("/w/a.txt");
    let browser = browser_with_loaded_properties(file.clone(), 1, image_snapshot(file));
    assert_eq!(
        browser.properties.as_ref().unwrap().watched_directories(),
        [PathBuf::from("/w")]
    );

    let folder = PathBuf::from("/w/dir");
    let browser = browser_with_loaded_directory_properties(folder.clone(), 1);
    assert_eq!(
        browser.properties.as_ref().unwrap().watched_directories(),
        [PathBuf::from("/w"), folder]
    );
}

/// 改了名跟着新名字走；变化停一会儿才重读，重读时上次的照样显示着。
#[test]
fn a_renamed_target_is_followed_and_read_again_once_changes_settle() {
    let temp = tempfile::tempdir().unwrap();
    let original = temp.path().join("a.png");
    let renamed = temp.path().join("b.png");
    std::fs::write(&renamed, b"x").unwrap();
    let mut browser =
        browser_with_loaded_properties(original.clone(), 1, image_snapshot(original.clone()));

    disk_changed(
        &mut browser,
        temp.path(),
        vec![file_core::ResolvedEntryChange::Renamed {
            from: original,
            to: discovered(&renamed),
        }],
    );
    let properties = browser.properties.as_ref().unwrap();
    assert_eq!(properties.targets, FilePropertiesTargetSet::single(renamed));
    assert_eq!(
        properties.unsettled_changes,
        Some(FilePropertiesReread::Item)
    );
    let generation = properties.load_generation;

    settle(&mut browser);
    let properties = browser.properties.as_ref().unwrap();
    assert_eq!(properties.unsettled_changes, None);
    assert_ne!(properties.load_generation, generation);
    assert!(matches!(
        properties.load_state,
        FilePropertiesLoadState::Loaded(_)
    ));
}

/// 同一个文件夹里别的东西变了不算；文件夹里面的东西变了要重量，攒着取大的。
#[test]
fn only_the_target_and_the_inside_of_a_single_folder_count() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("dir");
    std::fs::create_dir(&folder).unwrap();
    let neighbour = temp.path().join("other.txt");
    let inside = folder.join("new.txt");
    std::fs::write(&neighbour, b"x").unwrap();
    std::fs::write(&inside, b"x").unwrap();
    let mut browser = browser_with_loaded_directory_properties(folder.clone(), 1);
    let unsettled = |browser: &FileBrowser| browser.properties.as_ref().unwrap().unsettled_changes;

    disk_changed(
        &mut browser,
        temp.path(),
        vec![file_core::ResolvedEntryChange::Added(discovered(
            &neighbour,
        ))],
    );
    assert_eq!(unsettled(&browser), None);

    disk_changed(
        &mut browser,
        &folder,
        vec![file_core::ResolvedEntryChange::Added(discovered(&inside))],
    );
    assert_eq!(unsettled(&browser), Some(FilePropertiesReread::Contents));

    disk_changed(
        &mut browser,
        temp.path(),
        vec![file_core::ResolvedEntryChange::ContentChanged(discovered(
            &folder,
        ))],
    );
    assert_eq!(unsettled(&browser), Some(FilePropertiesReread::Contents));
}

/// 别的文件改名换上来（很多程序先写临时文件再换上去）：还是看着的那一项，内容变了。
#[test]
fn a_file_replaced_by_a_rename_is_read_again() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("notes.txt");
    std::fs::write(&file, b"x").unwrap();
    let mut browser = browser_with_loaded_properties(file.clone(), 1, image_snapshot(file.clone()));

    disk_changed(
        &mut browser,
        temp.path(),
        vec![file_core::ResolvedEntryChange::Renamed {
            from: temp.path().join("notes.txt.tmp"),
            to: discovered(&file),
        }],
    );

    let properties = browser.properties.as_ref().unwrap();
    assert_eq!(
        properties.unsettled_changes,
        Some(FilePropertiesReread::Item)
    );
    assert_eq!(properties.targets, FilePropertiesTargetSet::single(file));
}

/// 删掉了的拿掉；一个都不剩，属性窗口跟着关。
#[test]
fn removed_targets_leave_and_the_window_closes_when_none_is_left() {
    let first = PathBuf::from("/w/first");
    let second = PathBuf::from("/w/second");
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    let targets = FilePropertiesTargetSet::new(vec![first.clone(), second.clone()]).unwrap();
    drop(browser.open_file_properties_targets(targets));
    assert!(browser.properties.is_some());
    let removed = |path: &PathBuf| file_core::ResolvedEntryChange::Removed { path: path.clone() };

    disk_changed(
        &mut browser,
        std::path::Path::new("/w"),
        vec![removed(&first)],
    );
    assert_eq!(
        browser.properties.as_ref().unwrap().targets,
        FilePropertiesTargetSet::single(second.clone())
    );

    disk_changed(
        &mut browser,
        std::path::Path::new("/w"),
        vec![removed(&second)],
    );
    assert!(browser.properties.is_none());
}

/// 一批变化照先后算：换了名字的跟着走，名字空出来以后别人又用上的不是它。
#[test]
fn targets_follow_a_batch_of_renames_in_the_order_they_happened() {
    let folder = tempfile::tempdir().unwrap();
    let [first, second, passing, last] =
        ["first", "second", "passing", "last"].map(|name| folder.path().join(name));
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    let targets = FilePropertiesTargetSet::new(vec![first.clone(), second.clone()]).unwrap();
    drop(browser.open_file_properties_targets(targets));
    let renamed = |from: &PathBuf, to: &PathBuf| {
        std::fs::write(to, "x").unwrap();
        file_core::ResolvedEntryChange::Renamed {
            from: from.clone(),
            to: discovered(to),
        }
    };

    disk_changed(
        &mut browser,
        folder.path(),
        vec![
            renamed(&first, &passing),
            renamed(&passing, &last),
            file_core::ResolvedEntryChange::Removed { path: first },
            file_core::ResolvedEntryChange::Removed { path: second },
        ],
    );

    assert_eq!(
        browser.properties.as_ref().unwrap().targets,
        FilePropertiesTargetSet::single(last)
    );
}

/// 刷新全部重读、丢掉攒着的变化；权限还在写时刷新和攒着的重读都等它写完。
#[test]
fn refresh_reads_everything_again_but_waits_for_a_permission_write() {
    let path = PathBuf::from("/w/a.png");
    let mut browser = browser_with_loaded_properties(path.clone(), 1, image_snapshot(path));
    browser.properties.as_mut().unwrap().unsettled_changes = Some(FilePropertiesReread::Item);
    let generation = |browser: &FileBrowser| browser.properties.as_ref().unwrap().load_generation;

    let before = generation(&browser);
    drop(browser.accept_file_properties_message(FilePropertiesMessage::RefreshRequested));
    assert_ne!(generation(&browser), before);
    assert_eq!(browser.properties.as_ref().unwrap().unsettled_changes, None);
    assert!(matches!(
        browser.properties.as_ref().unwrap().load_state,
        FilePropertiesLoadState::Loaded(_)
    ));

    let properties = browser.properties.as_mut().unwrap();
    properties.permission_update = FilePropertiesPermissionUpdate::SavingCurrentItem {
        permissions: FilePropertiesPermissions::from_mode(0o644),
    };
    properties.unsettled_changes = Some(FilePropertiesReread::Item);
    let writing = generation(&browser);
    drop(browser.accept_file_properties_message(FilePropertiesMessage::RefreshRequested));
    settle(&mut browser);
    assert_eq!(generation(&browser), writing);
    assert_eq!(
        browser.properties.as_ref().unwrap().unsettled_changes,
        Some(FilePropertiesReread::Item)
    );
}

/// 重量文件夹时一直显示上次量好的，量到一半的数不往上放，量完整个换。
#[test]
fn a_folder_measured_again_keeps_its_last_size_until_done() {
    let path = PathBuf::from("/w/dir");
    let mut snapshot = directory_snapshot(path.clone());
    snapshot.details = FilePropertiesKindDetails::Directory(
        FilePropertiesDirectoryContentsState::Refreshing(measured(100)),
    );
    snapshot.size_bytes = 100;
    let mut browser = browser_with_loaded_properties(path.clone(), 7, snapshot);
    let request = properties_request(path, 7);

    drop(
        browser.accept_file_properties_message(FilePropertiesMessage::DirectoryContentsUpdated(
            request.clone(),
            measured(10),
        )),
    );
    assert_eq!(loaded_single_snapshot(&browser).size_bytes, 100);

    drop(
        browser.accept_file_properties_message(FilePropertiesMessage::DirectoryContentsLoaded(
            request,
            Ok(measured(150)),
        )),
    );
    let snapshot = loaded_single_snapshot(&browser);
    assert_eq!(snapshot.size_bytes, 150);
    assert!(matches!(
        snapshot.details,
        FilePropertiesKindDetails::Directory(FilePropertiesDirectoryContentsState::Loaded(_))
    ));
}

/// 属性窗口在前面时，刷新键刷新的是属性。
#[test]
fn the_refresh_key_in_the_properties_window_reads_them_again() {
    let _runtime = executor().enter();
    let path = PathBuf::from("/w/a.png");
    let mut browser = browser_with_loaded_properties(path.clone(), 1, image_snapshot(path));
    let refresh = crate::shortcuts::KeyPress::named(crate::shortcuts::NamedKey::Function(5));

    drop(browser.update(Message::SideWindowKey(
        crate::tondo_windows::SideWindow::Properties,
        refresh,
    )));

    assert_ne!(browser.properties.as_ref().unwrap().load_generation, 1);
}

/// 改了样式：写完的结果换进属性窗口里那个文件夹；改不了的原因留着显示，别的请求（换了目标、重读过）
/// 的迟到结果不理。
#[test]
fn a_written_folder_style_shows_in_the_properties_and_failures_are_explained() {
    let path = PathBuf::from("/workspace/album");
    let mut browser = browser_with_loaded_directory_properties(path.clone(), 4);
    let blue = file_core::FolderStyle {
        color: Some(file_core::TagColor::Blue),
        ..file_core::FolderStyle::default()
    };
    let report = file_core::FolderStyleChangeReport {
        changed: vec![(path.clone(), blue.clone())],
        failed: Vec::new(),
    };

    let _ =
        browser.accept_properties_folder_style(properties_request(path.clone(), 3), report.clone());
    assert!(loaded_single_snapshot(&browser)
        .folder_style
        .as_ref()
        .unwrap()
        .is_default());

    let _ = browser.accept_properties_folder_style(properties_request(path.clone(), 4), report);
    assert_eq!(
        loaded_single_snapshot(&browser)
            .folder_style
            .as_ref()
            .unwrap(),
        &blue
    );

    let failed = file_core::FolderStyleChangeReport {
        changed: Vec::new(),
        failed: vec![(path.clone(), file_core::AttributeAccessError::Unsupported)],
    };
    let _ = browser.accept_properties_folder_style(properties_request(path, 4), failed);
    assert_eq!(
        browser
            .properties
            .as_ref()
            .unwrap()
            .folder_style_failure
            .as_deref(),
        Some("This location can't store a folder style")
    );
}
