//! 换图标：右键打开更改图标页、挑图标 / 恢复默认、选的图片读得了才换上。

use std::path::PathBuf;

use super::*;
use crate::app::toolbar::ToolbarMessage;
use crate::app::toolbar_editing::ToolbarEditingMessage;
use crate::config;
use crate::shortcuts::{ShortcutAction, ShortcutTarget};
use crate::toolbar::ToolbarLayout;

fn editing(message: ToolbarEditingMessage) -> Message {
    Message::Toolbar(ToolbarMessage::Editing(message))
}

/// 顶部只有「删除」和一台收藏设备，正在编辑。
fn editing_browser() -> FileBrowser {
    let mut user_config = config::default_user_config();
    let top = ["delete".to_owned(), "local_send_device:PHONE".to_owned()];
    let (layout, dropped) = ToolbarLayout::from_storage_names([&top, &[]], [&[], &[]]);
    assert!(!dropped);
    user_config.toolbars = layout;
    user_config
        .transfer_favorite_devices
        .push(config::FavoriteTransferDevice {
            fingerprint: "PHONE".to_owned(),
            alias: "Pixel".to_owned(),
            custom_alias: false,
            address: None,
            device_type: Some("mobile".to_owned()),
            added_at: String::new(),
        });
    let (mut browser, _) = FileBrowser::new(user_config);
    drop(browser.update(Message::Toolbar(ToolbarMessage::CustomizeRequested)));
    browser
}

fn phone() -> ToolbarItem {
    ToolbarItem::LocalSendDevice("PHONE".to_owned())
}

fn icon_choice(browser: &FileBrowser) -> Option<ToolbarItem> {
    browser
        .toolbar_editing
        .as_ref()
        .and_then(|editing| editing.icon_choice.clone())
}

fn drawn_symbol(browser: &FileBrowser, item: &ToolbarItem) -> Option<IconSymbol> {
    match browser.toolbar_press(item).expect("a button").icon {
        ToolbarGlyph::Symbol(symbol) => Some(symbol),
        ToolbarGlyph::Picture(_) => None,
    }
}

#[test]
fn right_clicking_an_action_or_device_while_editing_opens_the_icon_choice() {
    let mut browser = editing_browser();
    let right_click = |index| {
        editing(ToolbarEditingMessage::IconChoiceRequested {
            bar: ToolbarBar::Top,
            index,
        })
    };

    // 内置命令的图标是配好的：右键没反应。
    drop(browser.update(right_click(0)));
    assert_eq!(icon_choice(&browser), None);

    drop(browser.update(right_click(1)));
    assert_eq!(icon_choice(&browser), Some(phone()));

    // Esc 先回到项目列表，再按才结束编辑。
    assert!(browser.escape_toolbar_editing().is_some());
    assert_eq!(icon_choice(&browser), None);
    assert!(browser.toolbar_editing.is_some());
}

#[test]
fn choosing_an_icon_or_the_default_changes_the_button_and_returns_to_the_list() {
    let mut browser = editing_browser();
    drop(
        browser.update(editing(ToolbarEditingMessage::IconChoiceRequested {
            bar: ToolbarBar::Top,
            index: 1,
        })),
    );
    assert_eq!(
        drawn_symbol(&browser, &phone()),
        Some(IconSymbol::Smartphone)
    );

    drop(browser.update(editing(ToolbarEditingMessage::IconChanged {
        item: phone(),
        icon: Some(ToolbarIcon::Symbol(IconSymbol::Zap)),
    })));
    assert_eq!(drawn_symbol(&browser, &phone()), Some(IconSymbol::Zap));
    assert_eq!(icon_choice(&browser), None);
    assert!(browser
        .user_config
        .user_preferences()
        .to_stored()
        .toolbars
        .is_some());

    drop(browser.update(editing(ToolbarEditingMessage::IconChanged {
        item: phone(),
        icon: None,
    })));
    assert_eq!(
        drawn_symbol(&browser, &phone()),
        Some(IconSymbol::Smartphone)
    );
}

