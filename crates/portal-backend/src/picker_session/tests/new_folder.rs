//! 新建文件夹：哪些窗口有、预填不重名、名字不合法当场说、建好直接进去。

use super::{seeded_listing, session};
use crate::picker_request::PickerKind;
use crate::picker_session::{PickerLocation, SessionEffect, SessionMessage};
use bennu_localization::tr;
use file_core::entry::FileKind;

#[test]
fn save_and_folder_pickers_offer_it_and_the_trash_does_not() {
    let (save, _receiver) = session(PickerKind::SaveFile { default_name: None });
    assert!(save.offers_new_folder() && save.can_create_folder());
    let (folder, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: true,
    });
    assert!(folder.offers_new_folder());
    let (open, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    assert!(!open.offers_new_folder());

    let (mut in_trash, _receiver) = session(PickerKind::SaveFile { default_name: None });
    in_trash.update(SessionMessage::SidebarTrashPressed);
    assert_eq!(*in_trash.location(), PickerLocation::Trash);
    assert!(!in_trash.can_create_folder());
    assert!(matches!(
        in_trash.update(SessionMessage::NewFolderStarted),
        SessionEffect::None
    ));
}

#[test]
fn the_suggested_name_skips_names_already_taken() {
    let (mut session, _receiver) = session(PickerKind::SaveFile { default_name: None });
    let base = tr!("New Folder");
    let second = format!("{base} 2");
    seeded_listing(
        &mut session,
        &[(&base, FileKind::Directory), (&second, FileKind::Directory)],
    );
    let effect = session.update(SessionMessage::NewFolderStarted);
    assert!(matches!(effect, SessionEffect::FocusNewFolderName));
    assert_eq!(
        session.new_folder_draft().unwrap().name,
        format!("{base} 3")
    );
}

#[test]
fn an_invalid_name_is_explained_without_creating() {
    let (mut session, _receiver) = session(PickerKind::SaveFile { default_name: None });
    seeded_listing(&mut session, &[]);
    session.update(SessionMessage::NewFolderStarted);
    session.update(SessionMessage::NewFolderNameChanged("a/b".to_string()));
    let effect = session.update(SessionMessage::NewFolderSubmitted);
    assert!(matches!(effect, SessionEffect::None));
    assert!(session.new_folder_draft().unwrap().problem.is_some());
    // 改名字时原因清掉。
    session.update(SessionMessage::NewFolderNameChanged("ok".to_string()));
    assert!(session.new_folder_draft().unwrap().problem.is_none());
}

#[test]
fn a_created_folder_is_entered_and_an_existing_name_is_refused() {
    let (mut session, _receiver) = session(PickerKind::SaveFile { default_name: None });
    seeded_listing(&mut session, &[]);
    let directory = session.current_directory().unwrap().to_path_buf();
    session.update(SessionMessage::NewFolderStarted);
    session.update(SessionMessage::NewFolderNameChanged("照片".to_string()));
    let SessionEffect::CreateFolder(path) = session.update(SessionMessage::NewFolderSubmitted)
    else {
        panic!("应去建文件夹");
    };
    assert_eq!(path, directory.join("照片"));

    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let result = runtime.block_on(crate::picker_session::new_folder::create_folder(
        path.clone(),
    ));
    assert!(path.is_dir());
    let effect = session.update(SessionMessage::NewFolderCreated { result });
    assert!(matches!(effect, SessionEffect::NavigateLocation(_)));
    assert_eq!(session.current_directory(), Some(path.as_path()));
    assert!(session.new_folder_draft().is_none());

    // 同名再建：不覆盖，框里写原因。
    let again = runtime.block_on(crate::picker_session::new_folder::create_folder(path));
    assert!(again.is_err());
}
