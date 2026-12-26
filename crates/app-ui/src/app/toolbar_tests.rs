use std::path::{Path, PathBuf};

use super::*;
use crate::actions::ActionId;
use crate::app::selection::choose_listed_file;
use crate::config;
use crate::toolbar::ToolbarLayout;

fn browser_in(directory: &str) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from(directory));
    browser
}

fn press(browser: &mut FileBrowser, action: ShortcutAction) {
    drop(browser.update(Message::Toolbar(ToolbarMessage::Pressed(
        ShortcutTarget::Builtin(action),
    ))));
}

fn state(browser: &FileBrowser, action: ShortcutAction) -> ToolbarButtonState {
    browser.toolbar_button_state(&ShortcutTarget::Builtin(action))
}

/// 布局里只留 `top` 这些项、底部空着，用设置读回来的同一条路。
fn use_layout(browser: &mut FileBrowser, top: &[&str]) {
    let names: Vec<String> = top.iter().map(|name| (*name).to_owned()).collect();
    let (layout, dropped) = ToolbarLayout::from_storage_names([&names, &[]], [&[], &[]]);
    assert!(!dropped);
    browser.user_config.toolbars = layout;
}

/// 窗口再窄，只有一行的顶部也还是一行（缩地址栏、收「»」），不折成两行（用户 2026-12-07：
/// 「如果是两排的话就不要换行了」）。
#[test]
fn a_narrow_window_keeps_a_single_top_row() {
    let mut browser = browser_in("/tmp");
    let sidebar = browser.sidebar_layout_width();
    for width in [sidebar + 1200.0, sidebar + 300.0] {
        browser.main_window_width = width;
        assert_eq!(browser.top_toolbar().rows, [RowItems::All]);
        assert_eq!(
            browser.main_toolbar_height(),
            crate::app::toolbar::HEADER_HEIGHT
        );
    }
}

#[test]
fn toolbar_availability_follows_what_the_command_could_do() {
    let mut browser = browser_in("/tmp");
    assert_eq!(
        state(&browser, ShortcutAction::NavigateBack),
        ToolbarButtonState::Unavailable
    );
    assert_eq!(
        state(&browser, ShortcutAction::NavigateUp),
        ToolbarButtonState::Ready
    );
    assert_eq!(
        state(&browser, ShortcutAction::Copy),
        ToolbarButtonState::Unavailable
    );
    assert_eq!(
        state(&browser, ShortcutAction::Undo),
        ToolbarButtonState::Unavailable
    );
    assert_eq!(
        state(&browser, ShortcutAction::NextTab),
        ToolbarButtonState::Unavailable
    );
    assert_eq!(
        state(&browser, ShortcutAction::FocusOtherPane),
        ToolbarButtonState::Unavailable
    );
    assert_eq!(
        state(&browser, ShortcutAction::Paste),
        ToolbarButtonState::Ready
    );

    choose_listed_file(&mut browser, Path::new("/tmp/a"));
    assert_eq!(
        state(&browser, ShortcutAction::Copy),
        ToolbarButtonState::Ready
    );

    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/"));
    assert_eq!(
        state(&browser, ShortcutAction::NavigateUp),
        ToolbarButtonState::Unavailable
    );
    browser.tab_mut().location = BrowserLocation::Trash;
    assert_eq!(
        state(&browser, ShortcutAction::Paste),
        ToolbarButtonState::Unavailable
    );
    assert_eq!(
        state(&browser, ShortcutAction::Copy),
        ToolbarButtonState::Unavailable
    );
}

#[test]
fn toolbar_lights_the_chosen_view_and_open_panels() {
    let mut browser = browser_in("/tmp");
    assert_eq!(
        state(&browser, ShortcutAction::ColumnsView),
        ToolbarButtonState::Lit
    );
    assert_eq!(
        state(&browser, ShortcutAction::ListView),
        ToolbarButtonState::Ready
    );

    press(&mut browser, ShortcutAction::ListView);
    assert_eq!(
        state(&browser, ShortcutAction::ListView),
        ToolbarButtonState::Lit
    );
    assert_eq!(
        state(&browser, ShortcutAction::ColumnsView),
        ToolbarButtonState::Ready
    );

    let dock_open = browser.right_dock.layout().is_visible();
    press(&mut browser, ShortcutAction::ToggleRightDock);
    let expected = if dock_open {
        ToolbarButtonState::Ready
    } else {
        ToolbarButtonState::Lit
    };
    assert_eq!(state(&browser, ShortcutAction::ToggleRightDock), expected);
}

#[test]
fn toolbar_actions_are_never_greyed_out() {
    let browser = browser_in("/tmp");
    let target = ShortcutTarget::Action(ActionId::from_file_stem("deploy"));
    assert_eq!(
        browser.toolbar_button_state(&target),
        ToolbarButtonState::Ready
    );
}

