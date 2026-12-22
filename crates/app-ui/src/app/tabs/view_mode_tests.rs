use std::collections::HashSet;
use std::path::PathBuf;

use file_core::{DirectoryEntry, EntryMetadata, FileKind};

use crate::app::FileBrowser;
use crate::config;
use crate::model::BrowserLocation;
use crate::model::{
    BrowserPane, BrowserPaneId, BrowserPaneLayout, BrowserTab, BrowserViewMode, ExpandedDirectory,
    ExpandedDirectoryStatus, SplitAxis, StartupEnvironment,
};
use crate::startup_rendering::{StartupRenderingEnvironment, StartupRenderingEnvironmentStatus};

fn test_entry(path: PathBuf, kind: FileKind) -> DirectoryEntry {
    DirectoryEntry::new(
        path,
        kind,
        EntryMetadata {
            len: 0,
            modified: None,
            ..EntryMetadata::default()
        },
        false,
    )
}

fn loaded_directory(entries: Vec<DirectoryEntry>) -> ExpandedDirectory {
    ExpandedDirectory {
        entries: entries.into(),
        listing_source: None,
        status: ExpandedDirectoryStatus::Loaded,
        is_expanded: true,
        is_collapsing: false,
        animation_progress: 1.0,
        load_generation: 0,
        load_cancel: None,
        directory_order_phase: crate::model::DirectoryOrderPhase::Ready {
            field: file_core::SortField::Name,
            direction: file_core::SortDirection::Ascending,
        },
    }
}

fn pane_from_tab_for_test(pane_id: BrowserPaneId, mut tab: BrowserTab) -> BrowserPane {
    tab.directory_collection_phase = crate::model::DirectoryCollectionPhase::Ready;
    BrowserPane::new(pane_id, tab)
}

#[test]
fn new_browser_uses_configured_default_view_mode() {
    let mut config = config::default_user_config();
    config.browser_view_mode = BrowserViewMode::List;

    let (browser, _) = FileBrowser::new(config);

    assert_eq!(browser.tab().view_mode(), BrowserViewMode::List);
    assert!(browser
        .pane()
        .tabs
        .iter()
        .all(|tab| tab.view_mode() == BrowserViewMode::List));
    assert!(browser
        .pane_by_id(BrowserPaneId::PRIMARY)
        .is_some_and(|pane| pane.tab().view_mode() == BrowserViewMode::List));
}

#[test]
fn loaded_user_config_updates_startup_view_mode() {
    let (mut browser, _) = FileBrowser::new(config::ui_thread_startup_config());
    let mut user_config = config::default_user_config();
    user_config.browser_view_mode = BrowserViewMode::List;

    drop(browser.accept_startup_environment(StartupEnvironment {
        home: PathBuf::from("/home/user"),
        system_language: config::UiLanguage::English,
        user_config,
        settings_recoveries: Vec::new(),
        state_database_path: PathBuf::from("/tmp/state.sqlite"),
        rendering_environment_status: StartupRenderingEnvironmentStatus::ready(
            StartupRenderingEnvironment::fast_default(
                crate::startup_rendering::StartupRenderingBackend::Gl,
            ),
        ),
    }));

    assert_eq!(browser.tab().view_mode(), BrowserViewMode::List);
    assert!(browser
        .pane()
        .tabs
        .iter()
        .find(|tab| tab.id == browser.active_tab_id())
        .is_some_and(|tab| tab.view_mode() == BrowserViewMode::List));
    assert!(browser
        .pane_by_id(BrowserPaneId::PRIMARY)
        .is_some_and(|pane| pane.tab().view_mode() == BrowserViewMode::List));
}

