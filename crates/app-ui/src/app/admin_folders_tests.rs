use std::os::unix::fs::PermissionsExt;

use desktop_linux::{AdminAccessError, AdminEntry, AdminEntryKind};
use file_core::ScanOptions;

use super::*;
use crate::app::global_error::{recorded_global_error_count, reset_recorded_global_errors};
use crate::config;
use crate::model::{DirectoryLoadFailure, FileMenuPlace, HistoryEntry, ReadFailureReason};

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
fn listed(browser: &mut FileBrowser, result: Result<Vec<DirectoryEntry>, AdminAccessError>) {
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
    listed(&mut browser, Err(AdminAccessError::NotAuthorized));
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
