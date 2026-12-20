use std::path::PathBuf;

use iced::keyboard::{key, Key, Modifiers};
use iced::{event, Point};

use super::*;
use crate::app::toolbar::ToolbarMessage;
use crate::config;
use crate::model::BrowserLocation;
use crate::shortcuts::{ShortcutAction, ShortcutTarget};

fn browser() -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/tmp"));
    browser
}

fn send(browser: &mut FileBrowser, message: ToolbarMessage) {
    drop(browser.update(Message::Toolbar(message)));
}

fn edit(browser: &mut FileBrowser, message: ToolbarEditingMessage) {
    send(browser, ToolbarMessage::Editing(message));
}

fn command(action: ShortcutAction) -> ToolbarItem {
    ToolbarItem::Button(ShortcutTarget::Builtin(action))
}

fn move_pointer(browser: &mut FileBrowser, position: Point) {
    let window = browser.main_window;
    drop(browser.update(Message::CursorMoved { window, position }));
}

fn release(browser: &mut FileBrowser) {
    drop(browser.update(Message::WindowPointerReleased(event::Status::Ignored)));
}

/// 进入编辑，从 `origin` 拖起、挪过激活距离，指针停在 `target` 上（`None` 是栏外），松手。
fn drag(browser: &mut FileBrowser, origin: ToolbarDragOrigin, target: Option<ToolbarDropTarget>) {
    browser.cursor_position.set(Some(Point::new(100.0, 20.0)));
    edit(browser, ToolbarEditingMessage::DragStarted(origin));
    move_pointer(browser, Point::new(140.0, 30.0));
    move_pointer(browser, Point::new(150.0, 40.0));
    if let Some(target) = target {
        edit(browser, ToolbarEditingMessage::DropTargetMoved(target));
    }
    release(browser);
}

fn top(index: usize) -> ToolbarDropTarget {
    ToolbarDropTarget {
        bar: ToolbarBar::Top,
        strip: 0,
        row: ToolbarRow::First,
        index,
    }
}

fn editing_browser() -> FileBrowser {
    let mut browser = browser();
    send(&mut browser, ToolbarMessage::CustomizeRequested);
    assert!(browser.toolbar_editing.is_some());
    browser
}

#[test]
fn toolbar_editing_blocks_shortcuts() {
    let browser = editing_browser();
    assert!(browser.main_window_dialog_is_open());
}

#[test]
fn escape_finishes_toolbar_editing_after_dropping_a_drag_first() {
    let mut browser = editing_browser();
    browser.cursor_position.set(Some(Point::new(100.0, 20.0)));
    edit(
        &mut browser,
        ToolbarEditingMessage::DragStarted(ToolbarDragOrigin::Bar {
            bar: ToolbarBar::Top,
            index: 0,
        }),
    );
    let escape = || Key::Named(key::Named::Escape);
    drop(browser.handle_keyboard_key_pressed(
        escape(),
        escape(),
        Modifiers::default(),
        event::Status::Ignored,
    ));
    let editing = browser.toolbar_editing.as_ref().expect("还在编辑");
    assert!(editing.drag.is_none());
    drop(browser.handle_keyboard_key_pressed(
        escape(),
        escape(),
        Modifiers::default(),
        event::Status::Ignored,
    ));
    assert!(browser.toolbar_editing.is_none());
}

#[test]
fn toolbar_drag_release_from_the_palette_places_the_item() {
    let mut browser = editing_browser();
    let copy = command(ShortcutAction::Copy);
    drag(
        &mut browser,
        ToolbarDragOrigin::Palette(copy.clone()),
        Some(top(2)),
    );
    assert_eq!(browser.user_config.toolbars.items(ToolbarBar::Top)[2], copy);
    assert!(browser
        .user_config
        .user_preferences()
        .to_stored()
        .toolbars
        .is_some());
}

#[test]
fn toolbar_drag_release_off_the_bars_removes_an_item_lifted_from_a_bar() {
    let mut browser = editing_browser();
    let back = command(ShortcutAction::NavigateBack);
    drag(
        &mut browser,
        ToolbarDragOrigin::Bar {
            bar: ToolbarBar::Top,
            index: 0,
        },
        None,
    );
    assert!(!browser.user_config.toolbars.contains(&back));
}

#[test]
fn toolbar_drag_release_moves_an_item_to_the_other_bar() {
    let mut browser = editing_browser();
    let forward = command(ShortcutAction::NavigateForward);
    drag(
        &mut browser,
        ToolbarDragOrigin::Bar {
            bar: ToolbarBar::Top,
            index: 1,
        },
        Some(ToolbarDropTarget {
            bar: ToolbarBar::Bottom,
            strip: 0,
            row: ToolbarRow::First,
            index: 0,
        }),
    );
    let layout = &browser.user_config.toolbars;
    assert_eq!(layout.items(ToolbarBar::Bottom)[0], forward);
    assert!(!layout.items(ToolbarBar::Top).contains(&forward));
}

#[test]
fn toolbar_drag_release_from_the_palette_off_the_bars_does_nothing() {
    let mut browser = editing_browser();
    let before = browser.user_config.toolbars.clone();
    drag(
        &mut browser,
        ToolbarDragOrigin::Palette(command(ShortcutAction::Paste)),
        None,
    );
    assert_eq!(browser.user_config.toolbars, before);
}

