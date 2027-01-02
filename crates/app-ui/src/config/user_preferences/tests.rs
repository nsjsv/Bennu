use super::*;
use crate::config::{StoredFavoriteTransferDevice, StoredMenuButtons, StoredToolbarIconSource};
use crate::model::FileAreaMenuItem;

#[test]
fn retired_color_schemes_are_read_as_their_successor_without_a_warning() {
    for (retired, successor) in [
        ("catppuccin-frappe", ColorSchemePreset::Catppuccin),
        ("gruvbox-hard", ColorSchemePreset::Gruvbox),
        ("tokyo-night-storm", ColorSchemePreset::TokyoNight),
        ("github-dimmed", ColorSchemePreset::Default),
        ("custom", ColorSchemePreset::Default),
    ] {
        let mut stored = UserPreferences::from_user_config(&default_user_config()).to_stored();
        stored.theme_mode = "dark".to_owned();
        stored.color_scheme = retired.to_owned();

        let interpreted = UserPreferences::from_stored(stored, &default_user_config());

        assert_eq!(interpreted.preferences.color_scheme, successor, "{retired}");
        // 用户选的深浅不会因为配色退役被一起重置。
        assert_eq!(interpreted.preferences.theme_mode, ThemeMode::Dark);
        assert!(interpreted.unrecognized.into_keys().is_empty(), "{retired}");
        assert_eq!(
            interpreted.preferences.to_stored().color_scheme,
            successor.config_value()
        );
    }
}

#[test]
fn sidebar_style_round_trips_and_an_unknown_value_falls_back_to_embedded() {
    let mut config = default_user_config();
    config.sidebar_style = SidebarStyle::Floating;
    let stored = UserPreferences::from_user_config(&config).to_stored();
    assert_eq!(stored.sidebar_style, "floating");
    let interpreted = UserPreferences::from_stored(stored, &default_user_config());
    assert_eq!(
        interpreted.preferences.sidebar_style,
        SidebarStyle::Floating
    );
    assert!(interpreted.unrecognized.into_keys().is_empty());

    let mut stored = UserPreferences::from_user_config(&default_user_config()).to_stored();
    stored.sidebar_style = "glass".to_owned();
    let interpreted = UserPreferences::from_stored(stored, &default_user_config());
    assert_eq!(
        interpreted.preferences.sidebar_style,
        SidebarStyle::Embedded
    );
    assert_eq!(interpreted.unrecognized.into_keys(), vec!["sidebar_style"]);
}

#[test]
fn window_style_round_trips_and_a_value_out_of_range_falls_back_to_the_default() {
    let mut config = default_user_config();
    config.window_transparency = WindowTransparency::from_percent(7).expect("在范围里");
    config.corner_roundness = CornerRoundness::from_percent(0).expect("在范围里");
    let mut stored = UserPreferences::from_user_config(&config).to_stored();
    let interpreted = UserPreferences::from_stored(stored.clone(), &default_user_config());
    assert_eq!(
        interpreted.preferences.window_transparency,
        config.window_transparency
    );
    assert_eq!(
        interpreted.preferences.corner_roundness,
        config.corner_roundness
    );
    assert!(interpreted.unrecognized.into_keys().is_empty());

    stored.window_transparency = WindowTransparency::MAX_PERCENT + 1;
    stored.corner_roundness = CornerRoundness::MAX_PERCENT + 1;
    let interpreted = UserPreferences::from_stored(stored, &default_user_config());
    assert_eq!(
        interpreted.preferences.window_transparency,
        WindowTransparency::default()
    );
    assert_eq!(
        interpreted.preferences.corner_roundness,
        CornerRoundness::default()
    );
    assert_eq!(
        interpreted.unrecognized.into_keys(),
        vec!["window_transparency", "corner_roundness"]
    );
}

