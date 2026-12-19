//! 右键菜单：条目上 / 空白处有哪些项，复制路径、改名、移到回收站的效果。

use super::*;
use crate::picker_session::context_menu::MenuAction;
use crate::picker_session::marquee::AreaPoint;

const AT: AreaPoint = AreaPoint { x: 40.0, y: 60.0 };

fn actions(session: &PickerSession) -> Vec<MenuAction> {
    session
        .context_menu_items()
        .iter()
        .map(|item| item.action)
        .collect()
}

#[test]
fn right_clicking_an_entry_selects_it_and_offers_path_rename_and_trash() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: true,
        directory: false,
    });
    seeded_listing(
        &mut session,
        &[("a.txt", FileKind::File), ("b.txt", FileKind::File)],
    );
    session.update(SessionMessage::EntryRightClicked {
        path: session.row_path(1),
        at: AT,
    });
    assert_eq!(session.selection(), &[1]);
    assert_eq!(
        actions(&session),
        [
            MenuAction::CopyPaths,
            MenuAction::Rename,
            MenuAction::MoveToTrash
        ]
    );
    let effect = session.update(SessionMessage::ContextActionChosen(MenuAction::CopyPaths));
    assert!(matches!(
        &effect,
        SessionEffect::CopyText(text) if *text == session.row_path(1).display().to_string()
    ));
    assert!(session.context_menu().is_none());

    // 两个都选着时右键其中一个：对着两个，不能改名。
    session.update(SessionMessage::SelectAllPressed);
    session.update(SessionMessage::EntryRightClicked {
        path: session.row_path(0),
        at: AT,
    });
    assert_eq!(
        actions(&session),
        [MenuAction::CopyPaths, MenuAction::MoveToTrash]
    );
    let effect = session.update(SessionMessage::ContextActionChosen(MenuAction::MoveToTrash));
    assert!(matches!(
        &effect,
        SessionEffect::TrashEntries(paths) if paths.len() == 2
    ));
}

#[test]
fn the_blank_menu_toggles_hidden_files_and_copies_the_folder_path() {
    let (mut session, _receiver) = session(PickerKind::SaveFile { default_name: None });
    session.update(SessionMessage::BlankRightClicked { at: AT });
    assert_eq!(
        actions(&session),
        [
            MenuAction::NewFolder,
            MenuAction::ToggleHidden,
            MenuAction::Refresh,
            MenuAction::CopyPaths
        ]
    );
    let shown = session.shows_hidden();
    session.update(SessionMessage::ContextActionChosen(
        MenuAction::ToggleHidden,
    ));
    assert_eq!(session.shows_hidden(), !shown);

    session.update(SessionMessage::BlankRightClicked { at: AT });
    let folder = session.current_directory().unwrap().display().to_string();
    let effect = session.update(SessionMessage::ContextActionChosen(MenuAction::CopyPaths));
    assert!(matches!(&effect, SessionEffect::CopyText(text) if *text == folder));
}

#[test]
fn renaming_checks_the_name_and_selects_the_renamed_entry_after_rereading() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    seeded_listing(&mut session, &[("old.txt", FileKind::File)]);
    let old = session.row_path(0);
    session.update(SessionMessage::EntryRightClicked {
        path: old.clone(),
        at: AT,
    });
    let effect = session.update(SessionMessage::ContextActionChosen(MenuAction::Rename));
    assert!(matches!(effect, SessionEffect::FocusRenameInput));
    assert_eq!(session.rename_draft().unwrap().name, "old.txt");

    // 不合法的名字当场说，不去改。
    session.update(SessionMessage::RenameNameChanged("a/b".to_string()));
    let effect = session.update(SessionMessage::RenameSubmitted);
    assert!(matches!(effect, SessionEffect::None));
    assert!(session.rename_draft().unwrap().problem.is_some());

    session.update(SessionMessage::RenameNameChanged("new.txt".to_string()));
    let effect = session.update(SessionMessage::RenameSubmitted);
    assert!(matches!(
        &effect,
        SessionEffect::RenameEntry { path, name } if *path == old && name == "new.txt"
    ));
    let renamed = old.with_file_name("new.txt");
    let effect = session.update(SessionMessage::EntryRenamed {
        result: Ok(renamed.clone()),
    });
    assert!(matches!(effect, SessionEffect::Rescan(_)));
    assert!(session.rename_draft().is_none());
    // 重读回来：选中改了名的它。
    let ready = SessionMessage::ScanReady(Box::new(DirectoryScanResult {
        location: session.location().clone(),
        outcome: Ok(DirectoryScanOutcome {
            entries: vec![DirectoryEntry::new(
                renamed.clone(),
                FileKind::File,
                file_core::entry::EntryMetadata::default(),
                false,
            )],
            ..Default::default()
        }),
    }));
    session.update(ready);
    assert_eq!(session.selected_paths(), vec![renamed]);
}

#[test]
fn the_trash_only_offers_copying_paths() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    session.update(SessionMessage::SidebarTrashPressed);
    session.update(SessionMessage::ScanReady(Box::new(DirectoryScanResult {
        location: PickerLocation::Trash,
        outcome: Ok(DirectoryScanOutcome {
            entries: vec![DirectoryEntry::new(
                PathBuf::from("/trash/files/x.txt"),
                FileKind::File,
                file_core::entry::EntryMetadata::default(),
                false,
            )],
            ..Default::default()
        }),
    })));
    session.update(SessionMessage::EntryRightClicked {
        path: PathBuf::from("/trash/files/x.txt"),
        at: AT,
    });
    assert_eq!(actions(&session), [MenuAction::CopyPaths]);
}

/// Tondo 版：菜单照列表认好的选中出；选不了的那一项右键时对着光标；点了空白（列表说没有光标）是空白处的菜单。
#[test]
fn the_menu_follows_what_the_list_chose_before_it_opened() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    seeded_listing(
        &mut session,
        &[("docs", FileKind::Directory), ("a.txt", FileKind::File)],
    );
    let items = |session: &PickerSession| -> Vec<MenuAction> {
        session
            .selection_menu_items()
            .iter()
            .map(|item| item.action)
            .collect()
    };
    let folder = session.row_path(0);
    // 选文件的窗口里文件夹选不了：右键它时列表报光标在它上面，菜单还是对着它。
    session.update(SessionMessage::EntriesChosen {
        paths: vec![folder.clone()],
        cursor: Some(folder.clone()),
    });
    assert!(session.selected_paths().is_empty());
    assert_eq!(
        items(&session),
        [
            MenuAction::CopyPaths,
            MenuAction::Rename,
            MenuAction::MoveToTrash
        ]
    );
    let effect = session.update(SessionMessage::SelectionActionChosen(MenuAction::CopyPaths));
    assert!(matches!(
        &effect,
        SessionEffect::CopyText(text) if *text == folder.display().to_string()
    ));
    session.update(SessionMessage::EntriesChosen {
        paths: Vec::new(),
        cursor: None,
    });
    assert_eq!(
        items(&session),
        [
            MenuAction::ToggleHidden,
            MenuAction::Refresh,
            MenuAction::CopyPaths
        ],
        "选文件的窗口没有新建文件夹"
    );
}
