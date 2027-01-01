use std::path::{Path, PathBuf};

use file_core::{DirectoryEntry, EntryMetadata, FileKind, ScanWarning, TrashEntry, TrashScan};

use super::FileBrowser;
use crate::config;
use crate::model::{
    pane_session_from_live, BrowserLocation, BrowserPane, BrowserPaneId, BrowserPaneLayout,
    BrowserTab, BrowserViewMode, DirectoryCollectionPhase, LoadedTrash, Message, NavigationMode,
    SplitAxis,
};

fn pane_from_tab(pane_id: BrowserPaneId, tab: BrowserTab) -> BrowserPane {
    BrowserPane::new(pane_id, tab)
}

#[test]
fn file_operation_without_a_trash_tab_discards_the_cached_snapshot() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.trash_refresh.replace_snapshot(
        loaded(TrashScan {
            entries: Vec::new(),
            skipped: Vec::new(),
        })
        .snapshot,
    );

    drop(browser.refresh_trash_snapshot_after_change());

    assert!(browser.trash_refresh.snapshot().is_none());
}

/// 回收站可能变了（F5、切到回收站标签、文件操作做完、磁盘监视报来）时正在读的
/// 那次可能早于这个变化：不打断它，读完照常用上，再读一次。
#[test]
fn a_change_while_the_trash_is_being_read_is_read_again_after() {
    let changes: [(&str, fn(&mut FileBrowser) -> crate::task::Task<Message>); 4] = [
        ("visible panes", FileBrowser::reload_visible_panes),
        ("current", FileBrowser::reload_current),
        (
            "file operation",
            FileBrowser::reload_visible_panes_after_file_operation,
        ),
        ("watch event", |browser| {
            let watch_root = file_core::trash_bin::trash_watch_directories()
                .into_iter()
                .next()
                .expect("home trash watch root");
            browser.reload_observed_directory(observed_changes(&watch_root.join("info")))
        }),
    ];
    for (name, change) in changes {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        browser.tab_mut().location = BrowserLocation::Trash;
        let running = browser
            .trash_refresh
            .begin_if_idle()
            .expect("read already running");

        drop(change(&mut browser));

        assert!(!running.cancellation.is_cancelled(), "{name}");
        let trashed = PathBuf::from("/trash/files/report.txt");
        drop(browser.accept_trash_refresh_completion(
            running.generation,
            Ok(loaded(TrashScan {
                entries: vec![trash_entry(&trashed)],
                skipped: Vec::new(),
            })),
        ));
        assert_eq!(browser.tab().entries.len(), 1, "{name}");
        assert!(browser.trash_refresh.begin_if_idle().is_none(), "{name}");
    }
}

fn loaded(scan: TrashScan) -> LoadedTrash {
    LoadedTrash::build(scan, None)
}

fn trash_entry(path: &Path) -> TrashEntry {
    TrashEntry::from_historical_entry(
        path.to_path_buf(),
        PathBuf::from("/trash/info/report.txt.trashinfo"),
        PathBuf::from("/home/test/report.txt"),
        None,
        DirectoryEntry::new(
            path.to_path_buf(),
            FileKind::File,
            EntryMetadata::default(),
            false,
        ),
    )
}

#[test]
fn opening_trash_projects_the_cached_snapshot_without_a_loading_placeholder() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let trash_path = PathBuf::from("/trash/files/cached.txt");
    let entry = TrashEntry::from_historical_entry(
        trash_path.clone(),
        PathBuf::from("/trash/info/cached.txt.trashinfo"),
        PathBuf::from("/home/test/cached.txt"),
        None,
        DirectoryEntry::new(
            trash_path.clone(),
            FileKind::File,
            EntryMetadata::default(),
            false,
        ),
    );
    browser.trash_refresh.replace_snapshot(
        loaded(TrashScan {
            entries: vec![entry],
            skipped: Vec::new(),
        })
        .snapshot,
    );

    drop(browser.open_trash_view(NavigationMode::RecordHistory));

    assert_eq!(browser.tab().location, BrowserLocation::Trash);
    assert!(!browser.tab().directory_collection_phase.is_discovering());
    assert_eq!(browser.tab().entries.len(), 1);
    assert_eq!(browser.tab().entries[0].path(), trash_path);
}

