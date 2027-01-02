use super::*;

#[test]
fn view_density_wheel_direction_prefers_y_and_maps_to_step() {
    assert_eq!(
        view_density_step_from_wheel(mouse::ScrollDelta::Lines { x: 0.0, y: 1.0 }),
        Some(crate::config::ViewDensityStep::Increase)
    );
    assert_eq!(
        view_density_step_from_wheel(mouse::ScrollDelta::Pixels { x: 0.0, y: -2.0 }),
        Some(crate::config::ViewDensityStep::Decrease)
    );
    // 竖轴为零时回退横轴。
    assert_eq!(
        view_density_step_from_wheel(mouse::ScrollDelta::Lines { x: -3.0, y: 0.0 }),
        Some(crate::config::ViewDensityStep::Decrease)
    );
    assert_eq!(
        view_density_step_from_wheel(mouse::ScrollDelta::Lines { x: 0.0, y: 0.0 }),
        None
    );
}

#[test]
fn ctrl_wheel_on_icon_grid_changes_level() {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    let icons = BrowserViewMode::Icons;
    drop(browser.handle_view_density_wheel(icons, mouse::ScrollDelta::Lines { x: 0.0, y: 1.0 }));

    assert_eq!(browser.user_config.icons_view_density.index(), 3);
    assert_eq!(browser.user_config.icons_icon_edge(), 112);
}

#[test]
fn ctrl_wheel_adjusts_list_and_columns_levels_independently() {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());

    drop(browser.handle_view_density_wheel(
        BrowserViewMode::List,
        mouse::ScrollDelta::Lines { x: 0.0, y: 1.0 },
    ));
    drop(browser.handle_view_density_wheel(
        BrowserViewMode::List,
        mouse::ScrollDelta::Lines { x: 0.0, y: 1.0 },
    ));
    drop(browser.handle_view_density_wheel(
        BrowserViewMode::Columns,
        mouse::ScrollDelta::Lines { x: 0.0, y: -1.0 },
    ));
    drop(browser.handle_view_density_wheel(
        BrowserViewMode::Columns,
        mouse::ScrollDelta::Lines { x: 0.0, y: -1.0 },
    ));

    assert_eq!(browser.user_config.list_view_density.index(), 4);
    assert_eq!(browser.user_config.columns_view_density.index(), 0);
    assert_eq!(browser.user_config.icons_view_density.index(), 2);
}

#[test]
fn ctrl_wheel_stops_silently_at_density_boundaries() {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.user_config.list_view_density = crate::config::ViewDensityLevel::from_index(8);

    let list = BrowserViewMode::List;
    drop(browser.handle_view_density_wheel(list, mouse::ScrollDelta::Lines { x: 0.0, y: 1.0 }));
    assert_eq!(browser.user_config.list_view_density.index(), 8);

    browser.user_config.list_view_density = crate::config::ViewDensityLevel::from_index(0);
    drop(browser.handle_view_density_wheel(list, mouse::ScrollDelta::Lines { x: 0.0, y: -1.0 }));
    assert_eq!(browser.user_config.list_view_density.index(), 0);
}

#[test]
fn every_view_keeps_a_size_of_its_own() {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    let up = mouse::ScrollDelta::Lines { x: 0.0, y: 1.0 };
    drop(browser.handle_view_density_wheel(BrowserViewMode::Compact, up));
    drop(browser.handle_view_density_wheel(BrowserViewMode::PhotoWall, up));
    drop(browser.handle_view_density_wheel(BrowserViewMode::PhotoWall, up));
    drop(browser.handle_view_density_wheel(BrowserViewMode::Gallery, up));

    let config = &browser.user_config;
    assert_eq!(config.photo_wall_view_density.index(), 4);
    assert_eq!(config.compact_view_density.index(), 3);
    let others = [
        config.columns_view_density,
        config.list_view_density,
        config.icons_view_density,
    ];
    assert!(others.iter().all(|level| level.index() == 2));
}
