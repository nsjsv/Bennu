//! 主窗口哪里能拖窗口：侧栏列表下面的空白按下就拖，列表行上不拖；顶栏控件长按再挪开才拖，
//! 编辑工具栏时不拖（按住是拖起那一项）。

use iced::advanced::clipboard;
use iced::time::{Duration, Instant};
use iced::{event, mouse, window, Event, Font, Pixels, Point, Size};
use iced_runtime::user_interface::{Cache, UserInterface};

use bennu_preview::window_shell::HEADER_BAR_HEIGHT;
use bennu_theme::sidebar_rows::{SIDEBAR_LIST_PADDING_TOP, SIDEBAR_ROW_HEIGHT};

use crate::app::toolbar::ToolbarMessage;
use crate::app::FileBrowser;
use crate::model::Message;
use crate::view::toolbar_layout_tests::browser;

/// 主窗口里依次收到 `events`（同一棵树），返回发出的消息和每个事件有没有被接走。
fn send(browser: &FileBrowser, events: &[Event]) -> (Vec<Message>, Vec<event::Status>) {
    let mut renderer =
        iced::Renderer::Secondary(iced_tiny_skia::Renderer::new(Font::DEFAULT, Pixels(13.0)));
    let mut ui = UserInterface::build(
        crate::view::view_browser(browser),
        Size::new(browser.main_window_width, browser.main_window_height),
        Cache::default(),
        &mut renderer,
    );
    let mut messages = Vec::new();
    let mut statuses = Vec::new();
    let mut cursor = mouse::Cursor::Unavailable;
    for event in events {
        if let Event::Mouse(mouse::Event::CursorMoved { position }) = event {
            cursor = mouse::Cursor::Available(*position);
        }
        let (_, status) = ui.update(
            std::slice::from_ref(event),
            cursor,
            &mut renderer,
            &mut clipboard::Null,
            &mut messages,
        );
        statuses.extend(status);
    }
    (messages, statuses)
}

fn moved_to(position: Point) -> Event {
    Event::Mouse(mouse::Event::CursorMoved { position })
}

fn pressed() -> Event {
    Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
}

fn drags_the_window(messages: &[Message]) -> bool {
    messages
        .iter()
        .any(|message| matches!(message, Message::WindowDragRequested(_)))
}

#[test]
fn the_blank_under_the_sidebar_list_moves_the_window_and_its_rows_do_not() {
    let browser = browser(1200.0);
    let first_row = Point::new(
        60.0,
        HEADER_BAR_HEIGHT + SIDEBAR_LIST_PADDING_TOP + SIDEBAR_ROW_HEIGHT / 2.0,
    );
    let (messages, _) = send(&browser, &[moved_to(first_row), pressed()]);
    assert!(!drags_the_window(&messages), "{messages:?}");

    let blank = Point::new(60.0, browser.main_window_height - 50.0);
    let (messages, _) = send(&browser, &[moved_to(blank), pressed()]);
    assert!(drags_the_window(&messages), "{messages:?}");
}

/// 顶栏第一行里第一个接按下的控件（禁用的按钮不接，按下落到拖动面上）。
fn first_control_in_the_top_bar(browser: &FileBrowser) -> Point {
    (browser.sidebar_layout_width() as u32..browser.main_window_width as u32)
        .step_by(4)
        .map(|x| Point::new(x as f32, HEADER_BAR_HEIGHT / 2.0))
        .find(|&at| {
            let (messages, statuses) = send(browser, &[moved_to(at), pressed()]);
            statuses[1] == event::Status::Captured && !drags_the_window(&messages)
        })
        .expect("the top bar has a control")
}

fn held_then_moved(browser: &FileBrowser) -> Vec<Message> {
    let at = first_control_in_the_top_bar(browser);
    let (messages, _) = send(
        browser,
        &[
            moved_to(at),
            pressed(),
            // 事件先造好再送进去，按下记的时刻比这里晚，多留余量。
            Event::Window(window::Event::RedrawRequested(
                Instant::now() + Duration::from_secs(5),
            )),
            moved_to(Point::new(at.x + 30.0, at.y)),
        ],
    );
    messages
}

#[test]
fn holding_a_top_bar_control_moves_the_window_except_while_arranging_the_toolbar() {
    let mut browser = browser(1200.0);
    let messages = held_then_moved(&browser);
    assert!(drags_the_window(&messages), "{messages:?}");

    drop(browser.update(Message::Toolbar(ToolbarMessage::CustomizeRequested)));
    let messages = held_then_moved(&browser);
    assert!(!drags_the_window(&messages), "{messages:?}");
}
