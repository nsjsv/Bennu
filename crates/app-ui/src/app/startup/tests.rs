use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;

use crate::app::FileBrowser;
use crate::command_line::{ApplicationLaunchRequest, ExplicitWorkspace};
use crate::commands::classify_startup_session;
use crate::config::{self, StartupLocationPolicy};
use crate::model::BrowserLocation;
use crate::model::{
    BrowserPaneId, BrowserPaneLayout, BrowserPaneSession, BrowserSessionSnapshot,
    BrowserTabSession, BrowserViewMode, ClassifiedStartupSession, ColumnBrowserViewport,
    ExpandedDirectoryStatus, LoadedStateDatabase, SavedBrowserSession, SidebarLocation,
    SidebarLocationKind, SplitAxis, StartupEnvironment, StartupSessionPlanRequest,
    StartupSessionSource,
};
use crate::network_connections::SavedNetworkConnection;
use crate::startup_rendering::{StartupRenderingEnvironment, StartupRenderingEnvironmentStatus};
use bennu_state::StateDatabase;
use bennu_theme::{ColorSchemePreset, ThemeMode};
use desktop_linux::{
    LocalWorkspaceRequest, NetworkConnection, NetworkConnectionId, NetworkMountState,
    NetworkProtocol,
};
use tempfile::TempDir;

fn startup_environment(
    home: PathBuf,
    user_config: config::UserConfig,
    state_database_path: PathBuf,
) -> StartupEnvironment {
    StartupEnvironment {
        home,
        system_language: config::UiLanguage::English,
        user_config,
        settings_recoveries: Vec::new(),
        state_database_path,
        rendering_environment_status: StartupRenderingEnvironmentStatus::ready(
            StartupRenderingEnvironment::fast_default(
                crate::startup_rendering::StartupRenderingBackend::Gl,
            ),
        ),
    }
}

fn create_directory(root: &TempDir, name: &str) -> PathBuf {
    let directory = root.path().join(name);
    fs::create_dir_all(&directory).expect("create test directory");
    directory
}

fn loaded_store(
    root: &TempDir,
    classified_startup_session: Option<ClassifiedStartupSession>,
) -> LoadedStateDatabase {
    LoadedStateDatabase {
        database: StateDatabase::open(root.path().join("state.sqlite"))
            .expect("open state database"),
        column_width_overrides: HashMap::new(),
        column_width_reference_content_width: None,
        classified_startup_session,
    }
}

fn classify_previous_session(
    home: PathBuf,
    session: SavedBrowserSession,
) -> ClassifiedStartupSession {
    classify_startup_session(
        StartupSessionPlanRequest {
            home,
            source: StartupSessionSource::PreviousSession,
        },
        session,
    )
}

fn tab_session(id: usize, directory: PathBuf, view_mode: BrowserViewMode) -> BrowserTabSession {
    BrowserTabSession {
        id,
        location: BrowserLocation::Directory(directory),
        selected: None,
        selected_paths: HashSet::new(),
        deepest_open_column_directory: None,
        expanded_directories: Vec::new(),
        view_mode,
        back_stack: Vec::new(),
        forward_stack: Vec::new(),
    }
}

#[test]
fn loaded_startup_environment_keeps_renderer_notice_hidden_when_env_matches() {
    let (mut browser, _) = FileBrowser::new(config::ui_thread_startup_config());

    drop(browser.accept_startup_environment(startup_environment(
        PathBuf::from("/home/user"),
        config::default_user_config(),
        PathBuf::from("/tmp/state.sqlite"),
    )));

    assert!(!browser.restart_notice_visible);
    assert!(browser.pending_renderer_restart_environment.is_none());
}

#[test]
fn loaded_transfer_port_fills_the_settings_input() {
    let mut user_config = config::default_user_config();
    user_config.transfer_port = 50000;
    let (mut browser, _) = FileBrowser::new(config::ui_thread_startup_config());

    drop(browser.accept_startup_environment(startup_environment(
        PathBuf::from("/home/user"),
        user_config,
        PathBuf::from("/tmp/state.sqlite"),
    )));

    assert_eq!(browser.transfer_port_input, "50000");
}

