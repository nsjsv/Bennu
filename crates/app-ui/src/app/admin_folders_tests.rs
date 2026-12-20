use std::os::unix::fs::PermissionsExt;

use desktop_linux::{AdminEntry, AdminEntryKind, FileAccessError};
use file_core::ScanOptions;

use super::*;
use crate::config;
use crate::model::{
    BrowserViewMode, ClipboardBatch, DirectoryOrderPhase, ExpandedDirectory,
    ExpandedDirectoryStatus, FileMenuPlace, HistoryEntry, LandingFolder, PendingOperation,
    ReadFailureReason, TransferConflictMode, TransferSources,
};
use desktop_linux::FileAccess;
use file_operations::{AdministratorTransferKind, QueuedFileOperation, TransferAccess};

fn admin_entry(name: &str, kind: AdminEntryKind) -> AdminEntry {
    AdminEntry {
        name: name.into(),
        kind,
        is_symlink: kind == AdminEntryKind::BrokenSymlink,
        size: 4,
        modified: None,
        mode: Some(0o100644),
        owner: Some("root".to_owned()),
        group: Some("root".to_owned()),
    }
}

/// 活动窗格正在读的那次管理员列表的结果回来了。
fn listed(browser: &mut FileBrowser, result: Result<Vec<DirectoryEntry>, FileAccessError>) {
    let pane = browser.pane();
    let directory = pane
        .tab()
        .location
        .administrator_directory()
        .expect("browsing as administrator")
        .to_path_buf();
    let request = DirectoryLoadRequest {
        pane_id: pane.id,
        path: directory,
        generation: pane.directory_load_generation,
    };
    drop(
        browser.update(Message::AdminFolder(AdminFolderMessage::Listed(
            request, result,
        ))),
    );
}

fn opened(directory: &str) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/srv"));
    drop(
        browser.update(Message::AdminFolder(AdminFolderMessage::Opened(
            PathBuf::from(directory),
        ))),
    );
    browser
}

fn entries_of(directory: &str) -> Vec<DirectoryEntry> {
    listed_entries(
        Path::new(directory),
        vec![
            admin_entry("secret.txt", AdminEntryKind::File),
            admin_entry("sub", AdminEntryKind::Directory),
        ],
        &ScanOptions::default(),
    )
}

fn asked(directory: &str, reason: ReadFailureReason) -> Option<AdminOpenPrompt> {
    Some(AdminOpenPrompt {
        directory: PathBuf::from(directory),
        reason,
    })
}

#[test]
fn a_folder_already_known_to_be_locked_asks_without_leaving_the_columns() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().choose_view_mode(BrowserViewMode::Columns);
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/srv"));
    let locked = PathBuf::from("/srv/locked");
    browser.set_entries(
        vec![DirectoryEntry::new(
            locked.clone(),
            FileKind::Directory,
            EntryMetadata::default(),
            false,
        )]
        .into(),
    );
    browser.tab_mut().expanded_directories.insert(
        locked.clone(),
        ExpandedDirectory {
            entries: empty_directory_entry_snapshot(),
            listing_source: None,
            status: ExpandedDirectoryStatus::AccessDenied,
            is_expanded: true,
            is_collapsing: false,
            animation_progress: 1.0,
            load_generation: 1,
            load_context: None,
            load_cancel: None,
            directory_order_phase: DirectoryOrderPhase::Ready {
                field: file_core::SortField::Name,
                direction: file_core::SortDirection::Ascending,
            },
        },
    );

    drop(browser.activate_path(locked.clone()));

    assert_eq!(
        browser.admin_open_prompt,
        asked("/srv/locked", ReadFailureReason::PermissionDenied)
    );
    assert_eq!(
        browser.tab().location,
        BrowserLocation::Directory(PathBuf::from("/srv"))
    );
    assert!(browser.tab().expanded_directories.contains_key(&locked));
}

