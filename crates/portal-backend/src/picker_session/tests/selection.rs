//! 按路径记的选中：行怎么变，选中的都还是用户点的那个；键盘扩选、选文件夹、双击确认。

use super::{seeded_listing, session};
use crate::dbus_file_chooser::PickerResolution;
use crate::picker_request::PickerKind;
use crate::picker_session::scan::{DirectoryScanOutcome, DirectoryScanResult};
use crate::picker_session::{PickerLocation, SelectionGesture, SessionMessage};
use file_core::entry::{DirectoryEntry, EntryMetadata, FileKind};
use std::path::Path;

fn shift_down(delta: isize) -> SessionMessage {
    SessionMessage::ListCursorMoved {
        delta,
        gesture: SelectionGesture::Extend,
    }
}

fn scan_into(session: &mut crate::picker_session::PickerSession, directory: &Path, names: &[&str]) {
    let entries = names
        .iter()
        .map(|name| {
            DirectoryEntry::new(
                directory.join(name),
                FileKind::File,
                EntryMetadata::default(),
                false,
            )
        })
        .collect();
    session.update(SessionMessage::ScanReady(Box::new(DirectoryScanResult {
        location: PickerLocation::Directory(directory.to_path_buf()),
        outcome: Ok(DirectoryScanOutcome {
            entries,
            ..Default::default()
        }),
    })));
}

#[test]
fn selection_stays_on_the_clicked_file_while_a_folder_above_expands_and_collapses() {
    let (mut session, mut receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    seeded_listing(
        &mut session,
        &[
            ("dir", FileKind::Directory),
            ("a.txt", FileKind::File),
            ("b.txt", FileKind::File),
        ],
    );
    let target = session.row_path(2);
    session.update(session.entry_click(2, false, false));

    // 展开上面的文件夹，子级扫描回来：行往下挪了三行，选中的还是 b.txt。
    let directory = session.row_path(0);
    session.update(session.expand_toggle(0));
    scan_into(&mut session, &directory, &["x", "y", "z"]);
    assert_eq!(session.rows().len(), 6);
    assert_eq!(session.selected_paths(), vec![target.clone()]);

    // 收起（动画播完才真正移除子行）。
    session.update(session.expand_toggle(0));
    while session.is_animating() {
        session.advance_frame();
    }
    assert_eq!(session.rows().len(), 3);
    session.update(SessionMessage::ConfirmPressed);
    let PickerResolution::Confirmed(payload) = receiver.try_recv().unwrap() else {
        panic!("应确认");
    };
    assert_eq!(payload.paths, vec![target]);
}

#[test]
fn selected_children_of_a_collapsed_folder_are_no_longer_selected() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: true,
        directory: false,
    });
    seeded_listing(&mut session, &[("dir", FileKind::Directory)]);
    let directory = session.row_path(0);
    session.update(session.expand_toggle(0));
    scan_into(&mut session, &directory, &["inner.txt"]);
    session.update(session.entry_click(1, false, false));
    assert_eq!(session.selected_paths(), vec![directory.join("inner.txt")]);
    session.update(session.expand_toggle(0));
    while session.is_animating() {
        session.advance_frame();
    }
    assert!(session.selected_paths().is_empty());
    assert!(!session.can_confirm());
    // 再展开：子级回来，但不会带着之前的选中回来。
    session.update(session.expand_toggle(0));
    scan_into(&mut session, &directory, &["inner.txt"]);
    assert!(session.selected_paths().is_empty());
}

#[test]
fn shift_arrows_extend_and_shrink_from_the_anchor() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: true,
        directory: false,
    });
    seeded_listing(
        &mut session,
        &[
            ("a", FileKind::File),
            ("b", FileKind::File),
            ("c", FileKind::File),
            ("d", FileKind::File),
            ("e", FileKind::File),
        ],
    );
    session.update(session.entry_click(0, false, false));
    for _ in 0..3 {
        session.update(shift_down(1));
    }
    assert_eq!(session.selection(), vec![0, 1, 2, 3]);
    session.update(shift_down(-1));
    assert_eq!(session.selection(), vec![0, 1, 2]);
    session.update(SessionMessage::ListCursorMoved {
        delta: 1,
        gesture: SelectionGesture::Replace,
    });
    assert_eq!(session.selection(), vec![3]);
    // Shift+End 从锚点（3）扩到最后。
    session.update(SessionMessage::ListCursorJumped {
        to_end: true,
        gesture: SelectionGesture::Extend,
    });
    assert_eq!(session.selection(), vec![3, 4]);
}

#[test]
fn shift_range_skips_entries_that_cannot_be_chosen() {
    // 行：adir、adir/x.txt、bdir、c.txt——从 x.txt 扩到 c.txt，中间的 bdir 不能选，跳过。
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: true,
        directory: false,
    });
    seeded_listing(
        &mut session,
        &[
            ("adir", FileKind::Directory),
            ("bdir", FileKind::Directory),
            ("c.txt", FileKind::File),
        ],
    );
    let adir = session.row_path(0);
    session.update(session.expand_toggle(0));
    scan_into(&mut session, &adir, &["x.txt"]);
    session.update(session.entry_click(1, false, false));
    session.update(session.entry_click(3, false, true));
    assert_eq!(session.selection(), vec![1, 3]);
}