#[test]
fn the_index_switch_follows_the_config_file_read_at_startup() {
    for enabled in [false, true] {
        let mut user_config = config::default_user_config();
        user_config.search_index_enabled = enabled;
        let (mut browser, _) = FileBrowser::new(config::ui_thread_startup_config());
        assert!(
            browser.search_service.is_off(),
            "nothing reaches the search service before the config file is read"
        );

        drop(browser.accept_startup_environment(startup_environment(
            PathBuf::from("/home/user"),
            user_config,
            PathBuf::from("/tmp/state.sqlite"),
        )));

        assert_eq!(browser.search_service.is_off(), !enabled);
    }
}

#[test]
fn imported_sidebar_locations_become_configured_preferences() {
    let mut user_config = config::default_user_config();
    user_config.sidebar_favorites = None;
    let (mut browser, _) = FileBrowser::new(user_config);
    let home = PathBuf::from("/home/user");
    let projects = PathBuf::from("/srv/projects");

    drop(browser.accept_sidebar_locations(vec![
        SidebarLocation {
            label: "Home".to_owned(),
            path: home,
            kind: SidebarLocationKind::Home,
        },
        SidebarLocation {
            label: "Projects".to_owned(),
            path: projects.clone(),
            kind: SidebarLocationKind::Bookmark,
        },
    ]));

    assert_eq!(
        browser.user_config.sidebar_favorites,
        Some(vec![config::SidebarFavoriteConfig {
            label: "Projects".to_owned(),
            path: projects,
        }])
    );
}

#[test]
fn home_startup_opens_home_directory() {
    let temp_dir = tempfile::tempdir().expect("create temp dir");
    let home = create_directory(&temp_dir, "home");
    let (mut browser, _) = FileBrowser::new(config::ui_thread_startup_config());

    drop(browser.accept_startup_environment(startup_environment(
        home.clone(),
        config::default_user_config(),
        temp_dir.path().join("state.sqlite"),
    )));

    assert_eq!(browser.tab().current_directory().unwrap(), home);
    assert_ne!(browser.tab().location, BrowserLocation::Trash);
    assert_eq!(browser.current_error(), None);
    assert!(browser.tab().directory_collection_phase.is_discovering());
    assert_eq!(browser.pane().tabs.len(), 1);
    assert_eq!(browser.pane_layout.active(), BrowserPaneId::PRIMARY);
}

#[test]
fn custom_startup_opens_configured_directory() {
    let temp_dir = tempfile::tempdir().expect("create temp dir");
    let home = create_directory(&temp_dir, "home");
    let workspace = create_directory(&temp_dir, "workspace");
    let mut user_config = config::default_user_config();
    user_config.startup_location_policy = StartupLocationPolicy::CustomDirectory;
    user_config.startup_custom_directory = workspace.clone();
    let (mut browser, _) = FileBrowser::new(config::ui_thread_startup_config());

    drop(browser.accept_startup_environment(startup_environment(
        home.clone(),
        user_config,
        temp_dir.path().join("state.sqlite"),
    )));
    assert_ne!(browser.tab().current_directory().unwrap(), workspace);
    let classified = classify_startup_session(
        browser.startup_session_plan_request(&home),
        SavedBrowserSession::Missing,
    );
    drop(browser.accept_startup_plan(classified));

    assert_eq!(browser.tab().current_directory().unwrap(), workspace);
    assert_eq!(browser.current_error(), None);
    assert!(browser.tab().directory_collection_phase.is_discovering());
}