#[test]
fn a_listing_for_an_earlier_visit_is_ignored() {
    let mut browser = opened("/srv/locked");
    let stale = DirectoryLoadRequest {
        pane_id: browser.active_pane_id(),
        path: PathBuf::from("/srv/locked"),
        generation: browser.pane().directory_load_generation,
    };
    drop(browser.update(Message::Toolbar(
        crate::app::toolbar::ToolbarMessage::Pressed(crate::shortcuts::ShortcutTarget::Builtin(
            crate::shortcuts::ShortcutAction::NavigateUp,
        )),
    )));
    drop(
        browser.update(Message::AdminFolder(AdminFolderMessage::Listed(
            stale,
            Ok(entries_of("/srv/locked")),
        ))),
    );
    assert!(browser.tab().entries.is_empty());
}

#[test]
fn folders_inside_stay_administrator_and_back_and_up_follow() {
    let mut browser = opened("/srv/locked");
    listed(&mut browser, Ok(entries_of("/srv/locked")));

    drop(browser.activate_path(PathBuf::from("/srv/locked/sub")));
    assert_eq!(
        browser.tab().location,
        BrowserLocation::Administrator(PathBuf::from("/srv/locked/sub"))
    );
    assert_eq!(
        browser.tab().back_stack.last(),
        Some(&HistoryEntry::Administrator(PathBuf::from("/srv/locked")))
    );

    drop(browser.navigate_back());
    assert_eq!(
        browser.tab().location,
        BrowserLocation::Administrator(PathBuf::from("/srv/locked"))
    );
    drop(browser.update(Message::Toolbar(
        crate::app::toolbar::ToolbarMessage::Pressed(crate::shortcuts::ShortcutTarget::Builtin(
            crate::shortcuts::ShortcutAction::NavigateUp,
        )),
    )));
    assert_eq!(
        browser.tab().location,
        BrowserLocation::Administrator(PathBuf::from("/srv"))
    );

    drop(
        browser.update(Message::AdminFolder(AdminFolderMessage::Left(
            PathBuf::from("/srv"),
        ))),
    );
    assert_eq!(
        browser.tab().location,
        BrowserLocation::Directory(PathBuf::from("/srv"))
    );
}

#[test]
fn entries_inside_are_never_read_by_path_behind_the_users_back() {
    let mut browser = opened("/srv/locked");
    listed(&mut browser, Ok(entries_of("/srv/locked")));

    assert!(browser.is_seen_as_administrator(Path::new("/srv/locked/secret.txt")));
    assert!(!browser.is_seen_as_administrator(Path::new("/srv/other.txt")));
    assert!(!browser.tab().location.counts_folder_items());
    let menu = browser.entry_menu_state(
        PathBuf::from("/srv/locked/secret.txt"),
        bennu_ui_types::Point::ORIGIN,
    );
    assert_eq!(menu.place, FileMenuPlace::Administrator);
}

#[test]
fn hidden_entries_follow_the_setting_and_broken_links_are_marked() {
    let entries = listed_entries(
        Path::new("/root"),
        vec![
            admin_entry("b.txt", AdminEntryKind::File),
            admin_entry(".bashrc", AdminEntryKind::File),
            admin_entry("dangling", AdminEntryKind::BrokenSymlink),
            admin_entry("a", AdminEntryKind::Directory),
            AdminEntry {
                is_symlink: true,
                ..admin_entry("linked", AdminEntryKind::Directory)
            },
        ],
        &ScanOptions::default(),
    );
    let names = entries
        .iter()
        .map(|entry| entry.path().to_path_buf())
        .collect::<Vec<_>>();
    // 链接和普通浏览一样按链接本身排（在文件里），指向什么另记。
    assert_eq!(
        names,
        ["/root/a", "/root/b.txt", "/root/dangling", "/root/linked"].map(PathBuf::from)
    );
    let dangling = &entries[2];
    assert_eq!(dangling.kind(), FileKind::Symlink);
    assert!(dangling.is_broken_symlink());
    assert_eq!(dangling.metadata().owner_name.as_deref(), Some("root"));
    let linked = &entries[3];
    assert_eq!(linked.kind(), FileKind::Symlink);
    assert_eq!(linked.followed_kind(), FileKind::Directory);
}