#[test]
fn switching_tabs_restores_view_mode_and_expanded_directories() {
    let root = PathBuf::from("/workspace");
    let active_directory = root.join("active");
    let active_child = active_directory.join("child.txt");
    let other_directory = root.join("other");
    let other_child = other_directory.join("child.txt");
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(root.clone());
    browser.tab_mut().entries =
        vec![test_entry(active_directory.clone(), FileKind::Directory)].into();
    browser.tab_mut().choose_view_mode(BrowserViewMode::List);
    browser.tab_mut().expanded_directories.insert(
        active_directory.clone(),
        loaded_directory(vec![test_entry(active_child.clone(), FileKind::File)]),
    );
    browser
        .pane_mut()
        .tabs
        .push(BrowserTab::directory(1, other_directory.clone()));
    browser.pane_mut().tabs[1].entries =
        vec![test_entry(other_directory.clone(), FileKind::Directory)].into();
    browser.pane_mut().tabs[1].choose_view_mode(BrowserViewMode::Columns);
    browser.pane_mut().tabs[1].expanded_directories.insert(
        other_directory.clone(),
        loaded_directory(vec![test_entry(other_child.clone(), FileKind::File)]),
    );

    drop(browser.select_tab(1));

    assert_eq!(browser.tab().view_mode(), BrowserViewMode::Columns);
    assert!(browser
        .tab()
        .expanded_directories
        .contains_key(&other_directory));

    drop(browser.select_tab(0));

    assert_eq!(browser.tab().view_mode(), BrowserViewMode::List);
    assert!(browser
        .tab()
        .expanded_directories
        .contains_key(&active_directory));
    assert!(browser
        .pane()
        .tabs
        .iter()
        .find(|tab| tab.id == 1)
        .is_some_and(|tab| tab.view_mode() == BrowserViewMode::Columns
            && tab.expanded_directories.contains_key(&other_directory)));
}

#[test]
fn switching_from_columns_to_list_keeps_only_open_column_chain() {
    let root = PathBuf::from("/workspace");
    let project = root.join("project");
    let src = project.join("src");
    let main_rs = src.join("main.rs");
    let stale = root.join("stale");
    let stale_child = stale.join("old.txt");
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(root.clone());
    browser.tab_mut().entries = vec![
        test_entry(project.clone(), FileKind::Directory),
        test_entry(stale.clone(), FileKind::Directory),
    ]
    .into();
    browser.tab_mut().choose_view_mode(BrowserViewMode::Columns);
    browser.tab_mut().deepest_open_column_directory = Some(src.clone());
    browser.tab_mut().expanded_directories.insert(
        project.clone(),
        loaded_directory(vec![test_entry(src.clone(), FileKind::Directory)]),
    );
    browser.tab_mut().expanded_directories.insert(
        src.clone(),
        loaded_directory(vec![test_entry(main_rs, FileKind::File)]),
    );
    browser.tab_mut().expanded_directories.insert(
        stale.clone(),
        loaded_directory(vec![test_entry(stale_child, FileKind::File)]),
    );

    drop(browser.select_browser_view_mode(BrowserPaneId::PRIMARY, BrowserViewMode::List));

    assert_eq!(browser.tab().view_mode(), BrowserViewMode::List);
    assert_eq!(
        browser
            .tab_mut()
            .expanded_directories
            .keys()
            .cloned()
            .collect::<HashSet<_>>(),
        HashSet::from([project.clone(), src.clone()])
    );
    assert!(browser
        .tab_mut()
        .expanded_directories
        .values()
        .all(|expanded| expanded.is_expanded
            && !expanded.is_collapsing
            && (expanded.animation_progress - 1.0).abs() <= f32::EPSILON));
    assert!(!browser.tab().expanded_directories.contains_key(&stale));
}