#[test]
fn invalid_custom_startup_directory_falls_back_home_with_error() {
    let temp_dir = tempfile::tempdir().expect("create temp dir");
    let home = create_directory(&temp_dir, "home");
    let missing = temp_dir.path().join("missing");
    let mut user_config = config::default_user_config();
    user_config.startup_location_policy = StartupLocationPolicy::CustomDirectory;
    user_config.startup_custom_directory = missing;
    let (mut browser, _) = FileBrowser::new(config::ui_thread_startup_config());

    drop(browser.accept_startup_environment(startup_environment(
        home.clone(),
        user_config,
        temp_dir.path().join("state.sqlite"),
    )));
    assert_eq!(browser.current_error(), None);
    let classified = classify_startup_session(
        browser.startup_session_plan_request(&home),
        SavedBrowserSession::Missing,
    );
    drop(browser.accept_startup_plan(classified));

    assert_eq!(browser.tab().current_directory().unwrap(), home);
    assert!(browser
        .current_error()
        .is_some_and(|error| error.contains("Could not open startup directory")));
}

#[test]
fn previous_session_legacy_disabled_save_view_state_is_normalized() {
    let temp_dir = tempfile::tempdir().expect("create temp dir");
    let home = create_directory(&temp_dir, "home");
    let previous = create_directory(&temp_dir, "previous");
    let mut user_config = config::default_user_config();
    user_config.startup_location_policy = StartupLocationPolicy::PreviousSession;
    user_config.save_view_state = false;
    let snapshot = BrowserSessionSnapshot {
        panes: vec![BrowserPaneSession {
            id: BrowserPaneId::PRIMARY,
            tabs: vec![tab_session(0, previous.clone(), BrowserViewMode::List)],
            active_tab_id: 0,
            column_browser_viewport: ColumnBrowserViewport::default(),
            column_viewports: HashMap::new(),
            list_viewport: None,
        }],
        layout: BrowserPaneLayout::Single {
            active: BrowserPaneId::PRIMARY,
        },
    };
    let (mut browser, _) = FileBrowser::new(config::ui_thread_startup_config());

    drop(browser.accept_startup_environment(startup_environment(
        home.clone(),
        user_config,
        temp_dir.path().join("state.sqlite"),
    )));
    drop(browser.accept_state_database(Ok(loaded_store(
        &temp_dir,
        Some(classify_previous_session(
            home,
            SavedBrowserSession::Restorable(snapshot),
        )),
    ))));

    assert_eq!(browser.tab().current_directory().unwrap(), previous);
    assert!(browser.user_config.save_view_state);
}

#[test]
fn home_startup_policy_does_not_schedule_browser_session_write() {
    let temp_dir = tempfile::tempdir().expect("create temp dir");
    let mut user_config = config::default_user_config();
    user_config.startup_location_policy = StartupLocationPolicy::Home;
    user_config.save_view_state = false;
    let (mut browser, _) = FileBrowser::new(user_config);

    drop(browser.accept_state_database(Ok(loaded_store(&temp_dir, None))));
    drop(browser.request_browser_session_save());

    assert!(!browser.pending_browser_session_save);
    assert!(browser.last_browser_session_save.is_none());
}