#[test]
fn a_chosen_picture_replaces_the_icon_only_once_it_is_read() {
    let mut browser = editing_browser();
    let picture = PathBuf::from("/pictures/cat.png");

    drop(
        browser.update(Message::Toolbar(ToolbarMessage::ChosenPictureRead {
            item: phone(),
            path: picture.clone(),
            read: Err("not an image".to_owned()),
        })),
    );
    assert_eq!(
        drawn_symbol(&browser, &phone()),
        Some(IconSymbol::Smartphone)
    );
    assert!(
        browser.current_error().is_some(),
        "a picture that can't be read says so"
    );

    drop(
        browser.update(Message::Toolbar(ToolbarMessage::ChosenPictureRead {
            item: phone(),
            path: picture.clone(),
            read: Ok(Handle::from_rgba(1, 1, vec![0, 0, 0, 255])),
        })),
    );
    assert_eq!(
        drawn_symbol(&browser, &phone()),
        None,
        "the picture is drawn"
    );
    assert_eq!(
        browser.user_config.toolbar_icons.get(&phone()),
        Some(&ToolbarIcon::Picture(picture))
    );
}

/// 设置里记着的图片读不了（文件没了）：画默认图标，设置留着。
#[tokio::test]
async fn a_picture_that_is_gone_draws_the_default_icon_and_stays_in_the_settings() {
    let directory = tempfile::tempdir().unwrap();
    let gone = directory.path().join("gone.png");
    let mut browser = editing_browser();
    browser
        .user_config
        .toolbar_icons
        .set(phone(), ToolbarIcon::Picture(gone.clone()));

    let read = read_picture(directory.path().to_path_buf(), gone.clone()).await;
    drop(
        browser.update(Message::Toolbar(ToolbarMessage::PictureRead {
            path: gone.clone(),
            handle: read.ok(),
        })),
    );

    assert_eq!(
        drawn_symbol(&browser, &phone()),
        Some(IconSymbol::Smartphone)
    );
    assert_eq!(
        browser.user_config.toolbar_icons.get(&phone()),
        Some(&ToolbarIcon::Picture(gone))
    );
}

#[test]
fn builtin_buttons_draw_their_own_icon_and_every_button_is_one_segment_wide() {
    let browser = editing_browser();
    let delete = ToolbarItem::Button(ShortcutTarget::Builtin(ShortcutAction::Delete));
    assert_eq!(
        drawn_symbol(&browser, &delete),
        Some(ShortcutAction::Delete.icon())
    );
    assert_eq!(
        browser.toolbar_item_drag_width(&phone()),
        browser.toolbar_item_drag_width(&delete)
    );
}

/// 更改图标页按真实控件排、画一遍（换过图片时多一格那张图）。
#[test]
fn the_icon_choice_page_lays_out_and_draws() {
    use iced::advanced::clipboard;
    use iced::advanced::renderer::Style;
    use iced::{mouse, Color, Font, Pixels, Point, Size};
    use iced_runtime::user_interface::{Cache, UserInterface};

    let mut browser = editing_browser();
    browser.main_window_width = 1200.0;
    browser.main_window_height = 700.0;
    drop(
        browser.update(editing(ToolbarEditingMessage::IconChoiceRequested {
            bar: ToolbarBar::Top,
            index: 1,
        })),
    );
    drop(
        browser.update(Message::Toolbar(ToolbarMessage::ChosenPictureRead {
            item: phone(),
            path: PathBuf::from("/pictures/cat.png"),
            read: Ok(Handle::from_rgba(1, 1, vec![0, 0, 0, 255])),
        })),
    );
    drop(
        browser.update(editing(ToolbarEditingMessage::IconChoiceRequested {
            bar: ToolbarBar::Top,
            index: 1,
        })),
    );
    assert_eq!(icon_choice(&browser), Some(phone()));

    let mut renderer =
        iced::Renderer::Secondary(iced_tiny_skia::Renderer::new(Font::DEFAULT, Pixels(13.0)));
    let mut ui = UserInterface::build(
        crate::view::view_browser(&browser),
        Size::new(1200.0, 700.0),
        Cache::default(),
        &mut renderer,
    );
    let cursor = mouse::Cursor::Available(Point::new(600.0, 350.0));
    let mut messages = Vec::new();
    let _ = ui.update(
        &[],
        cursor,
        &mut renderer,
        &mut clipboard::Null,
        &mut messages,
    );
    ui.draw(
        &mut renderer,
        &iced::Theme::Light,
        &Style {
            text_color: Color::BLACK,
        },
        cursor,
    );
}
