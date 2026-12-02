//! 拖文件进选择窗：进它的文件夹并选中；保存窗填名字；文件夹进去（选文件夹窗口选中它）。

use super::*;

fn listing_of(folder: &Path, names: &[(&str, FileKind)]) -> SessionMessage {
    let entries = names
        .iter()
        .map(|(name, kind)| {
            DirectoryEntry::new(
                folder.join(name),
                *kind,
                file_core::entry::EntryMetadata::default(),
                false,
                false,
                false,
            )
        })
        .collect();
    SessionMessage::ScanReady(Box::new(DirectoryScanResult {
        location: PickerLocation::Directory(folder.to_path_buf()),
        outcome: Ok(DirectoryScanOutcome {
            entries,
            ..Default::default()
        }),
    }))
}

#[test]
fn dropped_files_open_their_folder_and_get_selected() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: true,
        directory: false,
    });
    let elsewhere = PathBuf::from("/elsewhere");
    let effect = session.update(SessionMessage::ItemsDropped {
        items: vec![
            (elsewhere.join("b.png"), FileKind::File),
            (elsewhere.join("a.png"), FileKind::File),
            (PathBuf::from("/other/c.png"), FileKind::File),
        ],
    });
    assert!(matches!(
        &effect,
        SessionEffect::NavigateLocation(location) if *location == PickerLocation::Directory(elsewhere.clone())
    ));
    session.update(listing_of(
        &elsewhere,
        &[
            ("a.png", FileKind::File),
            ("b.png", FileKind::File),
            ("z.png", FileKind::File),
        ],
    ));
    // 同一文件夹里拖来的两个都选中（别的文件夹的那个不算）。
    assert_eq!(
        session.selected_paths(),
        vec![elsewhere.join("a.png"), elsewhere.join("b.png")]
    );
}

#[test]
fn a_single_choice_window_selects_only_the_first_dropped_file() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    let here = session.current_directory().unwrap().to_path_buf();
    seeded_listing(
        &mut session,
        &[("a.png", FileKind::File), ("b.png", FileKind::File)],
    );
    // 已经在那个文件夹里：马上选中，不重读。
    let effect = session.update(SessionMessage::ItemsDropped {
        items: vec![
            (here.join("b.png"), FileKind::File),
            (here.join("a.png"), FileKind::File),
        ],
    });
    assert!(!matches!(effect, SessionEffect::NavigateLocation(_)));
    assert_eq!(session.selected_paths(), vec![here.join("b.png")]);
}

#[test]
fn a_dropped_file_names_the_save_and_a_dropped_folder_is_entered() {
    let (mut session, _receiver) = session(PickerKind::SaveFile { default_name: None });
    let effect = session.update(SessionMessage::ItemsDropped {
        items: vec![(PathBuf::from("/docs/report.pdf"), FileKind::File)],
    });
    assert!(matches!(
        &effect,
        SessionEffect::NavigateLocation(location)
            if *location == PickerLocation::Directory(PathBuf::from("/docs"))
    ));
    assert_eq!(session.name_input(), "report.pdf");

    let effect = session.update(SessionMessage::ItemsDropped {
        items: vec![(PathBuf::from("/docs/archive"), FileKind::Directory)],
    });
    assert!(matches!(
        &effect,
        SessionEffect::NavigateLocation(location)
            if *location == PickerLocation::Directory(PathBuf::from("/docs/archive"))
    ));
}

#[test]
fn a_folder_picker_selects_a_dropped_folder() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: true,
    });
    session.update(SessionMessage::ItemsDropped {
        items: vec![(PathBuf::from("/media/photos"), FileKind::Directory)],
    });
    session.update(listing_of(
        Path::new("/media"),
        &[
            ("music", FileKind::Directory),
            ("photos", FileKind::Directory),
        ],
    ));
    assert_eq!(
        session.selected_paths(),
        vec![PathBuf::from("/media/photos")]
    );
}