#[test]
fn previous_session_restores_browser_tabs_and_panes_only() {
    let temp_dir = tempfile::tempdir().expect("create temp dir");
    let home = create_directory(&temp_dir, "home");
    let left = create_directory(&temp_dir, "left");
    let left_second = create_directory(&temp_dir, "left-second");
    let right = create_directory(&temp_dir, "right");
    let expanded = left_second.join("expanded");
    fs::create_dir_all(&expanded).expect("create expanded child directory");
    let selected_path = left_second.join("selected.txt");
    let mut active_left_tab = tab_session(2, left_second.clone(), BrowserViewMode::Columns);
    active_left_tab.selected = Some(selected_path.clone());
    active_left_tab.selected_paths = HashSet::from([selected_path]);
    active_left_tab.deepest_open_column_directory = Some(expanded.clone());
    active_left_tab.expanded_directories = vec![expanded.clone()];
    active_left_tab.back_stack = vec![left.clone()];
    active_left_tab.forward_stack = vec![right.clone()];
    let mut right_tab = tab_session(3, right.clone(), BrowserViewMode::List);
    right_tab.back_stack = vec![home.clone()];
    let snapshot = BrowserSessionSnapshot {
        panes: vec![
            BrowserPaneSession {
                id: BrowserPaneId::PRIMARY,
                tabs: vec![
                    tab_session(1, left.clone(), BrowserViewMode::List),
                    active_left_tab,
                ],
                active_tab_id: 2,
                column_browser_viewport: ColumnBrowserViewport {
                    offset_x: 365.0,
                    width: 920.0,
                },
                column_viewports: HashMap::from([(
                    expanded.clone(),
                    crate::thumbnail_cache::ColumnViewport {
                        offset_y: 12.0,
                        height: 240.0,
                    },
                )]),
                list_viewport: Some(crate::thumbnail_cache::ColumnViewport {
                    offset_y: 48.0,
                    height: 320.0,
                }),
            },
            BrowserPaneSession {
                id: BrowserPaneId(1),
                tabs: vec![right_tab],
                active_tab_id: 3,
                column_browser_viewport: ColumnBrowserViewport::default(),
                column_viewports: HashMap::new(),
                list_viewport: None,
            },
        ],
        layout: BrowserPaneLayout::Split {
            axis: SplitAxis::Horizontal,
            first: BrowserPaneId::PRIMARY,
            second: BrowserPaneId(1),
            active: BrowserPaneId(1),
            first_portion: 500,
        },
    };
    let mut user_config = config::default_user_config();
    user_config.startup_location_policy = StartupLocationPolicy::PreviousSession;
    user_config.save_view_state = user_config.startup_location_policy.saves_view_state();
    let (mut browser, _) = FileBrowser::new(config::ui_thread_startup_config());

    drop(browser.accept_startup_environment(startup_environment(
        home.clone(),
        user_config,
        temp_dir.path().join("state.sqlite"),
    )));
    drop(browser.accept_state_database(Ok(loaded_store(
        &temp_dir,
        Some(classify_previous_session(
            home.clone(),
            SavedBrowserSession::Restorable(snapshot),
        )),
    ))));

    assert_eq!(browser.tab().current_directory().unwrap(), right);
    assert_eq!(browser.tab().view_mode(), BrowserViewMode::List);
    assert!(matches!(
        browser.pane_layout,
        BrowserPaneLayout::Split {
            axis: SplitAxis::Horizontal,
            active: BrowserPaneId(1),
            ..
        }
    ));
    assert_eq!(browser.panes.len(), 2);
    assert_eq!(browser.next_tab_id, 4);
    assert_eq!(browser.next_pane_id, 2);
    let left_pane = browser
        .pane_by_id(BrowserPaneId::PRIMARY)
        .expect("left pane restored");
    assert_eq!(left_pane.active_tab_id, 2);
    assert_eq!(left_pane.tabs.len(), 2);
    assert!(left_pane.tab().expanded_directories.contains_key(&expanded));
    assert_eq!(
        left_pane.column_browser_viewport,
        ColumnBrowserViewport {
            offset_x: 365.0,
            width: 920.0,
        }
    );
    assert_eq!(
        left_pane
            .column_viewports
            .get(&expanded)
            .map(|viewport| (viewport.offset_y, viewport.height)),
        Some((12.0, 240.0))
    );
    assert_eq!(
        left_pane
            .list_viewport
            .map(|viewport| (viewport.offset_y, viewport.height)),
        Some((48.0, 320.0))
    );
    assert!(browser.preview_engine.preview.is_none());
    assert!(browser.properties.is_none());
    assert!(browser.preview_engine.preview_window.is_none());
    assert!(browser.properties_window.is_none());
    assert!(browser.settings_window.is_none());
}