#[test]
fn only_folders_the_user_cannot_enter_offer_opening_as_administrator() {
    let temp = tempfile::tempdir().unwrap();
    let locked = temp.path().join("locked");
    let open = temp.path().join("open");
    std::fs::create_dir(&locked).unwrap();
    std::fs::create_dir(&open).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(temp.path().to_path_buf());
    let folder = |path: &Path| {
        DirectoryEntry::new(
            path.to_path_buf(),
            FileKind::Directory,
            EntryMetadata::default(),
            false,
        )
    };
    browser.set_entries(vec![folder(&locked), folder(&open)].into());

    let offers = |browser: &FileBrowser, path: &Path| {
        browser
            .entry_menu_state(path.to_path_buf(), bennu_ui_types::Point::ORIGIN)
            .selection
            .can_open_as_administrator
    };
    let locked_offers = offers(&browser, &locked);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(locked_offers);
    assert!(!offers(&browser, &open));
}

#[test]
fn copying_inside_an_administrator_folder_remembers_how_to_read_the_files() {
    let mut browser = opened("/srv/locked");
    listed(&mut browser, Ok(entries_of("/srv/locked")));
    browser.select_path(PathBuf::from("/srv/locked/secret.txt"));

    drop(browser.copy_selected());

    assert!(matches!(
        browser.clipboard_batch.as_ref().map(ClipboardBatch::operation),
        Some(PendingOperation::Copy(TransferSources { paths, access: FileAccess::Administrator }))
            if paths == &vec![PathBuf::from("/srv/locked/secret.txt")]
    ));
    // 粘贴目标：以管理员身份看着的文件夹以管理员身份往里放。
    assert_eq!(
        browser.paste_target(),
        Some(LandingFolder {
            directory: PathBuf::from("/srv/locked"),
            access: FileAccess::Administrator,
        })
    );
}

#[test]
fn merging_into_an_administrator_folder_is_left_to_the_transfer() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let source = PathBuf::from("/home/me/photos");
    let target = PathBuf::from("/srv/locked/photos");
    let folder = file_core::TransferConflictMetadata {
        is_directory: true,
        len: 0,
        modified: None,
    };
    let access = TransferAccess {
        sources: FileAccess::Own,
        targets: FileAccess::Administrator,
    };
    drop(browser.update(Message::TransferConflictsChecked {
        mode: TransferConflictMode::Copy,
        access,
        transfers: vec![file_operations::QueuedTransfer::new(
            source.clone(),
            target.clone(),
        )],
        conflicts: Ok(vec![file_core::TransferConflictItem {
            source,
            target,
            source_metadata: folder.clone(),
            target_metadata: folder,
        }]),
    }));
    assert!(browser.transfer_conflict.is_some());

    drop(browser.resolve_transfer_conflict_choice(crate::model::TransferConflictChoice::Merge));

    assert!(browser.transfer_conflict.is_none());
    let Some(QueuedFileOperation::AdministratorTransfer { transfers, .. }) = browser
        .operation_queue
        .tasks()
        .last()
        .map(|task| &task.operation)
    else {
        panic!("queued as an administrator transfer");
    };
    assert_eq!(
        transfers[0].conflict_strategy,
        file_core::TransferConflictStrategy::Merge
    );
}

#[test]
fn the_administrator_menus_offer_copy_cut_and_paste() {
    let mut browser = opened("/srv/locked");
    listed(&mut browser, Ok(entries_of("/srv/locked")));
    let entry = browser.entry_menu_state(
        PathBuf::from("/srv/locked/secret.txt"),
        bennu_ui_types::Point::ORIGIN,
    );
    let blank =
        browser.blank_menu_state(PathBuf::from("/srv/locked"), bennu_ui_types::Point::ORIGIN);
    assert_eq!(entry.place, FileMenuPlace::Administrator);
    assert_eq!(blank.place, FileMenuPlace::Administrator);
}

