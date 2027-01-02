//! 点名路径：要去的隐藏目录在上一级栏里看得见，别的隐藏条目不列；规则贯穿扫描、增量、监听，
//! 各入口（地址栏、超级框、关掉隐藏文件、会话恢复）都走它。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use desktop_linux::{DesktopActivationEvent, DesktopStartupId, LocalWorkspaceRequest};
use file_core::{discover_directory_with_progress, DiscoveredDirectoryEntry, ResolvedEntryChange};
use file_search::{MatchSource, SearchFileKind, SearchHit};
use tokio_util::sync::CancellationToken;

use super::FileBrowser;
use crate::command_line::ExplicitWorkspace;
use crate::config;
use crate::model::{
    BrowserLocation, BrowserPaneId, BrowserTabSession, BrowserViewMode, DirectoryCollectionPhase,
    NavigationMode,
};

/// 多栏、不显示隐藏文件、第一栏是 `home` 的浏览器。`home` 下有 `.config/{fish,.hidden}`、`.ssh`、
/// `.bashrc`、`Documents`。
fn home_in_columns() -> (tempfile::TempDir, PathBuf, FileBrowser) {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    std::fs::create_dir_all(home.join(".config/fish")).unwrap();
    std::fs::create_dir_all(home.join(".config/.hidden")).unwrap();
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    std::fs::create_dir_all(home.join("Documents")).unwrap();
    std::fs::write(home.join(".bashrc"), b"").unwrap();
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.options.include_hidden = false;
    browser.tab_mut().location = BrowserLocation::Directory(home.clone());
    browser.tab_mut().choose_view_mode(BrowserViewMode::Columns);
    browser.tab_mut().directory_collection_phase = DirectoryCollectionPhase::Ready;
    (temp, home, browser)
}