#[test]
fn previous_session_restores_column_chain_from_deepest_directory() {
    let temp_dir = tempfile::tempdir().expect("create temp dir");
    let home = create_directory(&temp_dir, "home");
    let project = home.join("project");
    let source = project.join("src");
    fs::create_dir_all(&source).expect("create nested column directories");
    let selected_path = source.join("main.rs");
    let mut active_tab = tab_session(1, home.clone(), BrowserViewMode::Columns);
    active_tab.selected = Some(selected_path.clone());
    active_tab.selected_paths = HashSet::from([selected_path]);
    active_tab.deepest_open_column_directory = Some(source.clone());
    let snapshot = BrowserSessionSnapshot {
        panes: vec![BrowserPaneSession {
            id: BrowserPaneId::PRIMARY,
            tabs: vec![active_tab],
            active_tab_id: 1,
            column_browser_viewport: ColumnBrowserViewport::default(),
            column_viewports: HashMap::new(),
            list_viewport: None,
        }],
        layout: BrowserPaneLayout::Single {
            active: BrowserPaneId::PRIMARY,
        },
    };
    let mut user_config = config::default_user_config();
    user_config.startup_location_policy = StartupLocationPolicy::PreviousSession;
    user_config.save_view_state = user_config.startup_location_policy.saves_view_state();
    let (mut browser, _) = FileBrowser::new(config::ui_thread_startup_config());

    drop(browser.accept_startup_environment(startup_environment(
        home.clone(),
        user_config,
        temp_dir.path().join("state.sqlite"),
    )));
    drop(browser.accept_state_database(Ok(loaded_store(
        &temp_dir,
        Some(classify_previous_session(
            home.clone(),
            SavedBrowserSession::Restorable(snapshot),
        )),
    ))));

    assert_eq!(browser.tab().current_directory().unwrap(), home.clone());
    assert_eq!(
        browser.tab().deepest_open_column_directory.as_ref(),
        Some(&source)
    );
    assert!(browser
        .tab()
        .expanded_directories
        .get(&project)
        .is_some_and(|expanded| matches!(expanded.status, ExpandedDirectoryStatus::Loading)));
    assert!(browser
        .tab()
        .expanded_directories
        .get(&source)
        .is_some_and(|expanded| matches!(expanded.status, ExpandedDirectoryStatus::Loading)));
    assert_eq!(
        crate::three_column_view::column_directories(&browser),
        vec![home, project, source]
    );
}

#[test]
fn previous_session_without_saved_state_falls_back_home_with_error() {
    let temp_dir = tempfile::tempdir().expect("create temp dir");
    let home = create_directory(&temp_dir, "home");
    let mut user_config = config::default_user_config();
    user_config.startup_location_policy = StartupLocationPolicy::PreviousSession;
    user_config.save_view_state = user_config.startup_location_policy.saves_view_state();
    let (mut browser, _) = FileBrowser::new(config::ui_thread_startup_config());

    drop(browser.accept_startup_environment(startup_environment(
        home.clone(),
        user_config,
        temp_dir.path().join("state.sqlite"),
    )));
    drop(browser.accept_state_database(Ok(loaded_store(
        &temp_dir,
        Some(classify_previous_session(
            home.clone(),
            SavedBrowserSession::Missing,
        )),
    ))));

    assert!(browser
        .current_error()
        .is_some_and(|error| error.contains("No saved view state was found")));
}

#[test]
fn previous_session_with_invalid_directories_falls_back_home_with_error() {
    let temp_dir = tempfile::tempdir().expect("create temp dir");
    let home = create_directory(&temp_dir, "home");
    let missing = temp_dir.path().join("missing");
    let snapshot = BrowserSessionSnapshot {
        panes: vec![BrowserPaneSession {
            id: BrowserPaneId::PRIMARY,
            tabs: vec![tab_session(0, missing, BrowserViewMode::List)],
            active_tab_id: 0,
            column_browser_viewport: ColumnBrowserViewport::default(),
            column_viewports: HashMap::new(),
            list_viewport: None,
        }],
        layout: BrowserPaneLayout::Single {
            active: BrowserPaneId::PRIMARY,
        },
    };
    let mut user_config = config::default_user_config();
    user_config.startup_location_policy = StartupLocationPolicy::PreviousSession;
    user_config.save_view_state = user_config.startup_location_policy.saves_view_state();
    let (mut browser, _) = FileBrowser::new(config::ui_thread_startup_config());

    drop(browser.accept_startup_environment(startup_environment(
        home.clone(),
        user_config,
        temp_dir.path().join("state.sqlite"),
    )));
    drop(browser.accept_state_database(Ok(loaded_store(
        &temp_dir,
        Some(classify_previous_session(
            home.clone(),
            SavedBrowserSession::Restorable(snapshot),
        )),
    ))));

    assert!(browser
        .current_error()
        .is_some_and(|error| error.contains("Saved view state could not be restored")));
}

