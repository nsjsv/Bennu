//! 数据库里存的偏好：存了读回来一样，坏的、旧的、越界的按规矩换掉。

use super::*;

#[test]
fn user_preferences_round_trip_through_sqlite() {
    let temp_dir = tempfile::tempdir().expect("create temp state dir");
    let state_database_path = temp_dir.path().join("state.sqlite");
    let store = UserSettingsStore::new(&state_database_path).expect("create state store");
    let app_config = AppConfig {
        rendering_gpu_preference: RenderingGpuPreference::HighPerformanceGpu,
        search_index_enabled: false,
    };
    let mut config = default_user_config();
    config.show_hidden_files = true;
    config.language_setting = UiLanguageSetting::Chinese;
    config.sidebar_width = 245.0;
    config.sidebar_favorites = Some(vec![SidebarFavoriteConfig {
        label: "Projects".to_owned(),
        path: PathBuf::from("/srv/projects"),
    }]);
    config.network_connections = vec![SavedNetworkConnection::new(
        NetworkConnection::new(
            NetworkConnectionId::new("nas"),
            "NAS",
            NetworkProtocol::Smb,
            "smb://server/share",
        )
        .unwrap(),
        true,
    )];
    config.startup_location_policy = StartupLocationPolicy::PreviousSession;
    config.startup_custom_directory = PathBuf::from("/workspace");
    config.save_view_state = config.startup_location_policy.saves_view_state();
    config.browser_view_mode = BrowserViewMode::List;
    config
        .window_controls
        .set_visibility(WindowControlKind::Minimize, WindowControlVisibility::Hidden);
    config
        .window_controls
        .place(WindowControlKind::Close, WindowControlSide::Left, None);
    config.icons_view_density = ViewDensityLevel::from_index(6);
    config
        .list_view_preferences
        .set_column_visible(ListColumnKind::Kind, false);
    config
        .list_view_preferences
        .set_column_visible(ListColumnKind::Owner, true);
    config
        .list_view_preferences
        .set_column_width(ListColumnKind::Name, 280.0);
    config
        .list_view_preferences
        .set_column_width(ListColumnKind::Owner, 140.0);
    config
        .list_view_preferences
        .move_column_before(ListColumnKind::Owner, Some(ListColumnKind::Name));
    config
        .list_view_preferences
        .set_sort(crate::model::ListSortPreference {
            field: file_core::SortField::Size,
            direction: file_core::SortDirection::Ascending,
        });
    config.list_directory_size_display_mode = ListDirectorySizeDisplayMode::RecursiveTotalSize;
    config.terminal_emulator =
        TerminalChoice::DesktopEntry("com.system76.CosmicTerm.desktop".to_owned());
    config.network_list_thumbnail_downloads_enabled = true;
    config
        .preview_size_limits
        .set_limit(crate::config::PreviewSizeLimitKind::Sqlite, 8 * 1024 * 1024);
    config.search_history.record_submission("report");
    config.search_history.record_submission("images");
    config.super_box_history.record_submission("g:~/下载");
    config.super_box_mode = crate::super_box::BoxMode::Path;
    config.super_box_found_in_columns = crate::super_box::FoundInColumns::OpenFile;
    config.last_search_scope = Some(LastSearchScope::Directory(PathBuf::from("/srv/projects")));
    config.shortcuts.set_keys(
        ShortcutAction::FocusPathInput,
        vec![KeyPress::from_config_value("Ctrl+Alt+L").unwrap()],
    );
    config.sidebar_visible = false;

    save_user_preferences(
        &store,
        &bennu_state::PreferencesChange {
            seen: default_user_config().user_preferences(),
            current: config.user_preferences(),
        },
    )
    .expect("save preferences");

    let loaded = user_config_loading::load_user_config_from_sources(
        app_config.clone(),
        &state_database_path,
        None,
    );
    assert_eq!(loaded.recovery, None);
    let loaded = loaded.config;
    assert!(!loaded.sidebar_visible);

    assert_eq!(
        loaded.rendering_gpu_preference,
        app_config.rendering_gpu_preference
    );
    assert!(loaded.show_hidden_files);
    assert_eq!(loaded.language_setting, UiLanguageSetting::Chinese);
    assert_eq!(loaded.sidebar_width, 245.0);
    assert_eq!(loaded.sidebar_favorites, config.sidebar_favorites);
    assert_eq!(loaded.network_connections, config.network_connections);
    assert_eq!(
        loaded.startup_location_policy,
        StartupLocationPolicy::PreviousSession
    );
    assert_eq!(loaded.startup_custom_directory, PathBuf::from("/workspace"));
    assert!(loaded.save_view_state);
    assert_eq!(loaded.browser_view_mode, BrowserViewMode::List);
    assert_eq!(loaded.window_controls, config.window_controls);
    assert_eq!(loaded.icons_view_density.icon_grid_size(), 160);
    let loaded_columns = loaded
        .list_view_preferences
        .columns()
        .iter()
        .map(|column| (column.kind, column.visible, column.width))
        .collect::<Vec<_>>();
    assert_eq!(loaded_columns[0].0, ListColumnKind::Owner);
    assert!(loaded_columns[0].1);
    assert_eq!(loaded_columns[0].2, 140.0);
    assert_eq!(loaded_columns[1].0, ListColumnKind::Name);
    assert_eq!(loaded_columns[1].2, 280.0);
    assert!(loaded
        .list_view_preferences
        .columns()
        .iter()
        .find(|column| column.kind == ListColumnKind::Kind)
        .is_some_and(|column| !column.visible));
    assert_eq!(loaded.list_view_preferences.sort().field, SortField::Size);
    assert_eq!(
        loaded.list_view_preferences.sort().direction,
        SortDirection::Ascending
    );
    assert_eq!(
        loaded.list_directory_size_display_mode,
        ListDirectorySizeDisplayMode::RecursiveTotalSize
    );
    assert_eq!(
        loaded.terminal_emulator,
        TerminalChoice::DesktopEntry("com.system76.CosmicTerm.desktop".to_owned())
    );
    assert!(loaded.network_list_thumbnail_downloads_enabled);
    assert_eq!(loaded.preview_size_limits.sqlite_bytes, 8 * 1024 * 1024);
    assert_eq!(loaded.search_history.entries(), ["images", "report"]);
    assert_eq!(loaded.super_box_history.entries(), ["g:~/下载"]);
    assert_eq!(loaded.super_box_mode, crate::super_box::BoxMode::Path);
    assert_eq!(
        loaded.super_box_found_in_columns,
        crate::super_box::FoundInColumns::OpenFile
    );
    assert_eq!(
        loaded.last_search_scope,
        Some(LastSearchScope::Directory(PathBuf::from("/srv/projects")))
    );
    assert_eq!(
        loaded
            .shortcuts
            .live(|_| false)
            .keys(ShortcutAction::FocusPathInput),
        [KeyPress::from_config_value("Ctrl+Alt+L").unwrap()]
    );
}

