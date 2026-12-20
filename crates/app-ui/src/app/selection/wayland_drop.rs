use std::path::PathBuf;

use desktop_linux::{
    FileClipboardOperation, FileClipboardSelection, WaylandDndDropOrigin, WaylandDndDropPosition,
    WaylandDndFileDrop,
    WaylandFileDropTargetEvent, WaylandFileDropTargetSessionId,
};
use bennu_ui_types::{Point, Rectangle, Size};

use super::super::FileBrowser;
use crate::config;
use crate::model::{
    FileDropLayoutState, FileDropPrompt, TabDropDestination, TabFileDropTarget,
    TabFileDropTargetBounds,
};
use file_operations::QueuedFileOperation;

fn rectangle(x: f32, y: f32, width: f32, height: f32) -> Rectangle {
    Rectangle::new(Point::new(x, y), Size::new(width, height))
}

fn external_drop(
    target_session_id: WaylandFileDropTargetSessionId,
    paths: Vec<PathBuf>,
    position: Point,
) -> WaylandDndFileDrop {
    WaylandDndFileDrop {
        target_session_id,
        payload: desktop_linux::DroppedPayload::Files(FileClipboardSelection::new(
            FileClipboardOperation::Copy,
            paths,
            desktop_linux::FileAccess::Own,
        )),
        origin: WaylandDndDropOrigin::External,
        position: Some(WaylandDndDropPosition {
            x: position.x as f64,
            y: position.y as f64,
        }),
    }
}

fn begin_external_session(
    browser: &mut FileBrowser,
    target_session_id: WaylandFileDropTargetSessionId,
    position: Point,
) -> crate::model::FileDropLayoutRequest {
    drop(
        browser.accept_wayland_target_event(WaylandFileDropTargetEvent::Entered {
            target_session_id,
            origin: WaylandDndDropOrigin::External,
            position: WaylandDndDropPosition {
                x: position.x as f64,
                y: position.y as f64,
            },
        }),
    );
    let session = browser.file_drop_session.as_ref().expect("drop session");
    match session.layout {
        FileDropLayoutState::Pending(request) => request,
        FileDropLayoutState::Ready { .. } => panic!("external session must measure layout"),
    }
}

fn drop_target_event(
    target_session_id: WaylandFileDropTargetSessionId,
    position: Point,
) -> WaylandFileDropTargetEvent {
    WaylandFileDropTargetEvent::Dropped {
        target_session_id,
        position: Some(WaylandDndDropPosition {
            x: position.x as f64,
            y: position.y as f64,
        }),
    }
}

fn tab_bounds(target: TabFileDropTarget, bounds: Rectangle) -> crate::model::FileDragHitTestBounds {
    crate::model::FileDragHitTestBounds {
        tabs: vec![TabFileDropTargetBounds { target, bounds }],
        ..crate::model::FileDragHitTestBounds::default()
    }
}

fn add_inactive_directory_tab(browser: &mut FileBrowser, directory: PathBuf) -> TabFileDropTarget {
    let original_tab_id = browser.active_tab_id();
    drop(browser.open_directory_in_new_tab(directory.clone()));
    let target_tab_id = browser.active_tab_id();
    drop(browser.select_tab(original_tab_id));
    TabFileDropTarget {
        pane_id: browser.active_pane_id(),
        tab_id: target_tab_id,
        destination: TabDropDestination::Directory(directory),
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

#[test]
fn wayland_drop_on_inactive_tab_uses_tab_destination() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let target = add_inactive_directory_tab(&mut browser, PathBuf::from("/workspace/tab"));
    let target_session_id = WaylandFileDropTargetSessionId::unique();
    let position = Point::new(50.0, 20.0);
    let sources = vec![
        PathBuf::from("/outside/source.txt"),
        PathBuf::from("/outside/second.txt"),
    ];
    let request = begin_external_session(&mut browser, target_session_id, position);
    drop(browser.accept_drop_layout(
        request,
        tab_bounds(target.clone(), rectangle(0.0, 0.0, 100.0, 40.0)),
    ));
    drop(browser.accept_wayland_target_event(drop_target_event(target_session_id, position)));
    drop(browser.accept_wayland_file_drop(external_drop(
        target_session_id,
        sources.clone(),
        position,
    )));

    assert!(matches!(
        &browser.file_drop_prompt,
        Some(FileDropPrompt { paste_directory, paths, .. })
            if paste_directory == &PathBuf::from("/workspace/tab") && paths == &sources
    ));
}

#[test]
fn trash_tab_uses_dropped_paths_instead_of_live_trash_selection() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let target = add_inactive_trash_tab(&mut browser);
    let target_session_id = WaylandFileDropTargetSessionId::unique();
    let position = Point::new(50.0, 20.0);
    let dropped_path = PathBuf::from("/tmp/dropped.txt");
    browser
        .tab_mut()
        .selected_paths
        .insert(PathBuf::from("/tmp/unrelated.txt"));
    let request = begin_external_session(&mut browser, target_session_id, position);
    drop(browser.accept_drop_layout(
        request,
        tab_bounds(target, rectangle(0.0, 0.0, 100.0, 40.0)),
    ));
    drop(browser.accept_wayland_target_event(drop_target_event(target_session_id, position)));
    drop(browser.accept_wayland_file_drop(external_drop(
        target_session_id,
        vec![dropped_path.clone()],
        position,
    )));

    assert!(matches!(
        browser.operation_queue.tasks().last().map(|task| &task.operation),
        Some(QueuedFileOperation::Trash { paths }) if paths == &vec![dropped_path]
    ));
}

#[test]
fn closing_tab_after_physical_drop_rejects_late_payload() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let original_tab_id = browser.active_tab_id();
    let target = add_inactive_directory_tab(&mut browser, PathBuf::from("/workspace/closing"));
    let target_session_id = WaylandFileDropTargetSessionId::unique();
    let position = Point::new(50.0, 20.0);
    let request = begin_external_session(&mut browser, target_session_id, position);
    drop(browser.accept_drop_layout(
        request,
        tab_bounds(target.clone(), rectangle(0.0, 0.0, 100.0, 40.0)),
    ));
    drop(browser.accept_wayland_target_event(drop_target_event(target_session_id, position)));
    drop(browser.close_tab(target.tab_id));
    drop(browser.accept_wayland_file_drop(external_drop(
        target_session_id,
        vec![PathBuf::from("/outside/late.txt")],
        position,
    )));

    assert_eq!(browser.active_tab_id(), original_tab_id);
    assert!(browser.file_drop_prompt.is_none());
    assert!(browser.file_drop_session.is_none());
}

#[test]
fn external_native_drag_hover_does_not_plan_edge_scroll() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let target_session_id = WaylandFileDropTargetSessionId::unique();
    let position = Point::new(50.0, 20.0);
    begin_external_session(&mut browser, target_session_id, position);

    let edge_position = Point::new(
        browser.sidebar_width_when_shown + 20.0,
        browser.main_panes_area_top() + 5.0,
    );
    drop(
        browser.accept_wayland_target_event(WaylandFileDropTargetEvent::Moved {
            target_session_id,
            position: WaylandDndDropPosition {
                x: edge_position.x as f64,
                y: edge_position.y as f64,
            },
        }),
    );

    assert!(browser.file_drag_edge_scroll.is_none());
}

