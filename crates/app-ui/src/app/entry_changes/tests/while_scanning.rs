//! 正在读文件夹时来的变化：读完再补上，换了一次新的读就不要了。

use std::path::Path;

use file_core::{DirectoryDiscovery, ResolvedEntryChange};

use crate::app::task_driving_tests::drive;
use crate::app::FileBrowser;
use crate::config;
use crate::model::{
    BrowserLocation, BrowserPaneId, DirectoryCollectionPhase, DirectoryLoadRequest,
    ExpandedDirectoryStatus, PrebuiltDirectoryDiscovery,
};

use super::{
    added, discovery_for, entry_paths, expanded_loaded, pane_entry_names, removed,
    split_browser_with_panes,
};

/// 让当前目录开始一次扫描，并取得「启动那一刻」的磁盘快照。
async fn start_current_scan(
    browser: &mut FileBrowser,
    directory: &Path,
) -> (DirectoryLoadRequest, DirectoryDiscovery) {
    browser.tab_mut().location = BrowserLocation::Directory(directory.to_path_buf());
    browser.tab_mut().directory_collection_phase = DirectoryCollectionPhase::Discovering;
    let request = browser.next_directory_load_request(directory.to_path_buf());
    (request, discovery_for(directory).await)
}

#[tokio::test]
async fn changes_during_a_scan_are_applied_after_it_lands() {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::write(workspace.path().join("a.txt"), b"a").unwrap();
    std::fs::write(workspace.path().join("b.txt"), b"b").unwrap();
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let (request, snapshot) = start_current_scan(&mut browser, workspace.path()).await;

    std::fs::write(workspace.path().join("c.txt"), b"c").unwrap();
    std::fs::remove_file(workspace.path().join("a.txt")).unwrap();
    let added_c = added(workspace.path().join("c.txt"));
    assert!(browser
        .apply_entry_changes(workspace.path(), &[added_c])
        .is_some());
    assert!(browser
        .apply_entry_changes(workspace.path(), &[removed(workspace.path().join("a.txt"))])
        .is_some());
    // 扫描没落地之前，增量不碰列表。
    assert!(entry_paths(&browser).is_empty());

    drop(browser.accept_directory_discovery(request, PrebuiltDirectoryDiscovery::build(snapshot)));

    assert_eq!(entry_paths(&browser), vec!["b.txt", "c.txt"]);
    assert!(browser.tab().pending_changes.is_empty());
}

#[tokio::test]
async fn queued_changes_replay_in_arrival_order() {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::write(workspace.path().join("a.txt"), b"a").unwrap();
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let (request, snapshot) = start_current_scan(&mut browser, workspace.path()).await;

    // 先出现再消失：反过来重放会留下 c.txt。
    let c = workspace.path().join("c.txt");
    std::fs::write(&c, b"c").unwrap();
    drop(browser.apply_entry_changes(workspace.path(), &[added(c.clone())]));
    std::fs::remove_file(&c).unwrap();
    drop(browser.apply_entry_changes(workspace.path(), &[removed(c)]));

    drop(browser.accept_directory_discovery(request, PrebuiltDirectoryDiscovery::build(snapshot)));

    assert_eq!(entry_paths(&browser), vec!["a.txt"]);
}

/// 几窗变化排在一起，同一个路径可以先没了又有。
#[tokio::test]
async fn a_file_deleted_and_created_again_during_a_scan_stays_listed() {
    let workspace = tempfile::tempdir().unwrap();
    let a = workspace.path().join("a.txt");
    std::fs::write(&a, b"a").unwrap();
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let (request, snapshot) = start_current_scan(&mut browser, workspace.path()).await;

    drop(browser.apply_entry_changes(workspace.path(), &[removed(a.clone())]));
    drop(browser.apply_entry_changes(workspace.path(), &[added(a)]));
    drop(browser.accept_directory_discovery(request, PrebuiltDirectoryDiscovery::build(snapshot)));

    assert_eq!(entry_paths(&browser), vec!["a.txt"]);
}

#[tokio::test]
async fn rescan_required_during_a_scan_still_falls_back_to_full_reload() {
    let workspace = tempfile::tempdir().unwrap();
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let _scan = start_current_scan(&mut browser, workspace.path()).await;

    assert!(browser
        .apply_entry_changes(workspace.path(), &[ResolvedEntryChange::RescanRequired])
        .is_none());
}

#[tokio::test]
async fn a_newer_scan_discards_changes_queued_for_the_older_one() {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::write(workspace.path().join("a.txt"), b"a").unwrap();
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let _superseded = start_current_scan(&mut browser, workspace.path()).await;
    let c = workspace.path().join("c.txt");
    std::fs::write(&c, b"c").unwrap();
    drop(browser.apply_entry_changes(workspace.path(), &[added(c.clone())]));

    // c.txt 在第二次扫描启动前已经没了：第二次扫描读到的磁盘早于旧队列
    // 里的事件之后，重放旧事件会把已删除的文件重新变出来。
    std::fs::remove_file(&c).unwrap();
    let (request, snapshot) = start_current_scan(&mut browser, workspace.path()).await;
    drop(browser.accept_directory_discovery(request, PrebuiltDirectoryDiscovery::build(snapshot)));

    assert_eq!(entry_paths(&browser), vec!["a.txt"]);
    assert!(browser.tab().pending_changes.is_empty());
}