#[test]
fn stored_window_controls_are_normalized_at_config_boundary() {
    let default = default_user_config();
    let mut stored = default.user_preferences().to_stored();
    stored.window_controls = vec![
        StoredWindowControlPlacement {
            kind: "close".to_owned(),
            side: "left".to_owned(),
            visible: false,
        },
        StoredWindowControlPlacement {
            kind: "close".to_owned(),
            side: "right".to_owned(),
            visible: true,
        },
        StoredWindowControlPlacement {
            kind: "minimize".to_owned(),
            side: "invalid".to_owned(),
            visible: false,
        },
        StoredWindowControlPlacement {
            kind: "future-control".to_owned(),
            side: "left".to_owned(),
            visible: true,
        },
    ];

    let preferences = UserPreferences::from_stored(stored, &default).preferences;

    assert_eq!(preferences.window_controls.placements().len(), 3);
    let close = preferences
        .window_controls
        .placement(WindowControlKind::Close);
    assert_eq!(close.side(), WindowControlSide::Left);
    assert!(close.visibility().is_visible());
    let minimize = preferences
        .window_controls
        .placement(WindowControlKind::Minimize);
    assert_eq!(minimize.side(), WindowControlSide::Right);
    assert_eq!(minimize.visibility(), WindowControlVisibility::Hidden);
    assert_eq!(
        preferences
            .window_controls
            .placement(WindowControlKind::MaximizeRestore)
            .side(),
        WindowControlSide::Right
    );
}

#[test]
fn stored_preferences_drop_removed_list_columns_and_restore_supported_defaults() {
    let default = default_user_config();
    let mut stored = default.user_preferences().to_stored();
    stored.list_view_columns = vec![
        StoredListViewColumn {
            kind: "name".to_owned(),
            width: 280.0,
            visible: true,
        },
        StoredListViewColumn {
            kind: "extension".to_owned(),
            width: 150.0,
            visible: true,
        },
        StoredListViewColumn {
            kind: "size".to_owned(),
            width: 88.0,
            visible: true,
        },
    ];

    let preferences = UserPreferences::from_stored(stored, &default).preferences;

    assert_eq!(
        preferences
            .list_view_preferences
            .columns()
            .iter()
            .map(|column| column.kind)
            .collect::<Vec<_>>(),
        vec![
            ListColumnKind::Name,
            ListColumnKind::Location,
            ListColumnKind::Modified,
            ListColumnKind::Size,
            ListColumnKind::Kind,
            ListColumnKind::Owner,
            ListColumnKind::Group,
            ListColumnKind::Permissions,
            ListColumnKind::Accessed,
            ListColumnKind::Created,
            ListColumnKind::Changed,
            ListColumnKind::Tags,
        ]
    );
    assert!(preferences
        .list_view_preferences
        .columns()
        .iter()
        .find(|column| column.kind == ListColumnKind::Name)
        .is_some_and(|column| column.visible));
}