#[test]
fn failed_refresh_keeps_the_last_valid_snapshot_and_its_local_warnings() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let first = browser
        .trash_refresh
        .begin_if_idle()
        .expect("initial refresh");
    drop(browser.accept_trash_refresh_completion(
        first.generation,
        Ok(loaded(TrashScan {
            entries: Vec::new(),
            skipped: vec![ScanWarning {
                path: PathBuf::from("/volume/.Trash-1000"),
                message: "permission denied".to_owned(),
            }],
        })),
    ));
    let second = browser.trash_refresh.begin_if_idle().expect("next refresh");

    drop(browser.accept_trash_refresh_completion(
        second.generation,
        Err("mount snapshot unavailable".to_owned()),
    ));

    let snapshot = browser.trash_refresh.snapshot().expect("valid snapshot");
    assert_eq!(snapshot.skipped.len(), 1);
    assert_eq!(
        browser.trash_refresh.last_error(),
        Some("mount snapshot unavailable")
    );
}

#[test]
fn completed_refresh_removes_unmounted_entries_and_selection_from_all_trash_panes() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let primary_id = BrowserPaneId::PRIMARY;
    let secondary_id = BrowserPaneId(1);
    let trashed_path = PathBuf::from("/volume/.Trash-1000/files/item.txt");
    let directory_entry = DirectoryEntry::new(
        trashed_path.clone(),
        FileKind::File,
        EntryMetadata::default(),
        false,
    );
    let trash_tab = |id| {
        let mut tab = BrowserTab::at(id, BrowserLocation::Trash);
        tab.entries = vec![directory_entry.clone()].into();
        tab.selected = Some(trashed_path.clone());
        tab.selected_paths.insert(trashed_path.clone());
        tab.selection_anchor = Some(trashed_path.clone());
        tab
    };
    let primary = pane_from_tab(primary_id, trash_tab(1));
    let secondary = pane_from_tab(secondary_id, trash_tab(2));
    browser.pane_layout = BrowserPaneLayout::Split {
        axis: SplitAxis::Horizontal,
        first: primary_id,
        second: secondary_id,
        active: primary_id,
        first_portion: 500,
    };
    browser.panes = vec![primary, secondary];
    browser.reset_active_pane_context();
    let request = browser.trash_refresh.begin_if_idle().unwrap();

    drop(browser.accept_trash_refresh_completion(
        request.generation,
        Ok(loaded(TrashScan {
            entries: Vec::new(),
            skipped: Vec::new(),
        })),
    ));

    for pane in &browser.panes {
        let tab = pane.tab();
        assert!(tab.entries.is_empty());
        assert!(tab.selected.is_none());
        assert!(tab.selected_paths.is_empty());
        assert!(tab.selection_anchor.is_none());
        assert!(!tab.directory_collection_phase.is_discovering());
    }
}

/// 全选着的时候别处又删了东西：回收站重读，原来选着的还选着，没了的去掉，新来的不选。
#[test]
fn what_is_chosen_in_the_trash_stays_chosen_when_it_is_read_again() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let path = |name: &str| PathBuf::from("/trash/files").join(name);
    let scan = |names: &[&str]| TrashScan {
        entries: names.iter().map(|name| trash_entry(&path(name))).collect(),
        skipped: Vec::new(),
    };
    let first = loaded(scan(&["a", "b", "c"]));
    let shown = first.snapshot.listing.clone();
    browser.trash_refresh.replace_snapshot(first.snapshot);
    drop(browser.open_trash_view(NavigationMode::RecordHistory));
    let tab = browser.tab_mut();
    tab.selected_paths.select_indices(&shown, 0..shown.len());
    let again = browser.trash_refresh.begin_if_idle();
    let generation = again.map_or(1, |request| request.generation);

    let read = LoadedTrash::build(scan(&["a", "c", "d"]), Some(&shown));
    drop(browser.accept_trash_refresh_completion(generation, Ok(read)));

    assert_eq!(browser.tab().entries.len(), 3);
    assert_eq!(browser.operation_targets().paths(), [path("a"), path("c")]);
}