#[test]
fn file_icon_style_round_trips_and_old_records_get_the_colored_icons() {
    let mut config = default_user_config();
    assert_eq!(config.file_icon_style, FileIconStyle::Colored);
    config.file_icon_style = FileIconStyle::Monochrome;
    let stored = UserPreferences::from_user_config(&config).to_stored();
    assert_eq!(stored.file_icon_style.as_deref(), Some("monochrome"));
    let interpreted = UserPreferences::from_stored(stored, &default_user_config());
    assert_eq!(
        interpreted.preferences.file_icon_style,
        FileIconStyle::Monochrome
    );
    assert!(interpreted.unrecognized.into_keys().is_empty());

    // 加这个设置之前存下的记录没有这一项：用彩色图标，不算读不懂。
    let legacy = StoredUserPreferences::default();
    assert_eq!(legacy.file_icon_style, None);
    let interpreted = UserPreferences::from_stored(legacy, &default_user_config());
    assert_eq!(
        interpreted.preferences.file_icon_style,
        FileIconStyle::Colored
    );
    assert!(!interpreted
        .unrecognized
        .into_keys()
        .contains(&"file_icon_style"));

    let mut stored = UserPreferences::from_user_config(&default_user_config()).to_stored();
    stored.file_icon_style = Some("rainbow".to_owned());
    let interpreted = UserPreferences::from_stored(stored, &default_user_config());
    assert_eq!(
        interpreted.preferences.file_icon_style,
        FileIconStyle::Colored
    );
    assert_eq!(
        interpreted.unrecognized.into_keys(),
        vec!["file_icon_style"]
    );
}

#[test]
fn an_unknown_color_scheme_still_counts_as_unreadable() {
    let mut stored = UserPreferences::from_user_config(&default_user_config()).to_stored();
    stored.color_scheme = "sepia".to_owned();

    let interpreted = UserPreferences::from_stored(stored, &default_user_config());

    assert_eq!(
        interpreted.preferences.color_scheme,
        ColorSchemePreset::Default
    );
    assert_eq!(interpreted.unrecognized.into_keys(), vec!["color_scheme"]);
}

#[test]
fn file_grouping_roundtrips_and_legacy_missing_field_falls_back_to_none() {
    let default = default_user_config();
    let mut config = default.clone();
    config.file_grouping = FileGroupingMode::Kind;

    let stored = config.user_preferences().to_stored();
    assert_eq!(stored.file_grouping.as_deref(), Some("kind"));
    let restored = UserPreferences::from_stored(stored, &default).preferences;
    assert_eq!(restored.file_grouping, FileGroupingMode::Kind);

    // 旧版本记录没有该字段：回退默认（无分组），而不是误开启分组。
    let legacy = StoredUserPreferences::default();
    assert_eq!(legacy.file_grouping, None);
    let restored = UserPreferences::from_stored(legacy, &default).preferences;
    assert_eq!(restored.file_grouping, FileGroupingMode::None);

    // 落盘值为 "none"（用户显式关闭）与缺字段回退结果一致。
    let mut explicit_none = default_user_config().user_preferences().to_stored();
    explicit_none.file_grouping = Some("none".to_owned());
    let restored = UserPreferences::from_stored(explicit_none, &default).preferences;
    assert_eq!(restored.file_grouping, FileGroupingMode::None);
}

#[test]
fn theme_selection_roundtrips_through_stored_preferences() {
    for color_scheme in ColorSchemePreset::ALL {
        let mut config = default_user_config();
        config.theme_mode = ThemeMode::Dark;
        config.color_scheme = color_scheme;

        let stored = config.user_preferences().to_stored();
        let restored = UserPreferences::from_stored(stored, &default_user_config()).preferences;

        assert_eq!(restored.theme_mode, ThemeMode::Dark);
        assert_eq!(restored.color_scheme, color_scheme);
    }
}

#[test]
fn the_right_dock_roundtrips() {
    let default = default_user_config();
    let mut config = default.clone();
    let (layout, _) = crate::right_dock::RightDockLayout::from_parts(
        true,
        480.0,
        false,
        [(vec!["info", "preview"], 1, 600), (vec![], 0, 1)],
    );
    config.right_dock = layout;

    let stored = config.user_preferences().to_stored();
    let interpreted = UserPreferences::from_stored(stored, &default);

    assert_eq!(interpreted.preferences.right_dock, config.right_dock);
    assert!(interpreted.unrecognized.into_keys().is_empty());
}

