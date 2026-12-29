//! 右键菜单：条目上 / 空白处有哪些项，复制路径、改名、移到回收站的效果。

use super::*;
use crate::picker_session::context_menu::MenuAction;

fn actions(session: &PickerSession) -> Vec<MenuAction> {
    session
        .menu_items()
        .iter()
        .map(|item| item.action)
        .collect()
}

#[test]
fn the_menu_on_entries_offers_path_rename_and_trash() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: true,
        directory: false,
    });
    seeded_listing(
        &mut session,
        &[("a.txt", FileKind::File), ("b.txt", FileKind::File)],
    );
    // 按菜单键弹出的对着选中的。
    session.update(session.entry_click(1, false, false));
    assert_eq!(session.selection(), &[1]);
    assert_eq!(
        actions(&session),
        [
            MenuAction::CopyPaths,
            MenuAction::Rename,
            MenuAction::MoveToTrash
        ]
    );
    let effect = session.update(SessionMessage::MenuActionChosen(MenuAction::CopyPaths));
    assert!(matches!(
        &effect,
        SessionEffect::CopyText(text) if *text == session.row_path(1).display().to_string()
    ));

    // 两个都选着：对着两个，不能改名。
    session.update(SessionMessage::SelectAllPressed);
    assert_eq!(
        actions(&session),
        [MenuAction::CopyPaths, MenuAction::MoveToTrash]
    );
    let effect = session.update(SessionMessage::MenuActionChosen(MenuAction::MoveToTrash));
    assert!(matches!(
        &effect,
        SessionEffect::TrashEntries(paths) if paths.len() == 2
    ));
}

/// 列表要等重读才知道它没了、换了名字，这之间按回车不能把老的路径交给别的程序。
#[test]
fn what_was_just_trashed_or_renamed_is_not_handed_over() {
    let kind = PickerKind::OpenFile {
        multiple: false,
        directory: false,
    };
    let files = [("a.txt", FileKind::File), ("b.txt", FileKind::File)];

    let (mut trashing, _receiver) = session(kind.clone());
    seeded_listing(&mut trashing, &files);
    trashing.update(trashing.entry_click(1, false, false));
    assert!(trashing.can_confirm());
    trashing.update(SessionMessage::MenuActionChosen(MenuAction::MoveToTrash));
    assert!(!trashing.can_confirm());
    assert!(trashing.cursor_entry().is_none(), "回车打开光标在的那个");

    let (mut renaming, _receiver) = session(kind);
    seeded_listing(&mut renaming, &files);
    renaming.update(renaming.entry_click(1, false, false));
    renaming.update(SessionMessage::MenuActionChosen(MenuAction::Rename));
    renaming.update(SessionMessage::RenameNameChanged("c.txt".to_owned()));
    renaming.update(SessionMessage::RenameSubmitted);
    let renamed = renaming.row_path(1).with_file_name("c.txt");
    renaming.update(SessionMessage::EntryRenamed {
        result: Ok(renamed),
    });
    assert!(!renaming.can_confirm());
    assert!(renaming.cursor_entry().is_none());
}

#[test]
fn with_nothing_chosen_the_menu_toggles_hidden_files_and_copies_the_folder_path() {
    let (mut session, _receiver) = session(PickerKind::SaveFile { default_name: None });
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
    session.update(SessionMessage::MenuActionChosen(MenuAction::ToggleHidden));
    assert_eq!(session.shows_hidden(), !shown);

    let folder = session.current_directory().unwrap().display().to_string();
    let effect = session.update(SessionMessage::MenuActionChosen(MenuAction::CopyPaths));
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
    session.update(session.entry_click(0, false, false));
    let effect = session.update(SessionMessage::MenuActionChosen(MenuAction::Rename));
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
    session.update(session.entry_click(0, false, false));
    assert_eq!(actions(&session), [MenuAction::CopyPaths]);
}

/// 右键不是点：选中的、光标都不动，菜单对着按到的那一个（选不了的也行），点了菜单里的一项也不换选中的。
#[test]
fn a_right_click_leaves_the_choice_alone_and_the_menu_is_for_what_was_pressed() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: true,
        directory: false,
    });
    seeded_listing(
        &mut session,
        &[
            ("docs", FileKind::Directory),
            ("a.txt", FileKind::File),
            ("b.txt", FileKind::File),
        ],
    );
    let (folder, chosen) = (session.row_path(0), session.row_path(1));
    session.update(session.entry_click(1, false, false));

    session.update(SessionMessage::MenuTargeted {
        lane: None,
        targets: Selection::only(0),
    });
    assert_eq!(
        actions(&session),
        [
            MenuAction::CopyPaths,
            MenuAction::Rename,
            MenuAction::MoveToTrash
        ]
    );
    assert_eq!(session.unselected_menu_target(None), Some(0));
    let effect = session.update(SessionMessage::MenuActionChosen(MenuAction::CopyPaths));
    assert!(matches!(
        &effect,
        SessionEffect::CopyText(text) if *text == folder.display().to_string()
    ));
    session.update(SessionMessage::MenuClosed);
    assert_eq!(session.unselected_menu_target(None), None);
    assert_eq!(session.selected_paths(), std::slice::from_ref(&chosen));
    assert_eq!(session.cursor_path(), Some(chosen.as_path()));

    // 按在选中的一个上：不另围圈。
    session.update(SessionMessage::MenuTargeted {
        lane: None,
        targets: Selection::only(1),
    });
    assert_eq!(session.unselected_menu_target(None), None);

    // 按在空白处：是文件夹本身的菜单，选着东西也一样。
    session.update(SessionMessage::MenuTargeted {
        lane: None,
        targets: Selection::default(),
    });
    assert_eq!(
        actions(&session),
        [
            MenuAction::ToggleHidden,
            MenuAction::Refresh,
            MenuAction::CopyPaths
        ],
        "选文件的窗口没有新建文件夹"
    );
    assert_eq!(session.selected_paths(), [chosen]);
}