#[test]
fn completed_refresh_survives_initiating_tab_close_and_updates_other_trash_pane() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let primary_id = BrowserPaneId::PRIMARY;
    let secondary_id = BrowserPaneId(1);
    let primary_trash = pane_from_tab(primary_id, BrowserTab::at(1, BrowserLocation::Trash));
    let mut secondary_tab = BrowserTab::at(2, BrowserLocation::Trash);
    let trashed_path = PathBuf::from("/trash/files/item.txt");
    secondary_tab.selected = Some(trashed_path.clone());
    secondary_tab.selected_paths.insert(trashed_path.clone());
    let secondary_trash = pane_from_tab(secondary_id, secondary_tab);
    browser.pane_layout = BrowserPaneLayout::Split {
        axis: SplitAxis::Horizontal,
        first: primary_id,
        second: secondary_id,
        active: primary_id,
        first_portion: 500,
    };
    browser.panes = vec![primary_trash, secondary_trash];
    browser.reset_active_pane_context();

    let request = browser
        .trash_refresh
        .begin_if_idle()
        .expect("initial trash refresh");

    let primary_directory = pane_from_tab(
        primary_id,
        BrowserTab::directory(3, PathBuf::from("/workspace")),
    );
    browser.panes[0] = primary_directory;
    browser.reset_active_pane_context();

    let entry = TrashEntry::from_historical_entry(
        trashed_path.clone(),
        PathBuf::from("/trash/info/item.txt.trashinfo"),
        PathBuf::from("/home/test/item.txt"),
        None,
        DirectoryEntry::new(
            trashed_path.clone(),
            FileKind::File,
            EntryMetadata::default(),
            false,
        ),
    );
    drop(browser.accept_trash_refresh_completion(
        request.generation,
        Ok(loaded(TrashScan {
            entries: vec![entry],
            skipped: Vec::new(),
        })),
    ));

    let secondary = browser.pane_by_id(secondary_id).expect("secondary pane");
    assert_eq!(secondary.tab().entries.len(), 1);
    assert_eq!(secondary.tab().selected.as_ref(), Some(&trashed_path));
    assert!(secondary.tab().selected_paths.contains(&trashed_path));
    assert_eq!(
        browser
            .trash_refresh
            .snapshot()
            .expect("global snapshot")
            .entries
            .len(),
        1
    );
}

#[test]
fn trash_watch_event_refreshes_snapshot_but_unrelated_paths_do_not() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Trash;
    let watch_root = file_core::trash_bin::trash_watch_directories()
        .into_iter()
        .next()
        .expect("home trash watch root");

    drop(browser.reload_observed_directory(observed_changes(&watch_root.join("info"))));
    assert!(browser.trash_refresh.begin_if_idle().is_none());

    drop(
        browser.reload_observed_directory(observed_changes(Path::new("/tmp/unrelated-directory"))),
    );
    assert!(browser.trash_refresh.begin_if_idle().is_none());
}

