use std::sync::Arc;

use super::handle::Command;
use super::payload::{drop_origin_for_mime, negotiated_drop_action, start_drop_reading};
use super::*;
use crate::dropped_content::DropStep;
use crate::file_clipboard::{FileClipboardOperation, GNOME_COPIED_FILES_MIME};

/// 只给一种格式时读到的结果（本进程正拖着东西）。
fn read_only(mime: &str, data: &[u8]) -> DroppedPayload {
    let own_drag = WaylandWindowDnd::without_worker()
        .start_file_drag(vec![PathBuf::from("/tmp/source")], test_drag_icon())
        .ok();
    let (mut reading, first) = start_drop_reading(
        &[mime.to_owned()],
        own_drag,
        DropAcceptance::FilesAndContent,
    )
    .expect("accepted");
    assert_eq!(first, mime);
    match reading.accept(mime, data, INTERNAL_FILE_DRAG_MIME) {
        DropStep::Finished(Ok(payload)) => payload,
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn drag_payload_is_operation_neutral_and_uses_uri_list_line_endings() {
    let paths = vec![PathBuf::from("/tmp/a b"), PathBuf::from("/tmp/c")];

    let payload = DragPayload::new(&paths);

    let expected = &b"file:///tmp/a%20b\r\nfile:///tmp/c\r\n"[..];
    assert_eq!(
        payload.for_mime(INTERNAL_FILE_DRAG_MIME).as_deref(),
        Some(expected)
    );
    assert_eq!(payload.for_mime(URI_LIST_MIME).as_deref(), Some(expected));
    assert_eq!(payload.for_mime(GNOME_COPIED_FILES_MIME), None);
    assert!(!FILE_DRAG_SOURCE_MIME_TYPES.contains(&GNOME_COPIED_FILES_MIME));
    assert!(start_drop_reading(
        &[GNOME_COPIED_FILES_MIME.to_owned()],
        None,
        DropAcceptance::FilesAndContent
    )
    .is_some());
}

#[test]
fn drop_payload_forces_copy_even_if_gnome_payload_says_cut() {
    let DroppedPayload::Files(selection) =
        read_only(GNOME_COPIED_FILES_MIME, b"cut\nfile:///tmp/source")
    else {
        panic!("files");
    };

    assert_eq!(selection.operation, FileClipboardOperation::Copy);
    assert_eq!(selection.paths, vec![PathBuf::from("/tmp/source")]);
    assert_eq!(
        drop_origin_for_mime(GNOME_COPIED_FILES_MIME, None).unwrap(),
        WaylandDndDropOrigin::External
    );
}

#[test]
fn source_actions_intersect_copy_only_and_internal_move_only_targets() {
    assert_eq!(FILE_DRAG_SOURCE_ACTIONS & DndAction::Copy, DndAction::Copy);
    assert_eq!(FILE_DRAG_SOURCE_ACTIONS & DndAction::Move, DndAction::Move);
    assert_eq!(FILE_DRAG_SOURCE_ACTIONS, DndAction::Copy | DndAction::Move);
}

#[test]
fn internal_mime_negotiates_move_while_external_mimes_negotiate_copy() {
    assert_eq!(
        negotiated_drop_action(INTERNAL_FILE_DRAG_MIME),
        DndAction::Move
    );
    assert_eq!(
        negotiated_drop_action(GNOME_COPIED_FILES_MIME),
        DndAction::Copy
    );
    assert_eq!(negotiated_drop_action(URI_LIST_MIME), DndAction::Copy);
}

#[test]
fn internal_drag_payload_requires_and_preserves_source_session() {
    let window = WaylandWindowDnd::without_worker();
    let session_id = window
        .start_file_drag(vec![PathBuf::from("/tmp/source")], test_drag_icon())
        .unwrap();
    let DroppedPayload::Files(selection) =
        read_only(INTERNAL_FILE_DRAG_MIME, b"file:///tmp/source\r\n")
    else {
        panic!("files");
    };

    assert_eq!(selection.operation, FileClipboardOperation::Move);
    assert_eq!(selection.paths, vec![PathBuf::from("/tmp/source")]);
    assert_eq!(
        drop_origin_for_mime(INTERNAL_FILE_DRAG_MIME, Some(session_id)).unwrap(),
        WaylandDndDropOrigin::Internal(session_id)
    );
    assert!(matches!(
        drop_origin_for_mime(INTERNAL_FILE_DRAG_MIME, None),
        Err(WaylandDndError::InternalDropSessionUnavailable)
    ));
}

fn test_drag_icon() -> WaylandFileDragIcon {
    WaylandFileDragIcon::new(1, 1, vec![10, 20, 30, 255]).unwrap()
}

#[test]
fn window_sends_identified_file_drag_command_to_the_worker() {
    let window = WaylandWindowDnd::without_worker();
    let path = PathBuf::from("/tmp/source");

    let session_id = window
        .start_file_drag(vec![path.clone()], test_drag_icon())
        .unwrap();

    let command = window.data_device().parked_commands().try_recv().unwrap();
    let Command::StartFileDrag {
        window: received_window,
        session_id: received_session_id,
        paths,
        icon,
    } = command
    else {
        panic!("a file drag command");
    };
    assert_eq!(received_window, window.key());
    assert_eq!(received_session_id, session_id);
    assert_eq!(paths, vec![path]);
    assert_eq!(icon.width(), 1);
    assert_eq!(icon.height(), 1);
    assert_eq!(icon.premultiplied_rgba(), &[10, 20, 30, 255]);
}

#[test]
fn target_events_preserve_offer_session_identity_for_internal_and_external_origins() {
    let window = WaylandWindowDnd::without_worker();
    let source_session_id = window
        .start_file_drag(vec![PathBuf::from("/tmp/source")], test_drag_icon())
        .unwrap();

    for origin in [
        WaylandDndDropOrigin::Internal(source_session_id),
        WaylandDndDropOrigin::External,
    ] {
        let target_session_id = WaylandFileDropTargetSessionId::unique();
        for event in [
            WaylandFileDropTargetEvent::Entered {
                target_session_id,
                origin,
                position: WaylandDndDropPosition { x: 1.0, y: 2.0 },
            },
            WaylandFileDropTargetEvent::Moved {
                target_session_id,
                position: WaylandDndDropPosition { x: 3.0, y: 4.0 },
            },
            WaylandFileDropTargetEvent::Left { target_session_id },
            WaylandFileDropTargetEvent::Dropped {
                target_session_id,
                position: Some(WaylandDndDropPosition { x: 5.0, y: 6.0 }),
            },
        ] {
            assert_eq!(event.target_session_id(), target_session_id);
        }
    }
}

#[test]
fn target_session_ids_are_distinct_from_each_other() {
    assert_ne!(
        WaylandFileDropTargetSessionId::unique(),
        WaylandFileDropTargetSessionId::unique()
    );
}

#[test]
fn windows_get_unique_file_drag_session_ids() {
    let window = WaylandWindowDnd::without_worker();

    let first = window
        .start_file_drag(vec![PathBuf::from("/tmp/first")], test_drag_icon())
        .unwrap();
    let second = window
        .start_file_drag(vec![PathBuf::from("/tmp/second")], test_drag_icon())
        .unwrap();

    assert_ne!(first, second);
}

#[test]
fn a_file_drag_without_paths_is_refused() {
    let window = WaylandWindowDnd::without_worker();

    let error = window
        .start_file_drag(Vec::new(), test_drag_icon())
        .unwrap_err();

    assert!(matches!(error, WaylandDndCommandError::NoPaths));
}

#[test]
fn file_drag_icon_validates_dimensions_and_pixel_length() {
    assert!(matches!(
        WaylandFileDragIcon::new(0, 1, Vec::new()),
        Err(WaylandFileDragIconError::InvalidDimensions {
            width: 0,
            height: 1
        })
    ));
    assert!(matches!(
        WaylandFileDragIcon::new(2, 2, vec![0; 15]),
        Err(WaylandFileDragIconError::InvalidPixelLength {
            expected: 16,
            actual: 15,
            ..
        })
    ));
}

/// 另一个进程（另一个窗口、文件选择窗）拖来的：内部格式对不上本进程的拖动，按同时给的文件列表收，
/// 不报“没有对应的拖动会话”。
#[test]
fn another_process_internal_drag_is_read_as_its_file_list() {
    let offered = [INTERNAL_FILE_DRAG_MIME.to_owned(), URI_LIST_MIME.to_owned()];
    let (_, first) =
        start_drop_reading(&offered, None, DropAcceptance::FilesOnly).expect("accepted");
    assert_eq!(first, URI_LIST_MIME);
    assert_eq!(
        drop_origin_for_mime(&first, None).unwrap(),
        WaylandDndDropOrigin::External
    );
}

/// 只收文件的窗口不收文字、图片；网址列表里不是本机文件的也不收。
#[test]
fn files_only_targets_refuse_content() {
    assert!(start_drop_reading(
        &["text/plain".to_owned(), "image/png".to_owned()],
        None,
        DropAcceptance::FilesOnly
    )
    .is_none());
    let (mut reading, first) = start_drop_reading(
        &[URI_LIST_MIME.to_owned(), "image/png".to_owned()],
        None,
        DropAcceptance::FilesOnly,
    )
    .expect("a uri list is offered");
    assert!(matches!(
        reading.accept(&first, b"https://example.com/a.png\r\n", ""),
        DropStep::Finished(Err(_))
    ));
}

#[test]
fn a_payload_bigger_than_the_pipe_is_written_while_the_same_thread_reads_it() {
    use std::io::Read;
    use std::os::fd::OwnedFd;

    use smithay_client_toolkit::data_device_manager::WritePipe;

    use super::payload::send_when_writable;

    // 拖到自己窗口里：读的那头和写的那头在同一个线程的事件循环里，写不能等读。
    let payload: Arc<[u8]> = "file:///tmp/a\r\n".repeat(64 * 1024).into_bytes().into();
    let (mut reader, writer) = std::io::pipe().unwrap();
    let mut event_loop = EventLoop::<()>::try_new().unwrap();
    send_when_writable(
        &event_loop.handle(),
        WritePipe::from(OwnedFd::from(writer)),
        payload.clone(),
    );

    let mut received = Vec::new();
    let mut chunk = vec![0; 64 * 1024];
    loop {
        event_loop.dispatch(Duration::ZERO, &mut ()).unwrap();
        match reader.read(&mut chunk).unwrap() {
            0 => break,
            count => received.extend_from_slice(&chunk[..count]),
        }
    }
    assert_eq!(received, &payload[..]);
}