#[test]
fn the_old_right_panel_becomes_the_same_layout() {
    let default = default_user_config();
    let mut legacy = StoredUserPreferences::default();
    legacy.right_preview_panel_open = true;
    legacy.right_preview_panel_width = Some(480.0);
    legacy.right_preview_preview_ratio = Some(0.8);

    let restored = UserPreferences::from_stored(legacy, &default).preferences;

    assert_eq!(
        restored.right_dock,
        crate::right_dock::RightDockLayout::from_previous_panel(true, 480.0, 0.8)
    );
    // 更早的数据连宽度都没有：默认宽度、默认比例、不显示。
    let restored =
        UserPreferences::from_stored(StoredUserPreferences::default(), &default).preferences;
    assert_eq!(
        restored.right_dock,
        crate::right_dock::RightDockLayout::default()
    );
}

#[test]
fn a_panel_this_version_does_not_know_is_dropped_and_reported() {
    let default = default_user_config();
    let mut stored = default.user_preferences().to_stored();
    stored.right_dock = Some(crate::config::StoredRightDock {
        visible: true,
        width: 320.0,
        locked: true,
        groups: vec![crate::config::StoredDockGroup {
            panels: vec!["preview".into(), "from-a-newer-version".into()],
            active: 0,
            portion: 1000,
        }],
    });

    let interpreted = UserPreferences::from_stored(stored, &default);

    assert!(interpreted
        .preferences
        .right_dock
        .contains(crate::right_dock::DockPanel::Preview));
    assert_eq!(interpreted.unrecognized.into_keys(), vec!["right_dock"]);
}

#[test]
fn invalid_theme_selection_falls_back_to_current_defaults() {
    for (theme_mode, color_scheme) in [("sepia", "claude"), ("dark", "unknown")] {
        let mut stored = StoredUserPreferences::default();
        stored.theme_mode = theme_mode.to_owned();
        stored.color_scheme = color_scheme.to_owned();

        let restored = UserPreferences::from_stored(stored, &default_user_config()).preferences;

        assert_eq!(restored.theme_mode, ThemeMode::Automatic);
        assert_eq!(restored.color_scheme, ColorSchemePreset::Default);
    }
}

#[test]
fn density_levels_roundtrip_independently() {
    let default = default_user_config();
    let mut config = default.clone();
    config.columns_view_density = ViewDensityLevel::from_index(1);
    config.list_view_density = ViewDensityLevel::from_index(4);
    config.icons_view_density = ViewDensityLevel::from_index(6);
    config.compact_view_density = ViewDensityLevel::from_index(0);
    config.tiles_view_density = ViewDensityLevel::from_index(3);
    config.content_view_density = ViewDensityLevel::from_index(5);

    let stored = config.user_preferences().to_stored();
    let restored = UserPreferences::from_stored(stored, &default).preferences;
    assert_eq!(restored.columns_view_density.index(), 1);
    assert_eq!(restored.list_view_density.index(), 4);
    assert_eq!(restored.icons_view_density.index(), 6);
    assert_eq!(restored.compact_view_density.index(), 0);
    assert_eq!(restored.tiles_view_density.index(), 3);
    assert_eq!(restored.content_view_density.index(), 5);
}

#[test]
fn every_view_comes_back_as_the_one_last_used() {
    let default = default_user_config();
    for view_mode in BrowserViewMode::ALL {
        let mut config = default.clone();
        config.browser_view_mode = view_mode;
        let stored = config.user_preferences().to_stored();
        let restored = UserPreferences::from_stored(stored, &default).preferences;
        assert_eq!(restored.browser_view_mode, view_mode);
    }
}

#[test]
fn density_boundary_migrates_legacy_values_and_clamps_new_indexes() {
    let default = default_user_config();

    let mut stored = default.user_preferences().to_stored();
    stored.columns_view_density = None;
    stored.list_view_density = None;
    stored.icons_view_density = None;
    stored.icon_grid_size = Some(120);
    let migrated = UserPreferences::from_stored(stored, &default).preferences;
    assert_eq!(migrated.columns_view_density, ViewDensityLevel::DEFAULT);
    assert_eq!(migrated.list_view_density, ViewDensityLevel::DEFAULT);
    assert_eq!(migrated.icons_view_density.index(), 4);

    let mut stored = migrated.to_stored();
    stored.columns_view_density = Some(u8::MAX);
    stored.list_view_density = Some(0);
    stored.icons_view_density = Some(u8::MAX);
    let normalized = UserPreferences::from_stored(stored, &default).preferences;
    assert_eq!(normalized.columns_view_density.index(), 8);
    assert_eq!(normalized.list_view_density.index(), 0);
    assert_eq!(normalized.icons_view_density.index(), 8);

    let mut stored = normalized.to_stored();
    stored.icons_view_density = Some(1);
    stored.icon_grid_size = Some(192);
    let preferred = UserPreferences::from_stored(stored, &default).preferences;
    assert_eq!(preferred.icons_view_density.index(), 1);
}