#[test]
fn trash_watch_event_during_batch_operation_defers_rescan_until_it_finishes() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Trash;
    let watch_root = file_core::trash_bin::trash_watch_directories()
        .into_iter()
        .next()
        .expect("home trash watch root");

    drop(browser.enqueue_file_operation(file_operations::QueuedFileOperation::EmptyTrash));

    // 批量任务运行中:watcher 事件只记脏,不发起重扫。
    drop(browser.reload_observed_directory(observed_changes(&watch_root.join("info"))));
    assert!(browser.trash_refresh.begin_if_idle().is_some());

    // 任务终结:统一补刷一次,重扫被占用。
    let task_id = browser
        .operation_queue
        .tasks()
        .iter()
        .find(|task| task.operation.changes_trash())
        .expect("queued trash operation")
        .id;
    drop(browser.finish_operation(
        task_id,
        file_operations::FileOperationCompletion::Succeeded(
            file_operations::FileOperationOutcome::NoHistory,
        ),
    ));
    assert!(browser.trash_refresh.begin_if_idle().is_none());
}

fn observed_changes(directory: &std::path::Path) -> file_core::DirectoryEntryChanges {
    file_core::DirectoryEntryChanges {
        directory: directory.to_path_buf(),
        changes: vec![file_core::ResolvedEntryChange::RescanRequired],
    }
}

fn browser_in_trash_with_entry() -> (FileBrowser, PathBuf) {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let trashed = PathBuf::from("/home/test/.local/share/Trash/files/report.txt");
    browser.tab_mut().location = BrowserLocation::Trash;
    browser.tab_mut().entries = vec![DirectoryEntry::new(
        trashed.clone(),
        FileKind::File,
        EntryMetadata::default(),
        false,
    )]
    .into();
    browser.tab_mut().directory_collection_phase = DirectoryCollectionPhase::Ready;
    (browser, trashed)
}

#[test]
fn the_trash_is_shown_as_a_list_when_columns_are_chosen() {
    let (mut browser, _) = browser_in_trash_with_entry();
    browser.tab_mut().choose_view_mode(BrowserViewMode::Columns);

    assert_eq!(browser.tab().view_mode(), BrowserViewMode::List);
    assert_eq!(browser.tab().chosen_view_mode(), BrowserViewMode::Columns);

    // 回到目录时，分栏这个选择还在。
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/home/test"));
    assert_eq!(browser.tab().view_mode(), BrowserViewMode::Columns);
}

#[test]
fn switching_between_list_and_columns_in_the_trash_keeps_the_choice() {
    let (mut browser, _) = browser_in_trash_with_entry();
    browser.tab_mut().choose_view_mode(BrowserViewMode::List);

    drop(browser.select_browser_view_mode(BrowserPaneId::PRIMARY, BrowserViewMode::Columns));

    assert_eq!(browser.tab().view_mode(), BrowserViewMode::List);
    assert_eq!(browser.tab().chosen_view_mode(), BrowserViewMode::Columns);
    let saved = pane_session_from_live(browser.pane());
    assert_eq!(saved.tabs[0].view_mode, BrowserViewMode::Columns);
    assert_eq!(saved.tabs[0].location, BrowserLocation::Trash);
}

#[test]
fn the_trash_address_bar_cannot_be_edited() {
    let (mut browser, _) = browser_in_trash_with_entry();

    drop(browser.begin_address_editing(BrowserPaneId::PRIMARY));

    assert!(browser.address_editing.is_none());
}

/// 清空之前先看一眼：有东西才问，空着、看不了都只说一声；没点确认什么都不删。
#[test]
fn emptying_asks_only_when_there_is_something_and_says_why_otherwise() {
    let unreadable = "denied".to_owned();
    for (found, asks, says) in [
        (Ok(true), true, None),
        (Ok(false), false, Some(tr!("Trash is empty"))),
        (Err(unreadable.clone()), false, Some(unreadable)),
    ] {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        drop(browser.update(Message::TrashCheckedForEmptying(found)));
        assert_eq!(browser.modal().is_some(), asks);
        assert_eq!(browser.current_error(), says.as_deref());
        assert!(browser.operation_queue.tasks().is_empty());

        drop(browser.update(Message::DestructiveActionConfirmed));
        assert_eq!(browser.operation_queue.tasks().len(), usize::from(asks));
    }
}