#[test]
fn previous_session_falls_back_home_when_operation_store_fails() {
    let temp_dir = tempfile::tempdir().expect("create temp dir");
    let home = create_directory(&temp_dir, "home");
    let mut user_config = config::default_user_config();
    user_config.startup_location_policy = StartupLocationPolicy::PreviousSession;
    user_config.save_view_state = user_config.startup_location_policy.saves_view_state();
    let (mut browser, _) = FileBrowser::new(config::ui_thread_startup_config());

    drop(browser.accept_startup_environment(startup_environment(
        home.clone(),
        user_config,
        temp_dir.path().join("state.sqlite"),
    )));
    drop(browser.accept_state_database(Err("state database is unavailable".to_owned())));

    assert!(browser
        .current_error()
        .is_some_and(|error| error.contains("Failed to restore saved view state")));
}

fn started_browser(
    launch_request: ApplicationLaunchRequest,
    policy: StartupLocationPolicy,
    root: &TempDir,
) -> FileBrowser {
    let mut user_config = config::default_user_config();
    user_config.startup_location_policy = policy;
    user_config.startup_custom_directory = root.path().join("custom");
    let (mut browser, _) =
        FileBrowser::new_with_launch_request(config::ui_thread_startup_config(), launch_request);
    assert!(!browser.accepts_desktop_requests());
    drop(browser.accept_startup_environment(startup_environment(
        root.path().join("home"),
        user_config,
        root.path().join("state.sqlite"),
    )));
    browser
}

#[test]
fn desktop_requests_wait_until_the_startup_location_is_shown() {
    let temp_dir = tempfile::tempdir().expect("create temp dir");
    let home = create_directory(&temp_dir, "home");
    let custom = create_directory(&temp_dir, "custom");
    let configured = || ApplicationLaunchRequest::ConfiguredStartup;

    let browser = started_browser(configured(), StartupLocationPolicy::Home, &temp_dir);
    assert!(browser.accepts_desktop_requests());

    let explicit =
        ApplicationLaunchRequest::ExplicitWorkspace(ExplicitWorkspace::from_desktop_workspace(
            LocalWorkspaceRequest::from_cli_paths(vec![custom]).expect("classify workspace"),
        ));
    let browser = started_browser(explicit, StartupLocationPolicy::PreviousSession, &temp_dir);
    assert!(browser.accepts_desktop_requests());

    let mut browser = started_browser(
        configured(),
        StartupLocationPolicy::CustomDirectory,
        &temp_dir,
    );
    assert!(!browser.accepts_desktop_requests());
    let classified = classify_startup_session(
        browser.startup_session_plan_request(&home),
        SavedBrowserSession::Missing,
    );
    drop(browser.accept_startup_plan(classified));
    assert!(browser.accepts_desktop_requests());

    let mut browser = started_browser(
        configured(),
        StartupLocationPolicy::PreviousSession,
        &temp_dir,
    );
    assert!(!browser.accepts_desktop_requests());
    drop(browser.accept_state_database(Ok(loaded_store(
        &temp_dir,
        Some(classify_previous_session(
            home.clone(),
            SavedBrowserSession::Missing,
        )),
    ))));
    assert!(browser.accepts_desktop_requests());

    let mut browser = started_browser(
        configured(),
        StartupLocationPolicy::PreviousSession,
        &temp_dir,
    );
    drop(browser.accept_state_database(Err("state database is unavailable".to_owned())));
    assert!(browser.accepts_desktop_requests());
}