#[test]
fn legacy_icon_grid_size_is_read_but_never_written_back() {
    let default = default_user_config();
    let mut legacy = serde_json::to_value(default.user_preferences().to_stored())
        .expect("serialize stored preferences");
    let object = legacy.as_object_mut().expect("preferences object");
    object.remove("icons_view_density");
    object.insert("icon_grid_size".to_owned(), 160.into());
    let stored: StoredUserPreferences =
        serde_json::from_value(legacy).expect("legacy preferences parse");

    let migrated = UserPreferences::from_stored(stored, &default).preferences;
    assert_eq!(migrated.icons_view_density.index(), 6);

    let rewritten = serde_json::to_value(migrated.to_stored()).expect("serialize migrated");
    assert!(rewritten.get("icon_grid_size").is_none());
    assert_eq!(rewritten["icons_view_density"], 6);
}

#[test]
fn hand_pointer_on_controls_is_off_for_old_settings_and_survives_a_round_trip_when_on() {
    let default = default_user_config();
    assert!(!default.hand_pointer_on_controls);

    // 旧版本写下的设置里没有这个键。
    let mut old = serde_json::to_value(default.user_preferences().to_stored())
        .expect("serialize stored preferences");
    old.as_object_mut()
        .expect("preferences object")
        .remove("hand_pointer_on_controls")
        .expect("the key is written");
    let stored: StoredUserPreferences = serde_json::from_value(old).expect("old preferences parse");
    let loaded = UserPreferences::from_stored(stored, &default).preferences;
    assert!(!loaded.hand_pointer_on_controls);

    let mut config = default.clone();
    config.hand_pointer_on_controls = true;
    config.gpu_use = bennu_tondo::GpuUse::Off;
    let stored = UserPreferences::from_user_config(&config).to_stored();
    assert_eq!(stored.hand_pointer_on_controls, Some(true));
    let interpreted = UserPreferences::from_stored(stored, &default);
    assert!(interpreted.unrecognized.into_keys().is_empty());
    let mut reloaded = default.clone();
    interpreted.preferences.apply_to_user_config(&mut reloaded);
    assert!(reloaded.hand_pointer_on_controls);
    assert_eq!(reloaded.gpu_use, bennu_tondo::GpuUse::Off);
}

#[test]
fn animations_stay_on_for_old_settings_and_survive_a_round_trip_when_off() {
    let default = default_user_config();
    let untouched = UserPreferences::from_stored(StoredUserPreferences::default(), &default);
    assert!(untouched.preferences.animations);

    let mut config = default.clone();
    config.animations = false;
    let stored = UserPreferences::from_user_config(&config).to_stored();
    let mut reloaded = default.clone();
    UserPreferences::from_stored(stored, &default)
        .preferences
        .apply_to_user_config(&mut reloaded);
    assert!(!reloaded.animations);
}

#[test]
fn transfer_receive_switch_and_port_roundtrip() {
    let mut config = default_user_config();
    config.transfer_receive_enabled = false;
    config.transfer_port = 50000;

    let stored = UserPreferences::from_user_config(&config).to_stored();
    let interpreted = UserPreferences::from_stored(stored, &default_user_config());

    assert!(!interpreted.preferences.transfer_receive_enabled);
    assert_eq!(interpreted.preferences.transfer_port, 50000);
    assert!(interpreted.unrecognized.into_keys().is_empty());
}

