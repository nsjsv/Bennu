use std::os::unix::fs::PermissionsExt;

use desktop_linux::{AdminEntry, AdminEntryKind, FileAccessError};
use file_core::ScanOptions;

use super::*;
use crate::app::global_error::{recorded_global_error_count, reset_recorded_global_errors};
use crate::config;
use crate::model::{
    DirectoryLoadFailure, FileMenuPlace, HistoryEntry, LandingFolder, PendingOperation,
    ReadFailureReason, TransferConflictMode, TransferSources,
};
use desktop_linux::FileAccess;
use file_operations::{AdministratorTransferKind, QueuedFileOperation, TransferAccess};
use iced::futures::StreamExt;
use iced_runtime::Action;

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

#[test]
fn a_folder_the_user_cannot_read_explains_itself_instead_of_raising_an_error() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let locked = PathBuf::from("/srv/locked");
    browser.tab_mut().location = BrowserLocation::Directory(locked.clone());
    browser.pane_mut().directory_load_generation = 3;
    reset_recorded_global_errors();

    drop(browser.accept_directory_load_failure(
        DirectoryLoadRequest {
            pane_id: BrowserPaneId::PRIMARY,
            path: locked.clone(),
            generation: 3,
        },
        DirectoryLoadFailure::AccessDenied,
    ));

    assert_eq!(
        browser.tab().read_failure_here(),
        Some(&ReadFailureReason::PermissionDenied)
    );
    assert_eq!(recorded_global_error_count(), 0);
    // 换了位置就不是这里的了。
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/srv"));
    assert_eq!(browser.tab().read_failure_here(), None);
}

#[test]
fn opening_as_administrator_lists_through_the_admin_backend() {
    let mut browser = opened("/srv/locked");
    assert_eq!(
        browser.tab().location,
        BrowserLocation::Administrator(PathBuf::from("/srv/locked"))
    );
    assert!(browser.tab().directory_collection_phase.is_discovering());

    listed(&mut browser, Ok(entries_of("/srv/locked")));

    assert_eq!(browser.tab().entries.len(), 2);
    assert_eq!(browser.tab().read_failure_here(), None);
    assert_eq!(
        browser.tab().directory_collection_phase,
        DirectoryCollectionPhase::Ready
    );
}

#[test]
fn a_refused_prompt_can_be_tried_again() {
    let mut browser = opened("/srv/locked");
    listed(&mut browser, Err(FileAccessError::NotAuthorized));
    assert_eq!(
        browser.tab().read_failure_here(),
        Some(&ReadFailureReason::NotAuthorized)
    );

    drop(
        browser.update(Message::AdminFolder(AdminFolderMessage::Opened(
            PathBuf::from("/srv/locked"),
        ))),
    );

    assert_eq!(browser.tab().read_failure_here(), None);
    assert!(browser.tab().directory_collection_phase.is_discovering());
    assert!(
        browser.tab().back_stack.len() == 1,
        "trying again is not another step back"
    );
}

#[test]
fn a_listing_for_an_earlier_visit_is_ignored() {
    let mut browser = opened("/srv/locked");
    let stale = DirectoryLoadRequest {
        pane_id: browser.active_pane_id(),
        path: PathBuf::from("/srv/locked"),
        generation: browser.pane().directory_load_generation,
    };
    drop(browser.update(Message::PaneUp(browser.active_pane_id())));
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

    drop(browser.update(Message::Back));
    assert_eq!(
        browser.tab().location,
        BrowserLocation::Administrator(PathBuf::from("/srv/locked"))
    );
    drop(browser.update(Message::PaneUp(browser.active_pane_id())));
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
    let menu =
        browser.entry_menu_state(PathBuf::from("/srv/locked/secret.txt"), iced::Point::ORIGIN);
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
        ],
        &ScanOptions::default(),
    );
    let names = entries
        .iter()
        .map(|entry| entry.path().to_path_buf())
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        ["/root/a", "/root/b.txt", "/root/dangling"].map(PathBuf::from)
    );
    let dangling = &entries[2];
    assert!(dangling.is_symlink() && dangling.is_broken_symlink());
    assert_eq!(dangling.metadata().owner_name.as_deref(), Some("root"));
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
            false,
            false,
        )
    };
    browser.set_entries(vec![folder(&locked), folder(&open)].into());

    let offers = |browser: &FileBrowser, path: &Path| {
        browser
            .entry_menu_state(path.to_path_buf(), iced::Point::ORIGIN)
            .selection
            .can_open_as_administrator
    };
    let locked_offers = offers(&browser, &locked);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(locked_offers);
    assert!(!offers(&browser, &open));
}

