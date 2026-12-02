//! Ctrl+V：截图在正在看的文件夹里存成文件并选中；复制来的文件和拖进来一样；保存窗里不收图片。

use std::sync::Arc;

use super::*;
use crate::picker_session::paste::ClipboardOffer;

fn screenshot() -> ClipboardOffer {
    ClipboardOffer::Image {
        extension: "png".to_owned(),
        bytes: Arc::from(&b"\x89PNG"[..]),
    }
}

#[test]
fn a_pasted_screenshot_is_saved_in_the_folder_and_selected() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    let folder = session.current_directory().unwrap().to_path_buf();
    assert!(matches!(
        session.update(SessionMessage::PasteRequested),
        SessionEffect::ReadClipboard
    ));
    let effect = session.update(SessionMessage::ClipboardRead(screenshot()));
    let SessionEffect::SavePastedImage { path, .. } = effect else {
        panic!("the image is saved");
    };
    assert_eq!(path, folder.join("Screenshot.png"));

    // 重名时存成了别的名字：选中的是真正存下的那个。
    let saved = folder.join("Screenshot (2).png");
    let effect = session.update(SessionMessage::PastedImageSaved(Ok(saved.clone())));
    assert!(matches!(effect, SessionEffect::Rescan(_)));
    let entry = DirectoryEntry::new(
        saved.clone(),
        FileKind::File,
        file_core::entry::EntryMetadata::default(),
        false,
        false,
        false,
    );
    session.update(SessionMessage::ScanReady(Box::new(DirectoryScanResult {
        location: PickerLocation::Directory(folder),
        outcome: Ok(DirectoryScanOutcome {
            entries: vec![entry],
            ..Default::default()
        }),
    })));
    assert_eq!(session.selected_paths(), vec![saved]);
}

#[test]
fn save_windows_do_not_take_pasted_images_but_take_copied_files() {
    let (mut session, _receiver) = session(PickerKind::SaveFile { default_name: None });
    let effect = session.update(SessionMessage::ClipboardRead(screenshot()));
    assert!(matches!(effect, SessionEffect::None));
    assert!(session.sidebar().notice.is_some());

    // 复制来的文件：和拖进来一样，进它的文件夹、名字框填它的名字。
    let copied = PathBuf::from("/elsewhere/report.pdf");
    let effect = session.update(SessionMessage::ClipboardRead(ClipboardOffer::Files(vec![
        (copied, FileKind::File),
    ])));
    assert!(matches!(
        &effect,
        SessionEffect::NavigateLocation(location)
            if *location == PickerLocation::Directory(PathBuf::from("/elsewhere"))
    ));
    assert_eq!(session.name_input(), "report.pdf");
}