#[test]
fn legacy_preferences_keep_receiving_on_the_default_port() {
    // 用真实配置写出的文档：`StoredUserPreferences::default()` 的占位值本身就有读不懂的键。
    let current = UserPreferences::from_user_config(&default_user_config()).to_stored();
    let mut payload = serde_json::to_value(current).unwrap();
    let object = payload.as_object_mut().expect("preferences payload object");
    object.remove("transfer_receive_enabled");
    object.remove("transfer_port");
    let legacy: StoredUserPreferences = serde_json::from_value(payload).unwrap();

    let interpreted = UserPreferences::from_stored(legacy, &default_user_config());

    assert!(interpreted.preferences.transfer_receive_enabled);
    assert_eq!(
        interpreted.preferences.transfer_port,
        local_send::DEFAULT_PORT
    );
    assert!(interpreted.unrecognized.into_keys().is_empty());
}

#[test]
fn stored_privileged_port_falls_back_to_the_default_and_is_reported() {
    let mut stored = UserPreferences::from_user_config(&default_user_config()).to_stored();
    stored.transfer_port = 80;

    let interpreted = UserPreferences::from_stored(stored, &default_user_config());

    assert_eq!(
        interpreted.preferences.transfer_port,
        local_send::DEFAULT_PORT
    );
    assert_eq!(interpreted.unrecognized.into_keys(), vec!["transfer_port"]);
}

/// 合并前存下的信任设备：没有地址、没有自定义名标记，fingerprint 是对方自报的（大小写不定）。
#[test]
fn trusted_devices_saved_before_favorites_existed_become_favorites() {
    let current = UserPreferences::from_user_config(&default_user_config()).to_stored();
    let mut payload = serde_json::to_value(current).unwrap();
    payload["transfer_trusted_devices"] = serde_json::json!([
        {"fingerprint": "ab12cd", "alias": "Phone", "added_at": "2026-10-01T00:00:00Z"},
    ]);
    let legacy: StoredUserPreferences = serde_json::from_value(payload).unwrap();

    let interpreted = UserPreferences::from_stored(legacy, &default_user_config());

    assert_eq!(
        interpreted.preferences.transfer_favorite_devices,
        vec![FavoriteTransferDevice {
            fingerprint: "AB12CD".to_owned(),
            alias: "Phone".to_owned(),
            custom_alias: false,
            address: None,
            device_type: None,
            added_at: "2026-10-01T00:00:00Z".to_owned(),
            hidden_in_sidebar: false,
        }]
    );
    assert!(interpreted.unrecognized.into_keys().is_empty());
}

#[test]
fn favorites_keep_what_was_set_about_them_across_saves() {
    let mut config = default_user_config();
    config.transfer_favorite_devices = vec![FavoriteTransferDevice {
        fingerprint: "AB12CD".to_owned(),
        alias: "Living room".to_owned(),
        custom_alias: true,
        address: Some("192.168.1.9:53318".parse().unwrap()),
        device_type: Some("mobile".to_owned()),
        added_at: String::new(),
        hidden_in_sidebar: true,
    }];
    config.sidebar_local_send_folded = true;
    config
        .sidebar_folded
        .toggle(bennu_sidebar::SidebarSection::Network);

    let stored = UserPreferences::from_user_config(&config).to_stored();
    let interpreted = UserPreferences::from_stored(stored, &default_user_config());

    assert_eq!(
        interpreted.preferences.transfer_favorite_devices,
        config.transfer_favorite_devices
    );
    assert!(interpreted.preferences.sidebar_local_send_folded);
    assert_eq!(
        interpreted.preferences.sidebar_folded,
        config.sidebar_folded
    );
    assert!(interpreted.unrecognized.into_keys().is_empty());
}

#[test]
fn verified_devices_are_remembered_across_saves() {
    let mut config = default_user_config();
    config.transfer_verified_devices = vec![crate::app::transfer::VerifiedTransferDevice {
        fingerprint: "AB12CD".to_owned(),
        alias: "Phone".to_owned(),
    }];

    let stored = UserPreferences::from_user_config(&config).to_stored();
    let interpreted = UserPreferences::from_stored(stored, &default_user_config());

    assert_eq!(
        interpreted.preferences.transfer_verified_devices,
        config.transfer_verified_devices
    );
    assert!(interpreted.unrecognized.into_keys().is_empty());
}

