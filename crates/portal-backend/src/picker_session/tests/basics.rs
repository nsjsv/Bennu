//! 基础功能：文件夹监视重读、地址栏输文件路径、保存名字框输文件夹。

use super::*;

fn scan_ready(location: PickerLocation, names: &[&str]) -> SessionMessage {
    let directory = location.directory().unwrap().to_path_buf();
    let entries = names
        .iter()
        .map(|name| {
            DirectoryEntry::new(
                directory.join(name),
                FileKind::File,
                file_core::entry::EntryMetadata::default(),
                false,
                false,
                false,
            )
        })
        .collect();
    SessionMessage::ScanReady(Box::new(DirectoryScanResult {
        location,
        outcome: Ok(DirectoryScanOutcome {
            entries,
            ..Default::default()
        }),
    }))
}

#[test]
fn a_change_in_the_shown_folder_rescans_it_and_keeps_what_is_still_there_selected() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: true,
        directory: false,
    });
    let here = session.location().clone();
    session.update(scan_ready(here.clone(), &["a.txt", "b.txt", "c.txt"]));
    session.update(session.entry_click(0, false, false));
    session.update(session.entry_click(2, true, false));
    assert_eq!(
        session.watched_directories(),
        vec![here.directory().unwrap().to_path_buf()]
    );

    let effect = session.update(SessionMessage::DirectoryChanged {
        directory: here.directory().unwrap().to_path_buf(),
    });
    assert!(
        matches!(&effect, SessionEffect::Rescan(locations) if *locations == vec![here.clone()])
    );
    // 重读期间列表不清。
    assert_eq!(session.rows().len(), 3);

    // c.txt 被删了：a.txt 还选着，c.txt 不再算选中。
    session.update(scan_ready(here.clone(), &["a.txt", "b.txt", "new.txt"]));
    let selected: Vec<_> = session
        .selected_paths()
        .into_iter()
        .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(selected, ["a.txt"]);

    // 不再看着的文件夹报来的变化不理。
    let effect = session.update(SessionMessage::DirectoryChanged {
        directory: PathBuf::from("/somewhere/else"),
    });
    assert!(matches!(effect, SessionEffect::None));
}

#[test]
fn refresh_rescans_the_location_and_every_shown_expansion() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    seeded_listing(&mut session, &[("folder", FileKind::Directory)]);
    let folder = session.row_path(0);
    session.update(session.expand_toggle(0));
    // 还在读的展开不监视。
    assert!(!session.watched_directories().contains(&folder));
    session.update(scan_ready(
        PickerLocation::Directory(folder.clone()),
        &["inner.txt"],
    ));
    assert!(session.watched_directories().contains(&folder));

    let effect = session.update(SessionMessage::RefreshPressed);
    let SessionEffect::Rescan(locations) = effect else {
        panic!("F5 rescans");
    };
    assert_eq!(
        locations,
        vec![
            session.location().clone(),
            PickerLocation::Directory(folder)
        ]
    );
}

#[test]
fn a_typed_file_path_opens_its_folder_and_confirms_the_file() {
    let (mut session, mut receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    let elsewhere = tempfile::tempdir().unwrap();
    let file = elsewhere.path().join("report.txt");
    fs::write(&file, b"x").unwrap();

    session.update(SessionMessage::AddressEditingStarted);
    session.update(SessionMessage::AddressEditChanged(
        file.to_string_lossy().into_owned(),
    ));
    let effect = session.update(SessionMessage::AddressEditingSubmitted);
    let folder = PickerLocation::Directory(elsewhere.path().to_path_buf());
    assert!(matches!(&effect, SessionEffect::NavigateLocation(location) if *location == folder));

    let effect = session.update(scan_ready(folder, &["other.txt", "report.txt"]));
    assert!(matches!(&effect, SessionEffect::Confirmed(paths) if *paths == vec![file.clone()]));
    let Ok(PickerResolution::Confirmed(payload)) = receiver.try_recv() else {
        panic!("the typed file is returned");
    };
    assert_eq!(payload.paths, vec![file]);
}

#[test]
fn a_folder_typed_into_the_save_name_is_entered_instead_of_overwritten() {
    let (mut session, _receiver) = session(PickerKind::SaveFile { default_name: None });
    let base = session.current_directory().unwrap().to_path_buf();
    fs::create_dir(base.join("photos")).unwrap();

    session.update(SessionMessage::NameInputChanged("photos".to_string()));
    let effect = session.update(SessionMessage::ConfirmPressed);
    assert!(matches!(
        &effect,
        SessionEffect::NavigateLocation(location)
            if *location == PickerLocation::Directory(base.join("photos"))
    ));
    assert_eq!(session.name_input(), "");
    assert!(session.overwrite_targets().is_empty());

    // `~`、相对路径照地址栏解析：`../x.txt` 存到上一级。
    session.update(scan_ready(
        PickerLocation::Directory(base.join("photos")),
        &[],
    ));
    session.update(SessionMessage::NameInputChanged("../x.txt".to_string()));
    let effect = session.update(SessionMessage::ConfirmPressed);
    assert!(
        matches!(&effect, SessionEffect::Confirmed(paths) if *paths == vec![base.join("x.txt")])
    );
}