#[test]
fn stored_preferences_skip_password_bearing_network_connections() {
    let default = default_user_config();
    let mut stored = default.user_preferences().to_stored();
    stored.network_connections = vec![
        StoredNetworkConnection {
            id: "bad".to_owned(),
            label: "Bad".to_owned(),
            protocol: "webdav".to_owned(),
            uri: "davs://user:secret@example.test/docs".to_owned(),
            auto_connect: true,
        },
        StoredNetworkConnection {
            id: "good".to_owned(),
            label: "Good".to_owned(),
            protocol: "smb".to_owned(),
            uri: "smb://server/share".to_owned(),
            auto_connect: false,
        },
    ];

    let preferences = UserPreferences::from_stored(stored, &default).preferences;

    assert_eq!(preferences.network_connections.len(), 1);
    assert_eq!(
        preferences.network_connections[0].connection.id.as_str(),
        "good"
    );
}

#[test]
fn stored_preferences_derive_view_state_saving_from_startup_location() {
    let default = default_user_config();
    let mut stored = default.user_preferences().to_stored();
    stored.startup_location = "custom".to_owned();
    stored.save_view_state = true;

    let preferences = UserPreferences::from_stored(stored, &default).preferences;

    assert_eq!(
        preferences.startup_location_policy,
        StartupLocationPolicy::CustomDirectory
    );
    assert!(!preferences.save_view_state);
}

#[test]
fn stored_preferences_invalid_language_setting_falls_back_to_system() {
    let default = default_user_config();
    let mut stored = default.user_preferences().to_stored();
    stored.language_setting = "unsupported".to_owned();

    let preferences = UserPreferences::from_stored(stored, &default).preferences;

    assert_eq!(preferences.language_setting, UiLanguageSetting::System);
}

#[test]
fn stored_preferences_default_list_directory_size_mode_is_item_count() {
    let default = default_user_config();
    let mut stored = default.user_preferences().to_stored();
    stored.list_directory_size_display_mode = "unknown".to_owned();

    let preferences = UserPreferences::from_stored(stored, &default).preferences;

    assert_eq!(
        preferences.list_directory_size_display_mode,
        ListDirectorySizeDisplayMode::ItemCount
    );
}

#[test]
fn icon_grid_mode_uses_stable_config_value() {
    assert_eq!(
        browser_view_mode_from_config_value("icons"),
        Some(BrowserViewMode::Icons)
    );
    assert_eq!(
        browser_view_mode_config_value(BrowserViewMode::Icons),
        "icons"
    );
}

#[test]
fn stored_icon_grid_size_is_normalized_at_config_boundary() {
    let default = default_user_config();
    let mut stored = default.user_preferences().to_stored();
    stored.icons_view_density = None;
    stored.icon_grid_size = Some(1);
    assert_eq!(
        UserPreferences::from_stored(stored.clone(), &default)
            .preferences
            .icons_view_density
            .icon_grid_size(),
        MIN_ICON_GRID_SIZE
    );

    stored.icon_grid_size = Some(u32::MAX);
    assert_eq!(
        UserPreferences::from_stored(stored, &default)
            .preferences
            .icons_view_density
            .icon_grid_size(),
        MAX_ICON_GRID_SIZE
    );
}

#[test]
fn stored_visible_column_count_is_normalized_at_config_boundary() {
    let default = default_user_config();
    let mut stored = default.user_preferences().to_stored();
    stored.visible_column_count = 0;
    assert_eq!(
        UserPreferences::from_stored(stored.clone(), &default)
            .preferences
            .visible_column_count,
        MIN_VISIBLE_COLUMN_COUNT
    );

    stored.visible_column_count = u32::MAX;
    assert_eq!(
        UserPreferences::from_stored(stored, &default)
            .preferences
            .visible_column_count,
        MAX_VISIBLE_COLUMN_COUNT
    );
}

#[test]
fn legacy_icon_grid_preferences_are_loaded_and_normalized() {
    let parsed = legacy_toml::parse_toml_user_config(
        "browser_view_mode = \"icons\"\nicon_grid_size = 1000\n",
        default_user_config(),
    );

    assert_eq!(parsed.browser_view_mode, BrowserViewMode::Icons);
    assert_eq!(
        parsed.icons_view_density.icon_grid_size(),
        MAX_ICON_GRID_SIZE
    );
    assert_eq!(parsed.icons_view_density.index(), 8);

    let parsed = legacy_toml::parse_toml_user_config(
        "icon_grid_size = 80\ncolumns_view_density = 255\nlist_view_density = -1\nicons_view_density = 4\n",
        default_user_config(),
    );
    assert_eq!(
        (
            parsed.columns_view_density.index(),
            parsed.list_view_density.index(),
            parsed.icons_view_density.index(),
        ),
        (8, 0, 4)
    );
}