#[test]
fn toolbar_drag_that_never_moved_is_just_a_click() {
    let mut browser = editing_browser();
    let before = browser.user_config.toolbars.clone();
    browser.cursor_position.set(Some(Point::new(100.0, 20.0)));
    edit(
        &mut browser,
        ToolbarEditingMessage::DragStarted(ToolbarDragOrigin::Bar {
            bar: ToolbarBar::Top,
            index: 0,
        }),
    );
    release(&mut browser);
    assert_eq!(browser.user_config.toolbars, before);
}

#[test]
fn toolbar_drop_target_left_only_clears_its_own_row() {
    let mut browser = editing_browser();
    browser.cursor_position.set(Some(Point::new(100.0, 20.0)));
    edit(
        &mut browser,
        ToolbarEditingMessage::DragStarted(ToolbarDragOrigin::Palette(ToolbarItem::Separator)),
    );
    move_pointer(&mut browser, Point::new(140.0, 30.0));
    move_pointer(&mut browser, Point::new(150.0, 40.0));
    edit(
        &mut browser,
        ToolbarEditingMessage::DropTargetMoved(ToolbarDropTarget {
            bar: ToolbarBar::Top,
            strip: 1,
            row: ToolbarRow::First,
            index: 3,
        }),
    );
    // 第一行报离开晚到一步：记着的是第二行的位置，不能被它清掉。
    edit(
        &mut browser,
        ToolbarEditingMessage::DropTargetLeft {
            bar: ToolbarBar::Top,
            strip: 0,
        },
    );
    let target = browser
        .toolbar_editing
        .as_ref()
        .and_then(|editing| editing.drag.as_ref())
        .and_then(|drag| drag.target);
    assert_eq!(target.map(|target| target.index), Some(3));
}

#[test]
fn toolbar_palette_items_already_placed_cannot_be_dragged() {
    let mut browser = editing_browser();
    edit(
        &mut browser,
        ToolbarEditingMessage::DragStarted(ToolbarDragOrigin::Palette(ToolbarItem::AddressBar)),
    );
    assert!(browser
        .toolbar_editing
        .as_ref()
        .is_some_and(|editing| editing.drag.is_none()));
}

#[test]
fn toolbar_reset_stores_none() {
    let mut browser = editing_browser();
    drag(
        &mut browser,
        ToolbarDragOrigin::Bar {
            bar: ToolbarBar::Top,
            index: 0,
        },
        None,
    );
    assert!(browser
        .user_config
        .user_preferences()
        .to_stored()
        .toolbars
        .is_some());

    edit(&mut browser, ToolbarEditingMessage::ResetConfirmed);
    // 没先点一次「恢复默认」也照样恢复：确认那一步是界面上的两段式。
    assert_eq!(browser.user_config.toolbars, ToolbarLayout::default());
    assert!(browser
        .user_config
        .user_preferences()
        .to_stored()
        .toolbars
        .is_none());
}

#[test]
fn a_click_on_an_empty_spot_does_not_end_toolbar_editing() {
    let mut browser = editing_browser();
    let window = browser.main_window;
    drop(browser.update(Message::WindowPointerPressed {
        window,
        button: iced::mouse::Button::Left,
        status: event::Status::Ignored,
    }));
    assert!(browser.toolbar_editing.is_some());
}

/// 编辑时只有一行的栏下面多一条空行；拖进去就有了第二行，空行跟着没了；第二行拖空了又只剩
/// 一行，空行回来。
#[test]
fn toolbar_drag_into_the_empty_row_adds_a_second_row() {
    use crate::toolbar::RowItems;

    let mut browser = editing_browser();
    assert_eq!(browser.top_toolbar().rows.last(), Some(&RowItems::NewRow));
    assert_eq!(
        browser.bottom_toolbar_rows().last(),
        Some(&RowItems::NewRow)
    );
    let top_len = browser.user_config.toolbars.items(ToolbarBar::Top).len();
    let one_row_height = browser.main_toolbar_height();

    drag(
        &mut browser,
        ToolbarDragOrigin::Palette(command(ShortcutAction::Paste)),
        Some(ToolbarDropTarget {
            bar: ToolbarBar::Top,
            strip: 1,
            row: ToolbarRow::Second,
            index: 0,
        }),
    );
    let layout = &browser.user_config.toolbars;
    assert_eq!(layout.second_row(ToolbarBar::Top), Some(top_len));
    assert_eq!(
        layout.items(ToolbarBar::Top).last(),
        Some(&command(ShortcutAction::Paste))
    );
    let rows = browser.top_toolbar().rows;
    assert_eq!(rows.len(), 2);
    assert!(!rows.contains(&RowItems::NewRow));
    assert_eq!(browser.main_toolbar_height(), one_row_height);

    // 把第二行唯一那一项拖出栏外：又只剩一行，下面的空行回来。
    drag(
        &mut browser,
        ToolbarDragOrigin::Bar {
            bar: ToolbarBar::Top,
            index: top_len,
        },
        None,
    );
    assert_eq!(
        browser.user_config.toolbars.second_row(ToolbarBar::Top),
        None
    );
    assert_eq!(browser.top_toolbar().rows.last(), Some(&RowItems::NewRow));
}