#[test]
fn choosing_a_folder_with_nothing_selected_returns_the_current_folder() {
    let (mut session, mut receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: true,
    });
    seeded_listing(&mut session, &[("a.txt", FileKind::File)]);
    let current = session.current_directory().unwrap().to_path_buf();
    assert!(session.can_confirm());
    session.update(SessionMessage::ConfirmPressed);
    let PickerResolution::Confirmed(payload) = receiver.try_recv().unwrap() else {
        panic!("应确认");
    };
    assert_eq!(payload.paths, vec![current]);
}

#[test]
fn the_trash_is_not_a_folder_to_choose() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: true,
    });
    session.update(SessionMessage::SidebarTrashPressed);
    assert!(!session.can_confirm());
}

#[test]
fn double_clicking_a_file_in_a_multiple_picker_confirms_the_selection() {
    let (mut session, mut receiver) = session(PickerKind::OpenFile {
        multiple: true,
        directory: false,
    });
    seeded_listing(
        &mut session,
        &[("a.txt", FileKind::File), ("b.txt", FileKind::File)],
    );
    session.update(session.entry_click(0, false, false));
    session.update(session.entry_click(1, true, false));
    session.update(session.entry_double_click(1));
    let PickerResolution::Confirmed(payload) = receiver.try_recv().unwrap() else {
        panic!("双击应确认");
    };
    assert_eq!(
        payload.paths,
        vec![session.row_path(0), session.row_path(1)]
    );
}

#[test]
fn files_are_dimmed_only_when_choosing_folders() {
    let (mut folder_picker, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: true,
    });
    seeded_listing(
        &mut folder_picker,
        &[("dir", FileKind::Directory), ("a.txt", FileKind::File)],
    );
    let rows = folder_picker.rows();
    assert!(!folder_picker.entry_dimmed(&rows[0].entry));
    assert!(folder_picker.entry_dimmed(&rows[1].entry));

    let (mut file_picker, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    seeded_listing(
        &mut file_picker,
        &[("dir", FileKind::Directory), ("a.txt", FileKind::File)],
    );
    let rows = file_picker.rows();
    assert!(!file_picker.entry_dimmed(&rows[0].entry));
    assert!(!file_picker.entry_dimmed(&rows[1].entry));
}

/// 链接按指向的东西用：指向文件夹的双击进去（进链接自己的路径）、选文件夹时能选、选文件时不能当答案；
/// 指向文件的选文件时能选；坏链接都不能选。
#[test]
fn links_are_entered_and_picked_as_what_they_point_to() {
    let link = |session: &crate::picker_session::PickerSession, name: &str, target| {
        DirectoryEntry::new(
            session.current_directory().unwrap().join(name),
            FileKind::Symlink,
            EntryMetadata {
                link_target: Some(target),
                ..EntryMetadata::default()
            },
            false,
        )
    };
    for directory in [false, true] {
        let (mut session, _receiver) = session(PickerKind::OpenFile {
            multiple: false,
            directory,
        });
        let entries = vec![
            link(&session, "linked", file_core::LinkTarget::Directory),
            link(&session, "photo.png", file_core::LinkTarget::File),
            link(&session, "broken", file_core::LinkTarget::Missing),
        ];
        let location = session.location().clone();
        session.update(SessionMessage::ScanReady(Box::new(DirectoryScanResult {
            location,
            outcome: Ok(DirectoryScanOutcome {
                entries: entries.clone(),
                ..Default::default()
            }),
        })));

        let selectable = entries
            .iter()
            .map(|entry| session.entry_selectable(entry))
            .collect::<Vec<_>>();
        assert_eq!(
            selectable,
            [directory, !directory, false],
            "directory: {directory}"
        );

        let row = session
            .rows()
            .iter()
            .position(|row| row.entry.path() == entries[0].path())
            .unwrap();
        let effect = session.update(session.entry_double_click(row));
        assert!(
            matches!(&effect, crate::picker_session::SessionEffect::NavigateLocation(PickerLocation::Directory(target)) if target == entries[0].path()),
            "directory: {directory}"
        );
    }
}

/// 列表自己认完交来的选中：只能选一个时只留刚点的那一项，文件夹在只选文件时不算选中，保存窗点了文件拿它的名字。
#[test]
fn a_selection_chosen_by_the_list_keeps_only_what_this_picker_can_select() {
    let names = [
        ("dir", FileKind::Directory),
        ("a.txt", FileKind::File),
        ("b.txt", FileKind::File),
    ];
    let (mut many, _receiver) = session(PickerKind::OpenFile {
        multiple: true,
        directory: false,
    });
    seeded_listing(&mut many, &names);
    let paths: Vec<_> = (0..3).map(|row| many.row_path(row)).collect();
    many.update(SessionMessage::EntriesChosen {
        paths: paths.clone(),
        cursor: Some(paths[2].clone()),
    });
    assert_eq!(many.selection(), &[1, 2]);

    let (mut one, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    seeded_listing(&mut one, &names);
    let paths: Vec<_> = (0..3).map(|row| one.row_path(row)).collect();
    one.update(SessionMessage::EntriesChosen {
        paths: paths.clone(),
        cursor: Some(paths[1].clone()),
    });
    assert_eq!(one.selection(), &[1]);

    let (mut save, _receiver) = session(PickerKind::SaveFile {
        default_name: Some("new.txt".into()),
    });
    seeded_listing(&mut save, &names);
    let paths: Vec<_> = (0..3).map(|row| save.row_path(row)).collect();
    save.update(SessionMessage::EntriesChosen {
        paths: vec![paths[2].clone()],
        cursor: Some(paths[2].clone()),
    });
    assert_eq!(save.name_input(), "b.txt");
}
