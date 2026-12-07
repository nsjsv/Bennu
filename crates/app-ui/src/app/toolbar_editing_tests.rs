use std::path::PathBuf;

use iced::keyboard::{key, Key, Modifiers};
use iced::{event, Point};

use super::*;
use crate::app::toolbar::ToolbarMessage;
use crate::config;
use crate::model::{BrowserLocation, ContextMenuState};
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
fn toolbar_context_menu_opens_outside_editing() {
    let mut browser = browser();
    send(
        &mut browser,
        ToolbarMessage::ContextMenuRequested {
            position: Point::new(20.0, 20.0),
        },
    );
    assert!(matches!(
        browser.context_menu,
        Some(ContextMenuState::Toolbar(_))
    ));
}

#[test]
fn toolbar_context_menu_does_not_open_while_editing() {
    let mut browser = editing_browser();
    send(
        &mut browser,
        ToolbarMessage::ContextMenuRequested {
            position: Point::new(20.0, 600.0),
        },
    );
    assert!(browser.context_menu.is_none());
}

#[test]
fn the_main_window_lays_out_while_toolbars_are_edited_and_an_item_is_dragged() {
    for width in [1200.0, 480.0] {
        let mut browser = crate::view::toolbar_layout_tests::browser(width);
        // 底部条清空：编辑时也要留出一条好往里放。
        let [top, _] = ToolbarLayout::default().storage_names(ToolbarBar::Top);
        browser.user_config.toolbars = ToolbarLayout::from_storage_names([&top, &[]], [&[], &[]]).0;
        drop(browser.update(Message::Toolbar(ToolbarMessage::CustomizeRequested)));
        crate::view::toolbar_layout_tests::lay_out(&browser);

        browser.cursor_position.set(Some(Point::new(100.0, 20.0)));
        edit(
            &mut browser,
            ToolbarEditingMessage::DragStarted(ToolbarDragOrigin::Bar {
                bar: ToolbarBar::Top,
                index: 0,
            }),
        );
        let window = browser.main_window;
        for position in [Point::new(150.0, 25.0), Point::new(160.0, 30.0)] {
            drop(browser.update(Message::CursorMoved { window, position }));
        }
        for target in [
            ToolbarDropTarget {
                bar: ToolbarBar::Top,
                strip: 0,
                row: ToolbarRow::First,
                index: 3,
            },
            ToolbarDropTarget {
                bar: ToolbarBar::Bottom,
                strip: 0,
                row: ToolbarRow::First,
                index: 0,
            },
        ] {
            edit(&mut browser, ToolbarEditingMessage::DropTargetMoved(target));
            crate::view::toolbar_layout_tests::lay_out(&browser);
        }
        edit(
            &mut browser,
            ToolbarEditingMessage::FilterChanged("sep".to_owned()),
        );
        crate::view::toolbar_layout_tests::lay_out(&browser);
        assert!(browser
            .toolbar_editing
            .as_ref()
            .is_some_and(|editing| editing.dragging().is_some_and(|drag| drag.item
                == ToolbarItem::Button(crate::shortcuts::ShortcutTarget::Builtin(
                    crate::shortcuts::ShortcutAction::NavigateBack
                )))));
    }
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

/// 和真程序一样跑一圈：建界面、送事件、画、再建。编辑状态下画面、悬停、拖动都不能崩。
#[test]
fn toolbar_editing_survives_a_real_update_and_draw_loop() {
    // 窄到编辑时有按钮收进「»」：程序每次按下都会遍历控件树查焦点，收起的按钮也在树里。
    for width in [1200.0, 760.0] {
        editing_loop(width);
    }
}

fn editing_loop(width: f32) {
    use iced::advanced::clipboard;
    use iced::advanced::renderer::Style;
    use iced::advanced::widget::operation::focusable;
    use iced::{mouse, window, Color, Event, Font, Pixels, Size};
    use iced_runtime::user_interface::{Cache, UserInterface};

    let mut browser = crate::view::toolbar_layout_tests::browser(width);
    let mut renderer =
        iced::Renderer::Secondary(iced_tiny_skia::Renderer::new(Font::DEFAULT, Pixels(13.0)));
    let theme = iced::Theme::Light;
    let size = Size::new(width, 700.0);
    let mut cache = Cache::default();
    let mut frame = |browser: &mut FileBrowser, cache: Cache, events: &[Event], at: Point| {
        let mut ui = UserInterface::build(
            crate::view::view_browser(browser),
            size,
            cache,
            &mut renderer,
        );
        let mut messages = Vec::new();
        let cursor = mouse::Cursor::Available(at);
        let _ = ui.update(
            events,
            cursor,
            &mut renderer,
            &mut clipboard::Null,
            &mut messages,
        );
        ui.operate(
            &renderer,
            &mut focusable::focus::<()>(crate::view::search_input_id()),
        );
        ui.draw(
            &mut renderer,
            &theme,
            &Style {
                text_color: Color::BLACK,
            },
            cursor,
        );
        let cache = ui.into_cache();
        for message in messages {
            drop(browser.update(message));
        }
        cache
    };

    // 右键顶栏空白处，再点「自定义工具栏…」。
    send(
        &mut browser,
        ToolbarMessage::ContextMenuRequested {
            position: Point::new(600.0, 24.0),
        },
    );
    cache = frame(&mut browser, cache, &[], Point::new(600.0, 24.0));
    send(&mut browser, ToolbarMessage::CustomizeRequested);
    let redraw = Event::Window(window::Event::RedrawRequested(std::time::Instant::now()));
    for at in [
        Point::new(600.0, 24.0),
        Point::new(300.0, 24.0),
        Point::new(600.0, 350.0),
        Point::new(400.0, 690.0),
    ] {
        let moved = Event::Mouse(mouse::Event::CursorMoved { position: at });
        cache = frame(&mut browser, cache, &[moved, redraw.clone()], at);
    }
    // 按住顶栏第一个按钮拖起来，在栏上来回挪，再拖到底部条松手。
    let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
    cache = frame(&mut browser, cache, &[press], Point::new(260.0, 24.0));
    for at in [
        Point::new(300.0, 24.0),
        Point::new(500.0, 24.0),
        Point::new(500.0, 690.0),
    ] {
        let moved = Event::Mouse(mouse::Event::CursorMoved { position: at });
        let window = browser.main_window;
        drop(browser.update(Message::CursorMoved {
            window,
            position: at,
        }));
        cache = frame(&mut browser, cache, &[moved, redraw.clone()], at);
    }
    release(&mut browser);
    let _ = frame(&mut browser, cache, &[redraw], Point::new(500.0, 690.0));
    assert!(browser.toolbar_editing.is_some());
}

/// 从顶栏拖起一项往下拖过文件区、面板，拖着的那一项要一直跟着指针：盖在上面的淡罩、面板
/// 吃掉指针移动的话，窗口根部收不到，指针位置就停在进来那一刻。
#[test]
fn toolbar_drag_ghost_follows_the_pointer_over_the_file_area() {
    use iced::advanced::clipboard;
    use iced::advanced::renderer::Style;
    use iced::{mouse, window, Color, Event, Font, Pixels, Size};
    use iced_runtime::user_interface::{Cache, UserInterface};

    let mut browser = crate::view::toolbar_layout_tests::browser(1200.0);
    let main = browser.main_window;
    let mut renderer =
        iced::Renderer::Secondary(iced_tiny_skia::Renderer::new(Font::DEFAULT, Pixels(13.0)));
    let size = Size::new(1200.0, 700.0);
    let mut frame = |browser: &mut FileBrowser, cache: Cache, events: &[Event], at: Point| {
        let mut ui = UserInterface::build(browser.view(main), size, cache, &mut renderer);
        let mut messages = Vec::new();
        let cursor = mouse::Cursor::Available(at);
        let _ = ui.update(
            events,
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
        let cache = ui.into_cache();
        for message in messages {
            drop(browser.update(message));
        }
        cache
    };
    send(&mut browser, ToolbarMessage::CustomizeRequested);
    let mut cache = frame(&mut browser, Cache::default(), &[], Point::new(260.0, 24.0));
    // 按下顶栏第一个按钮（全局事件那一路由订阅发，这里照它补上）。
    let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
    drop(browser.update(Message::WindowPointerPressed {
        window: main,
        button: mouse::Button::Left,
        status: event::Status::Captured,
    }));
    cache = frame(&mut browser, cache, &[press], Point::new(260.0, 24.0));
    let redraw = || Event::Window(window::Event::RedrawRequested(std::time::Instant::now()));
    for at in [
        Point::new(270.0, 30.0),
        Point::new(300.0, 80.0),
        Point::new(100.0, 300.0),
        Point::new(600.0, 350.0),
        Point::new(330.0, 500.0),
    ] {
        let moved = Event::Mouse(mouse::Event::CursorMoved { position: at });
        cache = frame(&mut browser, cache, &[moved, redraw()], at);
        assert_eq!(browser.cursor_position.get(), Some(at));
    }
}

/// 从面板里按住一格往外拖：按下之后、挪过激活距离之前，面板也不能吃掉指针移动，
/// 否则拖动永远起不来（2026-12-07 面板里的项拖不出来）。
#[test]
fn toolbar_drag_from_the_palette_gets_going() {
    use iced::advanced::clipboard;
    use iced::advanced::renderer::Style;
    use iced::{mouse, window, Color, Event, Font, Pixels, Size};
    use iced_runtime::user_interface::{Cache, UserInterface};

    let mut browser = crate::view::toolbar_layout_tests::browser(1200.0);
    let main = browser.main_window;
    let mut renderer =
        iced::Renderer::Secondary(iced_tiny_skia::Renderer::new(Font::DEFAULT, Pixels(13.0)));
    let size = Size::new(1200.0, 700.0);
    let mut frame = |browser: &mut FileBrowser, cache: Cache, events: &[Event], at: Point| {
        let mut ui = UserInterface::build(browser.view(main), size, cache, &mut renderer);
        let mut messages = Vec::new();
        let cursor = mouse::Cursor::Available(at);
        let _ = ui.update(
            events,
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
        let cache = ui.into_cache();
        for message in messages {
            drop(browser.update(message));
        }
        cache
    };
    send(&mut browser, ToolbarMessage::CustomizeRequested);
    let start = Point::new(600.0, 350.0);
    let mut cache = frame(&mut browser, Cache::default(), &[], start);
    // 面板里的瓦片按下：它自己发「拖起」，全局那一路记下左键按着。
    browser.cursor_position.set(Some(start));
    drop(browser.update(Message::WindowPointerPressed {
        window: main,
        button: mouse::Button::Left,
        status: event::Status::Captured,
    }));
    edit(
        &mut browser,
        ToolbarEditingMessage::DragStarted(ToolbarDragOrigin::Palette(command(
            ShortcutAction::Copy,
        ))),
    );
    let redraw = || Event::Window(window::Event::RedrawRequested(std::time::Instant::now()));
    for at in [Point::new(610.0, 340.0), Point::new(620.0, 200.0)] {
        let moved = Event::Mouse(mouse::Event::CursorMoved { position: at });
        cache = frame(&mut browser, cache, &[moved, redraw()], at);
    }
    let _ = cache;
    assert!(browser
        .toolbar_editing
        .as_ref()
        .is_some_and(|editing| editing.dragging().is_some()));
}

/// 面板压在淡罩上面：按下面板里的一格要能拖起来。淡罩在下面先把按下吃掉的话，面板里的
/// 按下全都没反应（2026-12-07，浮层事件是从下往上给的）。
#[test]
fn toolbar_palette_tiles_start_a_drag_when_pressed() {
    use iced::advanced::clipboard;
    use iced::{mouse, Event, Font, Pixels, Size};
    use iced_runtime::user_interface::{Cache, UserInterface};

    let mut browser = crate::view::toolbar_layout_tests::browser(944.0);
    browser.main_window_height = 1035.0;
    let main = browser.main_window;
    send(&mut browser, ToolbarMessage::CustomizeRequested);
    let mut renderer =
        iced::Renderer::Secondary(iced_tiny_skia::Renderer::new(Font::DEFAULT, Pixels(13.0)));
    let size = Size::new(944.0, 1035.0);
    let mut cache = Cache::default();
    // 面板居中，扫一遍它的范围：哪里按下发出了「从面板拖起」。
    let mut started = Vec::new();
    for y in (300..740).step_by(10) {
        for x in (120..830).step_by(20) {
            let at = Point::new(x as f32, y as f32);
            let mut ui = UserInterface::build(browser.view(main), size, cache, &mut renderer);
            let mut messages = Vec::new();
            let events = [
                Event::Mouse(mouse::Event::CursorMoved { position: at }),
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            ];
            let _ = ui.update(
                &events,
                mouse::Cursor::Available(at),
                &mut renderer,
                &mut clipboard::Null,
                &mut messages,
            );
            cache = ui.into_cache();
            started.extend(messages.into_iter().filter_map(|message| match message {
                Message::Toolbar(ToolbarMessage::Editing(ToolbarEditingMessage::DragStarted(
                    origin @ ToolbarDragOrigin::Palette(_),
                ))) => Some(origin),
                _ => None,
            }));
        }
    }
    // 还没放进栏的格子按下就拖起（哪几格落在扫的点上随面板大小变，不认具体哪一格）。
    assert!(
        started
            .iter()
            .any(|origin| matches!(origin, ToolbarDragOrigin::Palette(item) if !browser.user_config.toolbars.contains(item))),
        "{started:?}"
    );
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