#[tokio::test]
async fn scan_in_a_pane_without_focus_queues_and_replays_its_own_changes() {
    let workspace = tempfile::tempdir().unwrap();
    let active_dir = workspace.path().join("active");
    let other_dir = workspace.path().join("other");
    std::fs::create_dir_all(&active_dir).unwrap();
    std::fs::create_dir_all(&other_dir).unwrap();
    std::fs::write(other_dir.join("a.txt"), b"a").unwrap();
    let mut browser = split_browser_with_panes(&active_dir, &other_dir).await;
    let other_pane = BrowserPaneId(1);
    browser
        .pane_by_id_mut(other_pane)
        .unwrap()
        .tab_mut()
        .directory_collection_phase = DirectoryCollectionPhase::Discovering;
    let (request, _cancel) = browser.begin_directory_load(other_pane, other_dir.clone());
    let snapshot = discovery_for(&other_dir).await;

    std::fs::write(other_dir.join("b.txt"), b"b").unwrap();
    drop(browser.apply_entry_changes(&other_dir, &[added(other_dir.join("b.txt"))]));
    assert_eq!(pane_entry_names(&browser, other_pane), vec!["a.txt"]);

    drop(browser.accept_directory_discovery(request, PrebuiltDirectoryDiscovery::build(snapshot)));

    assert_eq!(
        pane_entry_names(&browser, other_pane),
        vec!["a.txt", "b.txt"]
    );
}

/// 监听范围 = 所有可见窗格的目录：扫描期间不拆订阅，否则期间的变化没人收；
/// 非活动窗格的目录也要监听，回收站视图不走文件监听。
#[tokio::test]
async fn watched_directories_cover_every_visible_pane_even_while_scanning() {
    let workspace = tempfile::tempdir().unwrap();
    let active_dir = workspace.path().join("active");
    let other_dir = workspace.path().join("other");
    std::fs::create_dir_all(&active_dir).unwrap();
    std::fs::create_dir_all(&other_dir).unwrap();
    let mut browser = split_browser_with_panes(&active_dir, &other_dir).await;
    for pane in &mut browser.panes {
        pane.tab_mut().directory_collection_phase = DirectoryCollectionPhase::Discovering;
    }

    let watched = browser.watched_directories();
    assert!(watched.contains(&active_dir));
    assert!(watched.contains(&other_dir));

    browser
        .pane_by_id_mut(BrowserPaneId(1))
        .unwrap()
        .tab_mut()
        .location = BrowserLocation::Trash;
    assert!(!browser.watched_directories().contains(&other_dir));
}

#[tokio::test]
async fn changes_during_an_expanded_directory_scan_are_applied_after_it_lands() {
    let workspace = tempfile::tempdir().unwrap();
    let child = workspace.path().join("child");
    std::fs::create_dir_all(&child).unwrap();
    std::fs::write(child.join("a.txt"), b"a").unwrap();
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(workspace.path().to_path_buf());
    browser.tab_mut().directory_collection_phase = DirectoryCollectionPhase::Ready;
    let snapshot = discovery_for(&child).await;
    let mut expanded = expanded_loaded(snapshot.clone());
    expanded.status = ExpandedDirectoryStatus::Loading;
    expanded.entries = Default::default();
    expanded.listing_source = None;
    let (request, _cancel) = FileBrowser::next_expanded_directory_load_request(
        BrowserPaneId::PRIMARY,
        child.clone(),
        &mut expanded,
    );
    browser
        .tab_mut()
        .expanded_directories
        .insert(child.clone(), expanded);

    std::fs::write(child.join("b.txt"), b"b").unwrap();
    assert!(browser
        .apply_entry_changes(&child, &[added(child.join("b.txt"))])
        .is_some());
    assert!(browser.tab().expanded_directories[&child]
        .entries
        .is_empty());

    drop(browser.accept_expanded_directory_discovery(
        request,
        Ok(PrebuiltDirectoryDiscovery::build(snapshot)),
    ));

    let names = browser.tab().expanded_directories[&child]
        .entries
        .iter()
        .map(|entry| entry.name().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    assert_eq!(names, vec!["a.txt", "b.txt"]);
    assert!(browser.tab().pending_changes.is_empty());
}

/// 读的时候来了上千个变化：后台补进去再落地，补的工夫又来的也不丢，结果和就地补一样。
#[tokio::test]
async fn a_flood_of_changes_during_a_scan_is_merged_before_the_listing_lands() {
    let workspace = tempfile::tempdir().unwrap();
    let directory = workspace.path().to_path_buf();
    let path = |number: usize| directory.join(format!("{number:04}.txt"));
    std::fs::write(path(0), b"0").unwrap();
    std::fs::write(path(1), b"1").unwrap();
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let (request, snapshot) = start_current_scan(&mut browser, &directory).await;
    let shown = snapshot.clone();
    browser.tab_mut().entries = PrebuiltDirectoryDiscovery::build(shown).display_entries;
    browser.tab_mut().selected_paths.insert(path(0));
    browser.tab_mut().selected_paths.insert(path(1));

    let flood = (2..3_000).map(|number| {
        std::fs::write(path(number), b"new").unwrap();
        added(path(number))
    });
    let flood = flood.chain([removed(path(0))]).collect::<Vec<_>>();
    drop(browser.apply_entry_changes(&directory, &flood));
    let read = PrebuiltDirectoryDiscovery::build_replacing(snapshot, &browser.tab().entries);
    let catching_up = browser.accept_directory_discovery(request, read);
    assert_eq!(browser.tab().entries.len(), 2, "补好之前不落地");

    drop(browser.apply_entry_changes(&directory, &[removed(path(2))]));
    drive(&mut browser, catching_up).await;

    let expected = [1].into_iter().chain(3..3_000).map(path);
    let listed = browser
        .tab()
        .entries
        .iter()
        .map(|entry| entry.path().to_path_buf());
    assert!(listed.eq(expected));
    assert!(browser.tab().selected_paths.contains(&path(1)));
    assert_eq!(browser.tab().selected_paths.len(), 1);
    assert!(browser.tab().pending_changes.is_empty());
}