#[test]
fn toolbar_summoned_address_bar_appears_while_editing_and_goes_away_after() {
    let mut browser = browser_in("/tmp");
    use_layout(&mut browser, &["navigate_back", "search_box"]);
    let has_address = |browser: &FileBrowser| {
        browser
            .top_toolbar()
            .slots
            .iter()
            .any(|(index, item)| index.is_none() && *item == ToolbarItem::AddressBar)
    };
    assert!(!has_address(&browser));

    press(&mut browser, ShortcutAction::FocusPathInput);
    assert!(has_address(&browser));
    // 临时展开的接在顶部末尾。
    assert_eq!(
        browser
            .top_toolbar()
            .slots
            .last()
            .map(|(_, item)| item.clone()),
        Some(ToolbarItem::AddressBar)
    );

    browser.cancel_address_editing();
    assert!(!has_address(&browser));
}

#[test]
fn toolbar_does_not_summon_an_address_bar_that_is_already_placed() {
    let mut browser = browser_in("/tmp");
    press(&mut browser, ShortcutAction::FocusPathInput);
    let address_bars = browser
        .top_toolbar()
        .slots
        .iter()
        .filter(|(_, item)| *item == ToolbarItem::AddressBar)
        .count();
    assert_eq!(address_bars, 1);
}

#[test]
fn toolbar_summoned_search_box_comes_with_ctrl_f_and_leaves_with_the_filters() {
    let mut browser = browser_in("/tmp");
    use_layout(&mut browser, &["navigate_back", "address_bar"]);
    assert!(!browser.search_box_is_out());

    press(&mut browser, ShortcutAction::Search);
    assert!(browser.search_box_is_out());

    drop(browser.update(Message::SearchInputFocusChanged(false)));
    assert!(browser.search_box_is_out(), "筛选条还开着");
    drop(browser.update(Message::SearchWorkspaceClosed));
    assert!(!browser.search_box_is_out());
}

#[test]
fn toolbar_does_not_summon_a_search_box_that_is_already_placed() {
    let mut browser = browser_in("/tmp");
    press(&mut browser, ShortcutAction::Search);
    assert!(!browser.summoned_search_box);
}

/// 底部条空着就不显示；放进输入框也还是一行高（紧凑的样子）；排了两行就是两行高。
#[test]
fn the_bottom_bar_hides_when_empty_and_is_as_tall_as_its_rows() {
    let mut browser = browser_in("/tmp");
    let one_row = browser.bottom_drawer_height();
    assert!(one_row > 0.0);

    browser.user_config.toolbars = ToolbarLayout::from_storage_names([&[], &[]], [&[], &[]]).0;
    assert_eq!(browser.bottom_drawer_height(), 0.0);

    let search = ["search_box".to_owned()];
    browser.user_config.toolbars = ToolbarLayout::from_storage_names([&[], &[]], [&search, &[]]).0;
    assert_eq!(browser.bottom_drawer_height(), one_row);

    let summary = ["selection_summary".to_owned()];
    browser.user_config.toolbars =
        ToolbarLayout::from_storage_names([&[], &[]], [&search, &summary]).0;
    assert_eq!(browser.bottom_toolbar_rows().len(), 2);
    assert!(browser.bottom_drawer_height() > one_row);
}

/// 收藏设备按钮：图标、名字（悬停提示里）跟着收藏走，点一下和侧栏一样只开 LocalSend 窗口；收藏删掉了就不显示。
#[test]
fn local_send_buttons_open_the_window_and_devices_follow_the_favorites() {
    let mut browser = browser_in("/tmp");
    browser
        .user_config
        .transfer_favorite_devices
        .push(crate::config::FavoriteTransferDevice {
            fingerprint: "PHONE".to_owned(),
            alias: "Pixel".to_owned(),
            custom_alias: false,
            address: None,
            device_type: Some("mobile".to_owned()),
            added_at: String::new(),
            hidden_in_sidebar: false,
        });
    let phone = ToolbarItem::LocalSendDevice("PHONE".to_owned());
    let opens_the_window = |press: ToolbarPress| {
        matches!(
            press.message,
            Message::Transfer(super::super::transfer::TransferMessage::LocalSendWindowRequested)
        )
    };

    let press = browser.toolbar_press(&phone).expect("a button");
    assert!(matches!(
        press.icon,
        crate::app::toolbar_icons::ToolbarGlyph::Symbol(IconSymbol::Smartphone)
    ));
    assert_eq!(press.name, "Pixel");
    assert!(opens_the_window(press));
    assert!(opens_the_window(
        browser
            .toolbar_press(&ToolbarItem::LocalSend)
            .expect("a button")
    ));
    assert!(browser.toolbar_item_present(&phone));

    browser.user_config.transfer_favorite_devices.clear();
    assert!(!browser.toolbar_item_present(&phone));
}

#[test]
fn the_search_box_widens_while_searching() {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory("/tmp".into());
    let idle = browser.toolbar_item_drag_width(&ToolbarItem::SearchBox);
    browser.tab_mut().location =
        BrowserLocation::Search(Box::new(crate::model::search::SearchWorkspaceState::new(
            "/tmp".into(),
            "/home/user".into(),
            None,
            crate::model::search::SearchWorkspaceSessionId(1),
        )));
    assert!(browser.toolbar_item_drag_width(&ToolbarItem::SearchBox) > idle);
}
