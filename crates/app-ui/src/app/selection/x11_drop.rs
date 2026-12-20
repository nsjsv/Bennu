use std::path::PathBuf;

use desktop_linux::{
    X11DndDropPosition, X11DndEvent, X11DndFileDrop, X11DndWindowHandle, X11FileDropTargetEvent,
    X11FileDropTargetSessionId,
};
use bennu_ui_types::{Point, Rectangle, Size};

use super::FileBrowser;
use crate::config;
use crate::model::{
    FileDragHitTestBounds, FileDropLayoutState, TabDropDestination, TabFileDropTarget,
    TabFileDropTargetBounds,
};
use file_operations::QueuedFileOperation;

#[test]
fn x11_multi_file_trash_tab_queues_one_explicit_path_batch() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let target = add_inactive_trash_tab(&mut browser);
    let id = X11FileDropTargetSessionId::unique();
    let request = begin_session(&mut browser, id, position(1, 50, 20), 1.0, 1);
    drop(browser.accept_drop_layout(
        request,
        tab_bounds(target, rectangle(0.0, 0.0, 100.0, 40.0)),
    ));
    drop(browser.accept_x11_target_event(
        X11FileDropTargetEvent::Dropped {
            target_session_id: id,
            position: position(1, 50, 20),
        },
        1.0,
        1,
    ));
    let paths = vec![
        PathBuf::from("/tmp/dropped-a.txt"),
        PathBuf::from("/tmp/dropped-b.txt"),
    ];
    let tasks_before = browser.operation_queue.tasks().len();
    drop(browser.accept_x11_file_drop(X11DndFileDrop {
        target_session_id: id,
        payload: x11_files(paths.clone()),
    }));
    drop(browser.accept_x11_file_drop(X11DndFileDrop {
        target_session_id: id,
        payload: x11_files(paths.clone()),
    }));

    assert_eq!(browser.operation_queue.tasks().len(), tasks_before + 1);
    assert!(matches!(
        browser.operation_queue.tasks().last().map(|task| &task.operation),
        Some(QueuedFileOperation::Trash { paths: actual }) if actual == &paths
    ));
}

#[test]
fn stale_runtime_failure_does_not_replace_current_runtime() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    drop(browser.accept_x11_dnd_handle(Ok(Some(X11DndWindowHandle::new(10, 0))), 1.0));
    let stale_id = browser
        .x11_dnd
        .as_ref()
        .expect("first X11 runtime")
        .controller
        .id();
    drop(browser.accept_x11_dnd_handle(Ok(Some(X11DndWindowHandle::new(11, 0))), 1.0));
    let current_id = browser
        .x11_dnd
        .as_ref()
        .expect("current X11 runtime")
        .controller
        .id();

    drop(browser.accept_x11_dnd_event(
        stale_id,
        X11DndEvent::RuntimeFailed("stale failure".to_owned()),
    ));
    assert_eq!(
        browser
            .x11_dnd
            .as_ref()
            .map(|runtime| runtime.controller.id()),
        Some(current_id)
    );
    assert!(browser.current_error().is_none());
}

#[test]
fn runtime_replacement_clears_old_session_and_equal_scale_keeps_generation() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    drop(browser.accept_x11_dnd_handle(Ok(Some(X11DndWindowHandle::new(10, 0))), 1.0));
    let id = X11FileDropTargetSessionId::unique();
    begin_session(&mut browser, id, position(1, 20, 20), 1.0, 1);

    drop(browser.accept_x11_scale_factor(browser.main_window, 1.0));
    assert_eq!(
        browser
            .x11_dnd
            .as_ref()
            .map(|runtime| runtime.scale_generation),
        Some(1)
    );
    assert!(browser.file_drop_session.is_some());

    drop(browser.accept_x11_dnd_handle(Ok(Some(X11DndWindowHandle::new(11, 0))), 1.0));
    assert!(browser.file_drop_session.is_none());
}

fn begin_session(
    browser: &mut FileBrowser,
    id: X11FileDropTargetSessionId,
    position: X11DndDropPosition,
    scale_factor: f32,
    scale_generation: u64,
) -> crate::model::FileDropLayoutRequest {
    drop(browser.accept_x11_target_event(
        X11FileDropTargetEvent::Entered {
            target_session_id: id,
            position,
        },
        scale_factor,
        scale_generation,
    ));
    match browser
        .file_drop_session
        .as_ref()
        .expect("X11 drop session")
        .layout
    {
        FileDropLayoutState::Pending(request) => request,
        FileDropLayoutState::Ready { .. } => panic!("new X11 session must measure layout"),
    }
}

fn add_inactive_trash_tab(browser: &mut FileBrowser) -> TabFileDropTarget {
    let original_tab_id = browser.active_tab_id();
    drop(browser.open_trash_in_new_tab());
    let target_tab_id = browser.active_tab_id();
    drop(browser.select_tab(original_tab_id));
    TabFileDropTarget {
        pane_id: browser.active_pane_id(),
        tab_id: target_tab_id,
        destination: TabDropDestination::Trash,
    }
}

fn tab_bounds(target: TabFileDropTarget, bounds: Rectangle) -> FileDragHitTestBounds {
    FileDragHitTestBounds {
        tabs: vec![TabFileDropTargetBounds { target, bounds }],
        ..FileDragHitTestBounds::default()
    }
}

fn rectangle(x: f32, y: f32, width: f32, height: f32) -> Rectangle {
    Rectangle::new(Point::new(x, y), Size::new(width, height))
}

fn position(scale_generation: u64, client_x: i16, client_y: i16) -> X11DndDropPosition {
    X11DndDropPosition {
        root_x: client_x,
        root_y: client_y,
        client_x,
        client_y,
        timestamp: 7,
        scale_generation,
    }
}

/// X11 报的是客户区物理像素：除以窗口缩放、再除以按正文字号的界面缩放，才是布局坐标。
#[test]
fn x11_drop_positions_follow_window_and_interface_scale() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    drop(browser.select_text_size(18));
    let id = X11FileDropTargetSessionId::unique();

    begin_session(&mut browser, id, position(1, 360, 180), 2.0, 1);

    let drop_position = browser
        .file_drop_session
        .as_ref()
        .and_then(|session| session.position)
        .expect("drop position");
    let units = 2.0 * 18.0 / 13.0;
    assert!(
        (drop_position.x - 360.0 / units).abs() < 0.001,
        "{drop_position:?}"
    );
    assert!(
        (drop_position.y - 180.0 / units).abs() < 0.001,
        "{drop_position:?}"
    );
}

fn x11_files(paths: Vec<PathBuf>) -> desktop_linux::DroppedPayload {
    desktop_linux::DroppedPayload::Files(desktop_linux::FileClipboardSelection::new(
        desktop_linux::FileClipboardOperation::Copy,
        paths,
        desktop_linux::FileAccess::Own,
    ))
}
