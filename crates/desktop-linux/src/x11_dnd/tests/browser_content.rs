//! 浏览器拖图片：同一次拖放先要网址、再要图片，两次都向真的 X 服务器要。

use super::*;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
const DROP_TIME: u32 = 4242;

#[test]
#[ignore = "requires FILE_MANAGER_X11_DND_INTEGRATION=1 and an isolated X11 server"]
fn real_x11_browser_image_is_read_after_its_address_in_the_same_drop() {
    if std::env::var_os("FILE_MANAGER_X11_DND_INTEGRATION").as_deref()
        != Some(std::ffi::OsStr::new("1"))
    {
        return;
    }
    let (main_conn, screen_num) = x11rb::connect(None).expect("main X11 connection");
    let root = main_conn.setup().roots[screen_num].root;
    let main = create_test_window(&main_conn, root);
    let (source_conn, _) = x11rb::connect(None).expect("source X11 connection");
    let source = create_test_window(&source_conn, root);
    let atoms = X11Atoms::intern(&source_conn).expect("source atoms");
    source_conn
        .set_selection_owner(source, atoms.xdnd_selection, x11rb::CURRENT_TIME)
        .expect("set selection owner")
        .check()
        .expect("set selection owner reply");

    let (event_sender, mut event_receiver) = tokio::sync::mpsc::unbounded_channel();
    let runtime = spawn_x11_file_dnd(
        X11DndWindowHandle::new(main, screen_num),
        X11DndController::new(1),
        crate::DropAcceptance::FilesAndContent,
        event_sender,
    )
    .expect("spawn X11 runtime");
    wait_runtime_event(&mut event_receiver, |event| {
        matches!(event, X11DndEvent::RuntimeReady)
    });
    let proxy = read_property(&main_conn, main, atoms.xdnd_proxy)
        .expect("main proxy property")
        .and_then(|value| value.single_u32(AtomEnum::WINDOW.into()))
        .expect("proxy XID");

    let uri_list = uri_list_atom(&source_conn);
    let png = source_conn
        .intern_atom(false, b"image/png")
        .expect("intern image/png")
        .reply()
        .expect("image/png atom")
        .atom;
    send_client_message(
        &source_conn,
        proxy,
        main,
        atoms.xdnd_enter,
        [source, XDND_VERSION << 24, uri_list, png, 0],
    );
    send_client_message(
        &source_conn,
        proxy,
        main,
        atoms.xdnd_position,
        [source, 0, (20_u32 << 16) | 30, 0, atoms.xdnd_action_copy],
    );
    let status = wait_client_message(&source_conn, atoms.xdnd_status);
    assert_eq!(status.data.as_data32()[1] & 1, 1);
    send_client_message(
        &source_conn,
        proxy,
        main,
        atoms.xdnd_drop,
        [source, 0, DROP_TIME, 0, 0],
    );

    let address: &[u8] = b"https://example.com/cat.png\r\n";
    for (target, bytes) in [(uri_list, address), (png, PNG)] {
        let request = wait_selection_request(&source_conn, atoms.xdnd_selection);
        assert_eq!((request.target, request.time), (target, DROP_TIME));
        source_conn
            .change_property8(
                PropMode::REPLACE,
                request.requestor,
                request.property,
                request.target,
                bytes,
            )
            .expect("write selection")
            .check()
            .expect("write selection reply");
        send_selection_notify(&source_conn, request);
    }

    assert!(matches!(
        wait_runtime_event(&mut event_receiver, |event| {
            matches!(event, X11DndEvent::FilesDropped(_))
        }),
        X11DndEvent::FilesDropped(super::super::X11DndFileDrop {
            payload: crate::DroppedPayload::Content(crate::DroppedContent::Image {
                extension: "png",
                ..
            }),
            ..
        })
    ));
    let finished = wait_client_message(&source_conn, atoms.xdnd_finished);
    assert_eq!(finished.data.as_data32()[1] & 1, 1);

    drop(runtime);
    main_conn.destroy_window(main).expect("destroy main");
    main_conn.flush().expect("flush main teardown");
}