fn last_queued(browser: &FileBrowser) -> Option<&QueuedFileOperation> {
    browser
        .operation_queue
        .tasks()
        .last()
        .map(|task| &task.operation)
}

#[test]
fn new_folders_and_files_in_an_administrator_folder_are_made_as_administrator() {
    use file_operations::AdministratorChange;
    let mut browser = opened("/srv/locked");
    listed(&mut browser, Ok(entries_of("/srv/locked")));

    drop(browser.update(Message::CreateDirectory(PathBuf::from("/srv/locked"))));
    assert!(matches!(
        last_queued(&browser),
        Some(QueuedFileOperation::AdministratorChange(
            AdministratorChange::CreateDirectory { parent }
        )) if parent == Path::new("/srv/locked")
    ));
    drop(browser.update(Message::CreateEmptyFile(PathBuf::from("/srv/locked"))));
    assert!(matches!(
        last_queued(&browser),
        Some(QueuedFileOperation::AdministratorChange(
            AdministratorChange::CreateEmptyFile { parent, .. }
        )) if parent == Path::new("/srv/locked")
    ));
    // 快捷键的落点就是这个文件夹。
    assert_eq!(
        browser.keyboard_creation_directory(),
        Some(PathBuf::from("/srv/locked"))
    );
}

#[test]
fn renaming_and_deleting_in_an_administrator_folder_go_through_gvfs() {
    use file_operations::AdministratorChange;
    let mut browser = opened("/srv/locked");
    listed(&mut browser, Ok(entries_of("/srv/locked")));
    let secret = PathBuf::from("/srv/locked/secret.txt");

    drop(browser.begin_rename(secret.clone()));
    browser.rename_input = "renamed.txt".to_owned();
    drop(browser.commit_rename());
    assert!(matches!(
        last_queued(&browser),
        Some(QueuedFileOperation::AdministratorChange(
            AdministratorChange::Rename { path, new_name }
        )) if *path == secret && new_name == "renamed.txt"
    ));

    // 删除：没有回收站，先问，确认了才删。
    browser.select_path(secret.clone());
    let queued_before = browser.operation_queue.tasks().len();
    drop(browser.trash_selected());
    assert!(matches!(
        &browser.destructive_action_confirmation,
        Some(crate::model::DestructiveActionConfirmation::DeleteAsAdministrator { paths })
            if *paths == vec![secret.clone()]
    ));
    assert_eq!(browser.operation_queue.tasks().len(), queued_before);
    drop(browser.confirm_destructive_action());
    assert!(matches!(
        last_queued(&browser),
        Some(QueuedFileOperation::AdministratorChange(AdministratorChange::Delete { paths }))
            if *paths == vec![secret]
    ));
}

#[test]
fn what_was_made_as_administrator_is_not_undone_by_path() {
    use file_operations::FileOperationOutcome;
    for outcome in [
        FileOperationOutcome::AdministratorCreated {
            path: PathBuf::from("/srv/locked/New Folder"),
        },
        FileOperationOutcome::AdministratorRenamed {
            from: PathBuf::from("/srv/locked/a"),
            to: PathBuf::from("/srv/locked/b"),
        },
    ] {
        let mut history = crate::operation_history::FileOperationHistory::new();
        history.record_action(&[outcome]);
        assert!(history.undo_summaries().is_empty());
    }
}

#[test]
fn duplicating_in_an_administrator_folder_copies_beside_the_original_as_administrator() {
    let mut browser = opened("/srv/locked");
    listed(&mut browser, Ok(entries_of("/srv/locked")));
    browser.select_path(PathBuf::from("/srv/locked/secret.txt"));

    drop(browser.duplicate_selected());

    assert!(matches!(
        last_queued(&browser),
        Some(QueuedFileOperation::AdministratorTransfer {
            kind: AdministratorTransferKind::Copy,
            transfers,
            ..
        }) if transfers[0].conflict_strategy == file_core::TransferConflictStrategy::KeepBoth
            && transfers[0].target.parent() == Some(Path::new("/srv/locked"))
    ));
}
