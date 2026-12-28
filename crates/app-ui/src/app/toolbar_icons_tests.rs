//! 换图标：右键打开更改图标页、挑图标 / 恢复默认、从「选择图标」里选。

use super::*;
use crate::app::icon_picker::{IconPickerMessage, IconUse};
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
            hidden_in_sidebar: false,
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
        .and_then(|editing| editing.icon_choice.as_ref())
        .map(|choice| choice.item.clone())
}

fn drawn(browser: &FileBrowser, item: &ToolbarItem) -> ToolbarGlyph {
    browser.toolbar_press(item).expect("a button").icon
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
    assert_eq!(drawn(&browser, &phone()), IconSymbol::Smartphone.into());

    drop(browser.update(editing(ToolbarEditingMessage::IconChanged {
        item: phone(),
        icon: Some(ToolbarIcon::Symbol(IconSymbol::Zap)),
    })));
    assert_eq!(drawn(&browser, &phone()), IconSymbol::Zap.into());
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
    assert_eq!(drawn(&browser, &phone()), IconSymbol::Smartphone.into());
}

/// 从更改图标页打开的「选择图标」：选了就换上、存下来、回到项目列表；画不出来时露出的是这一项原来的图标。再打开时
/// 选着它。更改图标页关了，窗口跟着没有。
#[test]
fn an_icon_from_the_picker_covers_the_one_the_button_had() {
    let _runtime = crate::tondo_windows::test_window::executor().enter();
    let mut browser = editing_browser();
    let change_phone = || {
        editing(ToolbarEditingMessage::IconChoiceRequested {
            bar: ToolbarBar::Top,
            index: 1,
        })
    };
    let more_icons = || Message::IconPickerRequested(IconUse::ToolbarItem);
    drop(browser.update(change_phone()));
    drop(browser.update(more_icons()));
    let chosen = ChosenIcon::Themed("phone".into());
    drop(
        browser.update(Message::IconPicker(IconPickerMessage::Chosen(
            chosen.clone(),
        ))),
    );

    let glyph = ToolbarGlyph {
        chosen: Some(chosen.clone()),
        symbol: IconSymbol::Smartphone,
    };
    assert_eq!(drawn(&browser, &phone()), glyph);
    assert_eq!(icon_choice(&browser), None);
    assert!(browser.icon_picker().is_none());

    drop(browser.update(change_phone()));
    drop(browser.update(more_icons()));
    let picker = browser.icon_picker().expect("开着");
    assert_eq!(picker.selected, Some(chosen));
    drop(browser.update(editing(ToolbarEditingMessage::IconChoiceClosed)));
    assert!(browser.icon_picker().is_none());
}

#[test]
fn builtin_buttons_draw_their_own_icon_and_every_button_is_one_segment_wide() {
    let browser = editing_browser();
    let delete = ToolbarItem::Button(ShortcutTarget::Builtin(ShortcutAction::Delete));
    assert_eq!(
        drawn(&browser, &delete),
        ShortcutAction::Delete.icon().into()
    );
    assert_eq!(
        browser.toolbar_item_drag_width(&phone()),
        browser.toolbar_item_drag_width(&delete)
    );
}