#[test]
fn switching_from_list_to_columns_replaces_stale_column_history() {
    let root = PathBuf::from("/workspace");
    let project = root.join("project");
    let src = project.join("src");
    let main_rs = src.join("main.rs");
    let stale = root.join("stale");
    let stale_child = stale.join("old.txt");
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(root.clone());
    browser.tab_mut().entries = vec![
        test_entry(project.clone(), FileKind::Directory),
        test_entry(stale.clone(), FileKind::Directory),
    ]
    .into();
    browser.tab_mut().choose_view_mode(BrowserViewMode::List);
    browser.tab_mut().selected = Some(main_rs.clone());
    browser
        .tab_mut()
        .selected_paths
        .replace(HashSet::from([main_rs.clone()]));
    browser.tab_mut().deepest_open_column_directory = Some(stale.clone());
    browser.tab_mut().expanded_directories.insert(
        project.clone(),
        loaded_directory(vec![test_entry(src.clone(), FileKind::Directory)]),
    );
    browser.tab_mut().expanded_directories.insert(
        src.clone(),
        loaded_directory(vec![test_entry(main_rs, FileKind::File)]),
    );
    browser.tab_mut().expanded_directories.insert(
        stale.clone(),
        loaded_directory(vec![test_entry(stale_child, FileKind::File)]),
    );

    drop(browser.select_browser_view_mode(BrowserPaneId::PRIMARY, BrowserViewMode::Columns));

    assert_eq!(browser.tab().view_mode(), BrowserViewMode::Columns);
    assert_eq!(
        browser.tab().deepest_open_column_directory,
        Some(src.clone())
    );
    assert_eq!(
        browser
            .tab_mut()
            .expanded_directories
            .keys()
            .cloned()
            .collect::<HashSet<_>>(),
        HashSet::from([project.clone(), src.clone()])
    );
    assert_eq!(
        crate::three_column_view::column_directories(&browser),
        vec![root, project, src]
    );
}

#[test]
fn entering_icons_keeps_hierarchy_and_removes_hidden_selection() {
    let root = PathBuf::from("/workspace");
    let project = root.join("project");
    let hidden_child = project.join("hidden.txt");
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(root);
    browser.tab_mut().entries = vec![test_entry(project.clone(), FileKind::Directory)].into();
    browser.tab_mut().choose_view_mode(BrowserViewMode::List);
    browser.tab_mut().deepest_open_column_directory = Some(project.clone());
    browser.tab_mut().expanded_directories.insert(
        project.clone(),
        loaded_directory(vec![test_entry(hidden_child.clone(), FileKind::File)]),
    );
    browser.tab_mut().selected = Some(hidden_child.clone());
    browser
        .tab_mut()
        .selected_paths
        .replace(HashSet::from([hidden_child.clone()]));
    browser.tab_mut().selection_anchor = Some(hidden_child);

    drop(browser.select_browser_view_mode(BrowserPaneId::PRIMARY, BrowserViewMode::Icons));

    assert_eq!(browser.tab().view_mode(), BrowserViewMode::Icons);
    assert_eq!(
        browser.tab().deepest_open_column_directory,
        Some(project.clone())
    );
    assert!(browser.tab().expanded_directories.contains_key(&project));
    assert_eq!(browser.tab().selected, None);
    assert!(browser.tab_mut().selected_paths.is_empty());
    assert_eq!(browser.tab().selection_anchor, None);

    drop(browser.select_browser_view_mode(BrowserPaneId::PRIMARY, BrowserViewMode::List));

    assert!(browser.tab().expanded_directories.contains_key(&project));
    assert_eq!(browser.tab().deepest_open_column_directory, Some(project));
}

#[test]
fn icons_to_columns_rebuilds_chain_from_direct_selection() {
    let root = PathBuf::from("/workspace");
    let project = root.join("project");
    let stale = root.join("stale");
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(root.clone());
    browser.tab_mut().entries = vec![
        test_entry(project.clone(), FileKind::Directory),
        test_entry(stale.clone(), FileKind::Directory),
    ]
    .into();
    browser.tab_mut().choose_view_mode(BrowserViewMode::Icons);
    browser.tab_mut().selected = Some(project.clone());
    browser
        .tab_mut()
        .selected_paths
        .replace(HashSet::from([project.clone()]));
    browser.tab_mut().deepest_open_column_directory = Some(stale.clone());
    browser
        .tab_mut()
        .expanded_directories
        .insert(project.clone(), loaded_directory(Vec::new()));
    browser
        .tab_mut()
        .expanded_directories
        .insert(stale, loaded_directory(Vec::new()));

    drop(browser.select_browser_view_mode(BrowserPaneId::PRIMARY, BrowserViewMode::Columns));

    assert_eq!(
        browser.tab().deepest_open_column_directory,
        Some(project.clone())
    );
    assert_eq!(
        browser
            .tab_mut()
            .expanded_directories
            .keys()
            .cloned()
            .collect::<Vec<_>>(),
        vec![project.clone()]
    );
    assert_eq!(
        crate::three_column_view::column_directories(&browser),
        vec![root, project]
    );
}