#[test]
fn an_unreadable_favorite_address_is_dropped_but_the_favorite_stays() {
    let mut stored = UserPreferences::from_user_config(&default_user_config()).to_stored();
    stored.transfer_trusted_devices = vec![
        StoredFavoriteTransferDevice {
            fingerprint: "AB12CD".to_owned(),
            alias: "Phone".to_owned(),
            custom_alias: false,
            address: Some("not an address".to_owned()),
            device_type: None,
            added_at: String::new(),
            hidden_in_sidebar: false,
        },
        // 空 fingerprint 不能匹配上任何设备：丢掉。
        StoredFavoriteTransferDevice {
            fingerprint: String::new(),
            alias: "broken".to_owned(),
            custom_alias: false,
            address: None,
            device_type: None,
            added_at: String::new(),
            hidden_in_sidebar: false,
        },
    ];

    let interpreted = UserPreferences::from_stored(stored, &default_user_config());

    let favorites = &interpreted.preferences.transfer_favorite_devices;
    assert_eq!(favorites.len(), 1);
    assert_eq!(favorites[0].fingerprint, "AB12CD");
    assert_eq!(favorites[0].address, None);
    assert_eq!(
        interpreted.unrecognized.into_keys(),
        vec!["transfer_trusted_devices"]
    );
}

#[test]
fn preferences_saved_before_pins_keep_accepting_favorites_without_a_pin() {
    let current = UserPreferences::from_user_config(&default_user_config()).to_stored();
    let mut payload = serde_json::to_value(current).unwrap();
    let object = payload.as_object_mut().expect("preferences payload object");
    object.remove("transfer_accept_mode");
    object.remove("transfer_receive_pin");
    let legacy: StoredUserPreferences = serde_json::from_value(payload).unwrap();

    let interpreted = UserPreferences::from_stored(legacy, &default_user_config());

    assert_eq!(
        interpreted.preferences.transfer_accept_mode,
        TransferAcceptMode::AcceptFavorites
    );
    assert_eq!(interpreted.preferences.transfer_receive_pin, None);
    assert!(interpreted.unrecognized.into_keys().is_empty());
}

#[test]
fn accept_mode_and_pin_round_trip_and_unreadable_values_are_reported() {
    let mut config = default_user_config();
    config.transfer_accept_mode = TransferAcceptMode::AcceptEveryone;
    config.transfer_receive_pin = Some("a&b 中".to_owned());
    let stored = UserPreferences::from_user_config(&config).to_stored();
    let interpreted = UserPreferences::from_stored(stored.clone(), &default_user_config());
    assert_eq!(
        interpreted.preferences.transfer_accept_mode,
        TransferAcceptMode::AcceptEveryone
    );
    assert_eq!(
        interpreted.preferences.transfer_receive_pin.as_deref(),
        Some("a&b 中")
    );

    let mut broken = stored;
    broken.transfer_accept_mode = "trust_nobody".to_owned();
    broken.transfer_receive_pin = Some("   ".to_owned());
    let interpreted = UserPreferences::from_stored(broken, &default_user_config());
    assert_eq!(
        interpreted.preferences.transfer_accept_mode,
        TransferAcceptMode::AcceptFavorites
    );
    assert_eq!(interpreted.preferences.transfer_receive_pin, None);
    assert_eq!(
        interpreted.unrecognized.into_keys(),
        vec!["transfer_accept_mode", "transfer_receive_pin"]
    );
}

#[test]
fn info_panel_fields_roundtrip_and_unknown_names_are_reported() {
    let default = default_user_config();
    let mut config = default.clone();
    config.info_panel =
        crate::info_panel::InfoPanelPreferences::new([crate::info_panel::InfoField::Owner]);
    let mut stored = config.user_preferences().to_stored();
    let restored = UserPreferences::from_stored(stored.clone(), &default);
    assert_eq!(restored.preferences.info_panel, config.info_panel);
    assert!(restored.unrecognized.into_keys().is_empty());

    stored
        .info_panel
        .as_mut()
        .unwrap()
        .hidden_fields
        .push("from-a-newer-version".to_owned());
    let restored = UserPreferences::from_stored(stored, &default);
    assert_eq!(restored.preferences.info_panel, config.info_panel);
    assert_eq!(restored.unrecognized.into_keys(), vec!["info_panel"]);
}