/// 按活动标签此刻的规则真去读一遍 `directory`。
async fn listed_names(browser: &FileBrowser, directory: &Path) -> Vec<String> {
    let discovery = discover_directory_with_progress(
        directory,
        browser.listing_options(browser.active_pane_id(), directory),
        CancellationToken::new(),
        |_| {},
    )
    .await
    .unwrap();
    let mut names = discovery
        .entries
        .iter()
        .map(|entry| entry.name().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    names.sort();
    names
}

fn type_address(browser: &mut FileBrowser, address: &Path) {
    let pane_id = BrowserPaneId::PRIMARY;
    drop(browser.begin_address_editing(pane_id));
    drop(browser.update_address_draft(pane_id, address.to_string_lossy().into_owned()));
    drop(browser.submit_address_editing(pane_id));
}

#[tokio::test]
async fn typed_hidden_folder_opens_beside_the_first_column_and_is_its_only_hidden_entry() {
    let (_temp, home, mut browser) = home_in_columns();
    let config_dir = home.join(".config");
    let generation_before = browser.pane().directory_load_generation;

    type_address(&mut browser, &config_dir);

    let tab = browser.tab();
    assert_eq!(tab.current_directory(), Some(home.as_path()));
    assert_eq!(
        tab.deepest_open_column_directory.as_ref(),
        Some(&config_dir)
    );
    assert_eq!(tab.selected.as_ref(), Some(&config_dir));
    assert!(tab.expanded_directories.contains_key(&config_dir));
    // 第一栏按新规则重读：旧列表留着，新结果落地整体替换。
    assert!(browser.pane().directory_load_generation > generation_before);
    assert_eq!(
        tab.directory_collection_phase,
        DirectoryCollectionPhase::Refreshing
    );
    assert_eq!(
        listed_names(&browser, &home).await,
        [".config", "Documents"]
    );
    assert_eq!(listed_names(&browser, &config_dir).await, ["fish"]);
}

/// 第一栏读出来放上。
async fn land_listing(browser: &mut FileBrowser, home: &Path) {
    let discovery = discover_directory_with_progress(
        home,
        browser.listing_options(BrowserPaneId::PRIMARY, home),
        CancellationToken::new(),
        |_| {},
    )
    .await
    .unwrap();
    let listing = crate::model::PrebuiltDirectoryDiscovery::build(discovery);
    browser.set_entries(listing.display_entries);
    browser.tab_mut().listing_source = Some(listing.source);
    browser.tab_mut().directory_collection_phase = DirectoryCollectionPhase::Ready;
}

/// 写在 `.hidden` 里的和点开头的一样：点名去时第一栏重读、列出它，点名别处时重读、收回去；本来就看得见的不用重读。
#[tokio::test]
async fn a_typed_folder_in_the_hidden_list_is_shown_until_another_is_typed() {
    let (_temp, home, mut browser) = home_in_columns();
    for folder in ["Public", "Music"] {
        std::fs::create_dir(home.join(folder)).unwrap();
    }
    std::fs::write(home.join(".hidden"), "Public").unwrap();
    land_listing(&mut browser, &home).await;
    assert_eq!(root_names(&browser), ["Documents", "Music"]);
    let reading = DirectoryCollectionPhase::Refreshing;

    type_address(&mut browser, &home.join("Public"));
    assert_eq!(browser.tab().directory_collection_phase, reading);
    land_listing(&mut browser, &home).await;
    assert_eq!(root_names(&browser), ["Documents", "Music", "Public"]);

    type_address(&mut browser, &home.join("Documents"));
    assert_eq!(browser.tab().directory_collection_phase, reading);
    land_listing(&mut browser, &home).await;
    assert_eq!(root_names(&browser), ["Documents", "Music"]);

    type_address(&mut browser, &home.join("Music"));
    assert_ne!(browser.tab().directory_collection_phase, reading);
}

#[tokio::test]
async fn typed_folder_outside_the_first_column_becomes_the_first_column() {
    let (_temp, home, mut browser) = home_in_columns();
    browser.tab_mut().location = BrowserLocation::Directory(home.join("Documents"));

    type_address(&mut browser, &home.join(".config"));

    let tab = browser.tab();
    assert_eq!(
        tab.current_directory(),
        Some(home.join(".config").as_path())
    );
    assert_eq!(tab.deepest_open_column_directory, None);
    assert_eq!(tab.revealed_path, None);
}

/// `..` 先按字面化简：`Documents/../.config` 就是第一栏下面的 `.config`，第一栏不动。
#[test]
fn typed_path_with_dot_dot_is_resolved_before_opening_columns() {
    let (_temp, home, mut browser) = home_in_columns();

    type_address(&mut browser, &home.join("Documents/../.config"));

    let config_dir = home.join(".config");
    assert_eq!(browser.tab().current_directory(), Some(home.as_path()));
    assert_eq!(
        browser.tab().deepest_open_column_directory.as_ref(),
        Some(&config_dir)
    );
    assert_eq!(browser.tab().selected.as_ref(), Some(&config_dir));
}

#[tokio::test]
async fn revealed_entry_stays_while_clicking_around_and_goes_with_the_first_column() {
    let (_temp, home, mut browser) = home_in_columns();
    type_address(&mut browser, &home.join(".config/fish"));

    browser.set_deepest_open_column_directory(Some(home.join("Documents")));
    assert_eq!(
        listed_names(&browser, &home).await,
        [".config", "Documents"]
    );

    drop(browser.navigate_to(home.join("Documents"), NavigationMode::RecordHistory));
    drop(browser.navigate_to(home.clone(), NavigationMode::RecordHistory));
    assert_eq!(listed_names(&browser, &home).await, ["Documents"]);
}

fn discovered(path: &Path) -> DiscoveredDirectoryEntry {
    let metadata = std::fs::symlink_metadata(path).unwrap();
    DiscoveredDirectoryEntry::with_complete_filesystem_metadata(
        path.to_path_buf(),
        path.file_name().unwrap().to_os_string(),
        file_core::FileKind::Directory,
        true,
        &metadata,
    )
}

fn root_names(browser: &FileBrowser) -> Vec<String> {
    let mut names = browser
        .tab()
        .entries
        .iter()
        .map(|entry| entry.name().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    names.sort();
    names
}

/// 增量与重扫一致：外面删掉、再建回点名的隐藏目录，上一级列表跟着变；别的隐藏条目的变化不进列表。
#[tokio::test]
async fn disk_changes_to_the_revealed_entry_follow_and_other_hidden_changes_do_not() {
    let (_temp, home, mut browser) = home_in_columns();
    let config_dir = home.join(".config");
    browser.tab_mut().revealed_path = Some(config_dir.join("fish"));
    land_listing(&mut browser, &home).await;
    assert_eq!(root_names(&browser), [".config", "Documents"]);

    let removed = ResolvedEntryChange::Removed {
        path: config_dir.clone(),
    };
    drop(browser.apply_entry_changes(&home, &[removed]));
    assert_eq!(root_names(&browser), ["Documents"]);

    let created = ResolvedEntryChange::Added(discovered(&config_dir));
    drop(browser.apply_entry_changes(&home, &[created]));
    assert_eq!(root_names(&browser), [".config", "Documents"]);

    let other = ResolvedEntryChange::Added(discovered(&home.join(".ssh")));
    drop(browser.apply_entry_changes(&home, &[other]));
    assert_eq!(root_names(&browser), [".config", "Documents"]);
}

#[test]
fn watchers_pass_hidden_changes_only_where_a_revealed_entry_is_listed() {
    let (_temp, home, mut browser) = home_in_columns();
    browser.tab_mut().revealed_path = Some(home.join(".config/fish"));

    // 临时目录本身可能是隐藏的（/tmp/.tmpXXX），它的上一级也算，所以只看 home 这一层。
    let revealing = browser.directories_listing_revealed_entries();
    assert!(revealing.contains(home.as_path()));
    assert!(!revealing.contains(home.join(".config").as_path()));
    assert!(!revealing.contains(home.join("Documents").as_path()));
}

#[tokio::test]
async fn turning_hidden_files_off_keeps_the_open_column_chain_listed() {
    let (_temp, home, mut browser) = home_in_columns();
    browser.options.include_hidden = true;
    browser.tab_mut().deepest_open_column_directory = Some(home.join(".config/fish"));

    drop(browser.toggle_show_hidden_files());

    assert!(!browser.options.include_hidden);
    assert_eq!(
        listed_names(&browser, &home).await,
        [".config", "Documents"]
    );
    assert_eq!(
        listed_names(&browser, &home.join(".config")).await,
        ["fish"]
    );
}

#[test]
fn restored_column_chain_is_revealed() {
    let deepest = PathBuf::from("/home/user/.config/fish");
    let session = BrowserTabSession {
        id: 1,
        location: BrowserLocation::Directory(PathBuf::from("/home/user")),
        selected: None,
        selected_paths: HashSet::new(),
        deepest_open_column_directory: Some(deepest.clone()),
        expanded_directories: Vec::new(),
        view_mode: BrowserViewMode::Columns,
        back_stack: Vec::new(),
        forward_stack: Vec::new(),
    };

    assert_eq!(session.to_browser_tab().revealed_path, Some(deepest));
}

#[tokio::test]
async fn found_hidden_file_is_listed_and_selected_in_its_folder() {
    let (_temp, home, mut browser) = home_in_columns();
    browser.tab_mut().choose_view_mode(BrowserViewMode::List);
    let bashrc = home.join(".bashrc");
    let hit = SearchHit {
        path: bashrc.clone(),
        display_name: ".bashrc".to_owned(),
        kind: SearchFileKind::File,
        size: 0,
        modified_ms: None,
        accessed_ms: None,
        created_ms: None,
        rank: 1.0,
        snippet: None,
        match_source: MatchSource::Name,
        tags: Vec::new(),
    };

    drop(browser.open_super_box_found(hit));

    assert_eq!(browser.tab().current_directory(), Some(home.as_path()));
    assert_eq!(browser.tab().selected.as_ref(), Some(&bashrc));
    assert_eq!(
        listed_names(&browser, &home).await,
        [".bashrc", "Documents"]
    );
}

/// 先点名再读：要找的是隐藏的（点开头的、写在 `.hidden` 里的）也读一遍就列着、选中着，不是读起来了再重来。
#[tokio::test]
async fn a_hidden_entry_looked_for_is_listed_by_the_first_read() {
    for name in [".bashrc", "listed.txt"] {
        let (_temp, home, mut browser) = home_in_columns();
        browser.tab_mut().choose_view_mode(BrowserViewMode::List);
        std::fs::write(home.join("listed.txt"), b"").unwrap();
        std::fs::write(home.join(".hidden"), "listed.txt").unwrap();
        browser.tab_mut().location = BrowserLocation::Directory(home.join("Documents"));
        let generation = browser.pane().directory_load_generation;
        let entry = home.join(name);

        drop(browser.show_in_folder(home.clone(), entry.clone()));

        let mut listed = [name, "Documents"];
        listed.sort_unstable();
        assert_eq!(listed_names(&browser, &home).await, listed);
        assert_eq!(browser.tab().selected.as_ref(), Some(&entry));
        assert_eq!(browser.pane().directory_load_generation, generation + 1);
    }
}

/// 不管从哪里点名：别的程序和命令行（交给开着的窗口、自己开窗口）、搜索结果的「打开所在文件夹」、超级框里打的路径、
/// 从里面往上走一级。
#[tokio::test]
async fn a_hidden_entry_someone_asks_for_is_listed_whatever_the_way() {
    type Way = fn(&mut FileBrowser, PathBuf);
    let ways: [(&str, &str, Way); 5] = [
        (".bashrc", "handed to the open window", |browser, path| {
            let request = LocalWorkspaceRequest::from_items(vec![path]).unwrap();
            let event = DesktopActivationEvent::MergeWorkspace(request, DesktopStartupId::none());
            drop(browser.accept_desktop_activation(event));
        }),
        (".bashrc", "in a window of its own", |browser, path| {
            let request = LocalWorkspaceRequest::from_items(vec![path]).unwrap();
            let session = ExplicitWorkspace::from_desktop_workspace(request)
                .browser_session(|_| BrowserViewMode::List);
            *browser.tab_mut() = session.panes[0].tabs[0].to_browser_tab();
        }),
        (".bashrc", "a search result", |browser, path| {
            let folder = path.parent().unwrap().to_path_buf();
            drop(browser.show_in_folder(folder, path));
        }),
        (".bashrc", "typed into the super box", |browser, path| {
            drop(browser.open_super_box());
            let generation = browser.super_box.as_ref().unwrap().generation();
            drop(browser.finish_super_box_jump(generation, path, Ok(false)));
        }),
        (".config", "going up out of it", |browser, path| {
            drop(browser.navigate_to(path, NavigationMode::RecordHistory));
            drop(browser.navigate_up());
        }),
    ];
    for (name, way, go) in ways {
        let (_temp, home, mut browser) = home_in_columns();
        browser.tab_mut().choose_view_mode(BrowserViewMode::List);
        let entry = home.join(name);

        go(&mut browser, entry.clone());

        assert_eq!(browser.tab().selected.as_ref(), Some(&entry), "{way}");
        assert_eq!(
            listed_names(&browser, &home).await,
            [name, "Documents"],
            "{way}"
        );
    }
}