#[test]
fn startup_location_follows_the_settings_read_at_launch() {
    let temp_dir = tempfile::tempdir().expect("create temp dir");
    let home = create_directory(&temp_dir, "home");
    let previous = create_directory(&temp_dir, "previous");
    let snapshot = BrowserSessionSnapshot {
        panes: vec![BrowserPaneSession {
            id: BrowserPaneId::PRIMARY,
            tabs: vec![tab_session(0, previous.clone(), BrowserViewMode::List)],
            active_tab_id: 0,
            column_browser_viewport: ColumnBrowserViewport::default(),
            column_viewports: HashMap::new(),
            list_viewport: None,
        }],
        layout: BrowserPaneLayout::Single {
            active: BrowserPaneId::PRIMARY,
        },
    };
    let mut browser = started_browser(
        ApplicationLaunchRequest::ConfiguredStartup,
        StartupLocationPolicy::PreviousSession,
        &temp_dir,
    );

    drop(browser.select_startup_location_policy(StartupLocationPolicy::Home));
    drop(browser.accept_state_database(Ok(loaded_store(
        &temp_dir,
        Some(classify_previous_session(
            home,
            SavedBrowserSession::Restorable(snapshot),
        )),
    ))));

    assert_eq!(browser.tab().current_directory().unwrap(), previous);
    assert!(browser.accepts_desktop_requests());
}

#[test]
fn loaded_user_config_applies_saved_theme_selection() {
    let (mut browser, _) = FileBrowser::new(config::ui_thread_startup_config());
    let mut user_config = config::default_user_config();
    user_config.theme_mode = ThemeMode::Dark;
    user_config.color_scheme = ColorSchemePreset::Nord;

    drop(browser.accept_startup_environment(startup_environment(
        PathBuf::from("/home/user"),
        user_config,
        PathBuf::from("/tmp/state.sqlite"),
    )));

    assert!(
        browser
            .application_theme
            .active(
                browser.user_config.theme_mode,
                browser.user_config.color_scheme
            )
            .extended_palette()
            .is_dark
    );
    assert_eq!(browser.user_config.theme_mode, ThemeMode::Dark);
    assert_eq!(browser.user_config.color_scheme, ColorSchemePreset::Nord);
}

#[test]
fn startup_marks_only_auto_connect_network_connections_connecting() {
    let (mut browser, _) = FileBrowser::new(config::ui_thread_startup_config());
    let auto_connection = NetworkConnection::new(
        NetworkConnectionId::new("auto"),
        "Auto",
        NetworkProtocol::Smb,
        "smb://server/auto",
    )
    .unwrap();
    let manual_connection = NetworkConnection::new(
        NetworkConnectionId::new("manual"),
        "Manual",
        NetworkProtocol::Smb,
        "smb://server/manual",
    )
    .unwrap();
    let auto_id = auto_connection.id.clone();
    let manual_id = manual_connection.id.clone();
    let mut user_config = config::default_user_config();
    user_config.network_connections = vec![
        SavedNetworkConnection::new(auto_connection, true),
        SavedNetworkConnection::new(manual_connection, false),
    ];

    drop(browser.accept_startup_environment(startup_environment(
        PathBuf::from("/home/user"),
        user_config,
        PathBuf::from("/tmp/state.sqlite"),
    )));

    assert_eq!(
        browser.tab().current_directory().unwrap(),
        PathBuf::from("/home/user")
    );
    assert!(browser.network_connections.is_pending(&auto_id));
    assert!(!browser.network_connections.is_pending(&manual_id));
    assert!(matches!(
        browser
            .network_connections
            .entry(&auto_id)
            .map(|entry| &entry.state),
        Some(NetworkMountState::Connecting)
    ));
    assert!(matches!(
        browser
            .network_connections
            .entry(&manual_id)
            .map(|entry| &entry.state),
        Some(NetworkMountState::Disconnected)
    ));
}