#[test]
fn the_dock_hover_setting_roundtrips_and_defaults_to_off() {
    let default = default_user_config();
    assert!(!default.dock_shows_hovered_item);

    let mut config = default.clone();
    config.dock_shows_hovered_item = true;
    let interpreted = UserPreferences::from_stored(config.user_preferences().to_stored(), &default);
    assert!(interpreted.preferences.dock_shows_hovered_item);
    assert!(interpreted.unrecognized.into_keys().is_empty());

    let mut stored = default.user_preferences().to_stored();
    stored.dock_shows_hovered_item = None;
    let interpreted = UserPreferences::from_stored(stored, &default);
    assert!(!interpreted.preferences.dock_shows_hovered_item);
}

/// 「显示鼠标悬停的项目」曾短暂存在信息面板的存盘里（没发过版）：现在属于停靠区，旧键直接忽略，
/// 不报「认不出的设置」，下次保存时消失。
#[test]
fn an_info_panel_with_the_old_follow_hover_key_loads_cleanly() {
    let default = default_user_config();
    let mut payload = serde_json::to_value(default.user_preferences().to_stored()).unwrap();
    payload["info_panel"] = serde_json::json!({
        "hidden_fields": ["owner"],
        "follow_hover": true,
    });

    let stored: StoredUserPreferences =
        serde_json::from_value(payload).expect("payload with the old key parses");
    let interpreted = UserPreferences::from_stored(stored, &default);

    assert_eq!(
        interpreted.preferences.info_panel,
        crate::info_panel::InfoPanelPreferences::new([crate::info_panel::InfoField::Owner])
    );
    assert!(!interpreted.preferences.dock_shows_hovered_item);
    assert!(interpreted.unrecognized.into_keys().is_empty());
    let saved = serde_json::to_string(&interpreted.preferences.to_stored()).unwrap();
    assert!(!saved.contains("follow_hover"));
}

#[test]
fn toolbar_layout_is_stored_only_when_it_differs_from_the_default() {
    let default = default_user_config();
    assert_eq!(default.user_preferences().to_stored().toolbars, None);

    let mut stored = default.user_preferences().to_stored();
    stored.toolbars = Some(crate::config::StoredToolbars {
        top: vec!["navigate_back".into(), "address_bar".into()],
        bottom: vec!["toggle_terminal".into()],
        top_second_row: Vec::new(),
        bottom_second_row: Vec::new(),
        icons: vec![
            toolbar_icon(
                "local_send_device:PHONE",
                StoredToolbarIconSource::Symbol { name: "zap".into() },
            ),
            toolbar_icon(
                "action:deploy",
                StoredToolbarIconSource::Picture {
                    path: bennu_state::StoredPath::from_path(std::path::Path::new("/p/cat.png")),
                },
            ),
        ],
        themed_icons: vec![themed_toolbar_icon("action:build", "applications-games")],
    });
    let interpreted = UserPreferences::from_stored(stored.clone(), &default);
    assert!(interpreted.unrecognized.into_keys().is_empty());
    assert_eq!(
        interpreted.preferences.to_stored().toolbars,
        stored.toolbars
    );
}

#[test]
fn a_toolbar_item_this_version_does_not_know_is_dropped_and_reported() {
    let default = default_user_config();
    let mut stored = default.user_preferences().to_stored();
    stored.toolbars = Some(crate::config::StoredToolbars {
        top: vec!["address_bar".into(), "from-a-newer-version".into()],
        bottom: Vec::new(),
        top_second_row: Vec::new(),
        bottom_second_row: Vec::new(),
        icons: Vec::new(),
        themed_icons: Vec::new(),
    });

    let interpreted = UserPreferences::from_stored(stored, &default);

    assert_eq!(
        interpreted
            .preferences
            .toolbars
            .items(crate::toolbar::ToolbarBar::Top),
        [crate::toolbar::ToolbarItem::AddressBar]
    );
    assert_eq!(interpreted.unrecognized.into_keys(), vec!["toolbars"]);
}

fn toolbar_icon(item: &str, icon: StoredToolbarIconSource) -> crate::config::StoredToolbarIcon {
    crate::config::StoredToolbarIcon {
        item: item.into(),
        icon,
    }
}