#[test]
fn icons_to_columns_without_selection_preserves_hidden_chain() {
    let root = PathBuf::from("/workspace");
    let project = root.join("project");
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(root);
    browser.tab_mut().entries = vec![test_entry(project.clone(), FileKind::Directory)].into();
    browser.tab_mut().choose_view_mode(BrowserViewMode::Icons);
    browser.tab_mut().deepest_open_column_directory = Some(project.clone());
    browser
        .tab_mut()
        .expanded_directories
        .insert(project.clone(), loaded_directory(Vec::new()));

    drop(browser.select_browser_view_mode(BrowserPaneId::PRIMARY, BrowserViewMode::Columns));

    assert_eq!(
        browser.tab().deepest_open_column_directory,
        Some(project.clone())
    );
    assert!(browser.tab().expanded_directories.contains_key(&project));
}

#[test]
fn icon_selection_without_focus_restores_direct_focus_before_columns() {
    let root = PathBuf::from("/workspace");
    let project = root.join("project");
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(root.clone());
    browser.tab_mut().entries = vec![test_entry(project.clone(), FileKind::Directory)].into();
    browser.tab_mut().choose_view_mode(BrowserViewMode::List);
    browser.tab_mut().selected = None;
    browser
        .tab_mut()
        .selected_paths
        .replace(HashSet::from([project.clone()]));
    browser
        .tab_mut()
        .expanded_directories
        .insert(project.clone(), loaded_directory(Vec::new()));

    drop(browser.select_browser_view_mode(BrowserPaneId::PRIMARY, BrowserViewMode::Icons));

    assert_eq!(browser.tab().selected, Some(project.clone()));
    drop(browser.select_browser_view_mode(BrowserPaneId::PRIMARY, BrowserViewMode::Columns));

    assert_eq!(browser.tab().deepest_open_column_directory, Some(project));
}

#[test]
fn activating_split_panes_preserves_each_pane_view_mode() {
    let left_dir = PathBuf::from("/workspace/left");
    let right_dir = PathBuf::from("/workspace/right");
    let mut left_tab = BrowserTab::directory(0, left_dir.clone());
    left_tab.choose_view_mode(BrowserViewMode::Icons);
    let mut right_tab = BrowserTab::directory(1, right_dir.clone());
    right_tab.choose_view_mode(BrowserViewMode::Columns);
    right_tab.selected_paths.replace(HashSet::new());

    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.pane_layout = BrowserPaneLayout::Split {
        axis: SplitAxis::Horizontal,
        first: BrowserPaneId::PRIMARY,
        second: BrowserPaneId(1),
        active: BrowserPaneId::PRIMARY,
        first_portion: 500,
    };
    browser.panes = vec![
        pane_from_tab_for_test(BrowserPaneId::PRIMARY, left_tab),
        pane_from_tab_for_test(BrowserPaneId(1), right_tab),
    ];

    browser.activate_pane(BrowserPaneId(1));

    assert_eq!(browser.tab().current_directory().unwrap(), right_dir);
    assert_eq!(browser.tab().view_mode(), BrowserViewMode::Columns);

    browser.tab_mut().choose_view_mode(BrowserViewMode::Columns);
    browser.activate_pane(BrowserPaneId::PRIMARY);

    assert_eq!(browser.tab().current_directory().unwrap(), left_dir);
    assert_eq!(browser.tab().view_mode(), BrowserViewMode::Icons);
    assert!(browser
        .pane_by_id(BrowserPaneId(1))
        .is_some_and(|pane| pane.tab().view_mode() == BrowserViewMode::Columns));
}