/// 跑落地返回的命令，拿到冲突检查回来的那条（检查本身在测试里经 GIO 会失败，不要紧：
/// 要看的是带着什么身份、哪些传输去查）。
async fn checked_transfers(
    task: Task<Message>,
) -> (
    TransferConflictMode,
    TransferAccess,
    Vec<file_operations::QueuedTransfer>,
) {
    let mut stream = iced_runtime::task::into_stream(task).expect("a conflict check");
    while let Some(action) = stream.next().await {
        if let Action::Output(Message::TransferConflictsChecked {
            mode,
            access,
            transfers,
            ..
        }) = action
        {
            return (mode, access, transfers);
        }
    }
    panic!("expected a conflict check");
}

#[test]
fn copying_inside_an_administrator_folder_remembers_how_to_read_the_files() {
    let mut browser = opened("/srv/locked");
    listed(&mut browser, Ok(entries_of("/srv/locked")));
    browser.select_path(PathBuf::from("/srv/locked/secret.txt"));

    drop(browser.copy_selected());

    assert!(matches!(
        &browser.pending_operation,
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

#[tokio::test(flavor = "multi_thread")]
async fn pasting_across_the_administrator_boundary_checks_and_queues_through_gvfs() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let copied_out = browser
        .land_operation_in(
            LandingFolder::own(PathBuf::from("/home/me")),
            PendingOperation::Copy(TransferSources {
                paths: vec![PathBuf::from("/srv/locked/secret.txt")],
                access: FileAccess::Administrator,
            }),
        )
        .expect("lands");
    let (mode, access, transfers) = checked_transfers(copied_out).await;
    assert_eq!(mode, TransferConflictMode::Copy);
    assert_eq!(
        access,
        TransferAccess {
            sources: FileAccess::Administrator,
            targets: FileAccess::Own,
        }
    );
    assert_eq!(transfers[0].target, PathBuf::from("/home/me/secret.txt"));

    // 没有冲突就入队成以管理员身份的移动。
    let moved_in = TransferAccess {
        sources: FileAccess::Own,
        targets: FileAccess::Administrator,
    };
    drop(browser.update(Message::TransferConflictsChecked {
        mode: TransferConflictMode::Move,
        access: moved_in,
        transfers: transfers.clone(),
        conflicts: Ok(Vec::new()),
    }));
    assert!(matches!(
        browser.operation_queue.tasks().last().map(|task| &task.operation),
        Some(QueuedFileOperation::AdministratorTransfer {
            kind: AdministratorTransferKind::Move,
            access,
            ..
        }) if *access == moved_in
    ));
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
    let entry =
        browser.entry_menu_state(PathBuf::from("/srv/locked/secret.txt"), iced::Point::ORIGIN);
    let blank = browser.blank_menu_state(PathBuf::from("/srv/locked"), iced::Point::ORIGIN);
    assert_eq!(entry.place, FileMenuPlace::Administrator);
    assert_eq!(blank.place, FileMenuPlace::Administrator);
}

#[test]
fn files_dragged_out_of_an_administrator_folder_are_read_as_administrator() {
    let mut browser = opened("/srv/locked");
    listed(&mut browser, Ok(entries_of("/srv/locked")));
    let drag = crate::model::FileDragState {
        gesture_id: crate::model::FileDragGestureId(1),
        source_pane_id: browser.active_pane_id(),
        source_tab_id: browser.active_tab_id(),
        pressed_path: PathBuf::from("/srv/locked/secret.txt"),
        sources: vec![PathBuf::from("/srv/locked/secret.txt")],
        bookmark_source: None,
        stationary_action: crate::model::FileDragStationaryAction::SelectionOnly,
        phase: crate::model::FileDragPhase::Dragging,
        native_dnd: crate::model::FileDragNativeDndState::NotRequested,
        column_directories_snapshot: Vec::new(),
        press_origin: iced::Point::ORIGIN,
        preview_entries: Vec::new(),
        wayland_drag_icon: None,
    };
    assert_eq!(
        browser.file_drag_source_access(&drag),
        FileAccess::Administrator
    );
    // 拖出去给别的程序没用（它们读不到）：只在窗口里拖。
    assert!(matches!(
        browser.request_wayland_file_drag(drag.sources.clone()),
        crate::app::wayland_dnd::WaylandFileDragRequest::Unavailable
    ));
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