fn themed_toolbar_icon(item: &str, name: &str) -> crate::config::StoredThemedToolbarIcon {
    crate::config::StoredThemedToolbarIcon {
        item: item.into(),
        name: name.into(),
    }
}

/// 认不出的图标名、指到主题外面去的、给内置命令换的图标（只有动作、设备能换）丢掉并报告；认得的留下。
#[test]
fn a_toolbar_icon_this_version_does_not_know_is_dropped_and_reported() {
    let default = default_user_config();
    let mut stored = default.user_preferences().to_stored();
    stored.toolbars = Some(crate::config::StoredToolbars {
        top: vec!["address_bar".into()],
        bottom: Vec::new(),
        top_second_row: Vec::new(),
        bottom_second_row: Vec::new(),
        icons: vec![
            toolbar_icon(
                "local_send_device:PHONE",
                StoredToolbarIconSource::Symbol {
                    name: "from-a-newer-version".into(),
                },
            ),
            toolbar_icon(
                "delete",
                StoredToolbarIconSource::Symbol { name: "zap".into() },
            ),
            toolbar_icon(
                "action:deploy",
                StoredToolbarIconSource::Symbol {
                    name: "star".into(),
                },
            ),
        ],
        themed_icons: vec![themed_toolbar_icon("action:build", "../../secret")],
    });

    let interpreted = UserPreferences::from_stored(stored, &default);

    let icons: Vec<String> = interpreted
        .preferences
        .toolbar_icons
        .entries()
        .map(|(item, _)| item.storage_name())
        .collect();
    assert_eq!(icons, ["action:deploy"]);
    assert_eq!(interpreted.unrecognized.into_keys(), vec!["toolbars"]);
}

/// 有横按钮之前存下的菜单用默认的那几个，不算读不懂；存过的照存的，认不得的一个会说出来。
#[test]
fn menu_buttons_stored_before_they_existed_fall_back_and_unknown_ones_are_noted() {
    let config = default_user_config();
    let mut stored = UserPreferences::from_user_config(&config).to_stored();
    let layouts = stored.context_menu_layouts.as_mut().expect("存了菜单");
    let buttons = layouts.buttons.take().expect("存了横按钮");
    let interpreted = UserPreferences::from_stored(stored.clone(), &config);
    assert_eq!(
        interpreted.preferences.context_menus, config.context_menus,
        "没有这一项就用默认的"
    );
    assert!(interpreted.unrecognized.into_keys().is_empty());

    let layouts = stored.context_menu_layouts.as_mut().expect("存了菜单");
    layouts.buttons = Some(StoredMenuButtons {
        file_entry: vec!["delete".to_owned(), "bogus".to_owned()],
        named: false,
        ..buttons
    });
    let interpreted = UserPreferences::from_stored(stored, &config);
    let menus = &interpreted.preferences.context_menus;
    assert_eq!(menus.file_entry_buttons.items(), [FileAreaMenuItem::Delete]);
    assert!(!menus.button_names);
    assert_eq!(
        interpreted.unrecognized.into_keys(),
        vec!["context_menu_layouts"]
    );
}

/// 没挑过强调色的老设置跟着配色；读不懂的说出来；挑了的存下来再读还是它。
#[test]
fn the_accent_color_follows_the_scheme_until_chosen() {
    let default = default_user_config();
    let read = |stored| UserPreferences::from_stored(stored, &default);
    let untouched = read(StoredUserPreferences::default());
    assert_eq!(untouched.preferences.accent_color, AccentColor::Scheme);
    assert!(untouched.unrecognized.into_keys().is_empty());

    let mut config = default_user_config();
    config.accent_color = AccentColor::Teal;
    let mut stored = UserPreferences::from_user_config(&config).to_stored();
    assert_eq!(
        read(stored.clone()).preferences.accent_color,
        AccentColor::Teal
    );

    stored.accent_color = Some("sepia".to_owned());
    let unreadable = read(stored);
    assert_eq!(unreadable.preferences.accent_color, AccentColor::Scheme);
    assert_eq!(unreadable.unrecognized.into_keys(), vec!["accent_color"]);
}
