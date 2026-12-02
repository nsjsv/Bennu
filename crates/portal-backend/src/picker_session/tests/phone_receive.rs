//! 从手机接收：侧栏点了开服务、出二维码，收完进接收目录选中收到的；关掉以后服务的收尾不理；
//! 保存窗、选文件夹窗口里没有这一项。

use super::*;
use crate::picker_session::phone_receive::{PhoneReceive, PhoneReceiveMessage, PhoneReceiveUpdate};

fn receive(session: &mut PickerSession, update: PhoneReceiveUpdate) -> SessionEffect {
    session.update(SessionMessage::PhoneReceive(PhoneReceiveMessage::Updated(
        update,
    )))
}

fn file(path: &Path) -> DirectoryEntry {
    DirectoryEntry::new(
        path.to_path_buf(),
        FileKind::File,
        file_core::entry::EntryMetadata::default(),
        false,
        false,
        false,
    )
}

#[test]
fn files_from_the_phone_are_selected_where_they_were_saved() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: true,
        directory: false,
    });
    assert!(session.offers_phone_receive());
    let request = || SessionMessage::PhoneReceive(PhoneReceiveMessage::Requested);
    assert!(matches!(
        session.update(request()),
        SessionEffect::StartPhoneReceive
    ));
    assert!(matches!(session.update(request()), SessionEffect::None));

    receive(
        &mut session,
        PhoneReceiveUpdate::Started {
            urls: vec![
                "http://192.168.1.5:40000/a".to_owned(),
                "http://10.0.0.2:40000/a".to_owned(),
            ],
            local_send_name: Some("书房电脑".to_owned()),
        },
    );
    session.update(SessionMessage::PhoneReceive(
        PhoneReceiveMessage::AddressSwitched,
    ));
    assert!(matches!(
        session.phone_receive(),
        Some(PhoneReceive::Waiting { shown: 1, .. })
    ));

    receive(
        &mut session,
        PhoneReceiveUpdate::Sending {
            files: vec![("a".to_owned(), 300), ("b".to_owned(), 100)],
        },
    );
    receive(
        &mut session,
        PhoneReceiveUpdate::Progress {
            file_id: "a".to_owned(),
            received: 150,
        },
    );
    assert_eq!(
        session.phone_receive().and_then(PhoneReceive::progress),
        Some((150, 400))
    );

    let downloads = PathBuf::from("/home/me/Downloads");
    let saved = vec![downloads.join("IMG_1.jpg"), downloads.join("IMG_2.jpg")];
    let effect = receive(
        &mut session,
        PhoneReceiveUpdate::Finished {
            saved: saved.clone(),
            missing: 1,
        },
    );
    assert!(session.phone_receive().is_none());
    assert!(
        session.sidebar().notice.is_some(),
        "one file did not arrive"
    );
    assert!(matches!(
        &effect,
        SessionEffect::NavigateLocation(location)
            if *location == PickerLocation::Directory(downloads.clone())
    ));
    session.update(SessionMessage::ScanReady(Box::new(DirectoryScanResult {
        location: PickerLocation::Directory(downloads),
        outcome: Ok(DirectoryScanOutcome {
            entries: saved.iter().map(|path| file(path)).collect(),
            ..Default::default()
        }),
    })));
    let mut selected = session.selected_paths();
    selected.sort();
    assert_eq!(selected, saved);
}

#[test]
fn closing_stops_the_service_and_its_late_news_is_ignored() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    let folder = session.current_directory().unwrap().to_path_buf();
    session.update(SessionMessage::PhoneReceive(PhoneReceiveMessage::Requested));
    assert!(matches!(
        session.update(SessionMessage::PhoneReceive(PhoneReceiveMessage::Closed)),
        SessionEffect::StopPhoneReceive
    ));
    let effect = receive(
        &mut session,
        PhoneReceiveUpdate::Finished {
            saved: vec![PathBuf::from("/home/me/Downloads/late.jpg")],
            missing: 0,
        },
    );
    assert!(matches!(effect, SessionEffect::None));
    assert_eq!(session.current_directory(), Some(folder.as_path()));
}

#[test]
fn only_windows_that_pick_files_receive_from_the_phone() {
    for kind in [
        PickerKind::SaveFile { default_name: None },
        PickerKind::OpenFile {
            multiple: false,
            directory: true,
        },
    ] {
        let (session, _receiver) = session(kind);
        assert!(!session.offers_phone_receive());
    }
}
