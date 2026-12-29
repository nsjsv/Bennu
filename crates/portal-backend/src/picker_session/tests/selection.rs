//! 选中：行怎么变，选中的都还是用户点的那个；键盘扩选、选文件夹、双击确认。

use super::{seeded_listing, session};
use crate::dbus_file_chooser::PickerResolution;
use crate::picker_request::PickerKind;
use crate::picker_session::scan::{DirectoryScanOutcome, DirectoryScanResult};
use crate::picker_session::{PickerLocation, SelectionGesture, SessionMessage};
use file_core::entry::{DirectoryEntry, EntryMetadata, FileKind};
use std::path::Path;
use tondo_ui::Selection;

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

/// 地址可以打错：去的地方不存在时，不管读没读完，都不能当成选好了交出去。
#[test]
fn a_folder_that_is_not_there_is_not_the_chosen_one() {
    let (mut session, mut receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: true,
    });
    session.update(SessionMessage::AddressEditingStarted);
    session.update(SessionMessage::AddressEditChanged("/没有这个".to_owned()));
    session.update(SessionMessage::AddressEditingSubmitted);
    session.update(SessionMessage::ConfirmPressed);
    assert!(receiver.try_recv().is_err(), "还没读出来");

    let missing = PickerLocation::Directory("/没有这个".into());
    session.apply_scan(DirectoryScanResult {
        location: missing,
        outcome: Err("没有".to_owned()),
    });
    assert!(!session.can_confirm());
    session.update(SessionMessage::ConfirmPressed);
    assert!(receiver.try_recv().is_err());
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
    let all_up_to = |last| Selection::default().all(3).focused_on(last);
    many.update(SessionMessage::EntriesChosen(all_up_to(2)));
    assert_eq!(many.selection(), &[1, 2]);

    let (mut one, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    seeded_listing(&mut one, &names);
    one.update(SessionMessage::EntriesChosen(all_up_to(1)));
    assert_eq!(one.selection(), &[1]);

    let (mut save, _receiver) = session(PickerKind::SaveFile {
        default_name: Some("new.txt".into()),
    });
    seeded_listing(&mut save, &names);
    save.update(SessionMessage::EntriesChosen(Selection::only(2)));
    assert_eq!(save.name_input(), "b.txt");
}

/// 行随便怎么变（重读时多了少了、排序、展开、显示隐藏文件、换视图），选中的还是用户选的那几个：没了的去掉，不会漂到别的条目上。
#[test]
fn whatever_happens_to_the_rows_the_same_files_stay_chosen() {
    use crate::picker_session::{ListColumn, PickerSession, PickerViewMode};
    let mut seed = 20261228_u64;
    let mut below = move |limit: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % limit as u64) as usize
    };
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: true,
        directory: false,
    });
    let root = session.current_directory().unwrap().to_path_buf();
    let listed = |directory: &Path, skipped: usize| DirectoryScanResult {
        location: PickerLocation::Directory(directory.to_path_buf()),
        outcome: Ok(DirectoryScanOutcome {
            entries: (0..24)
                .filter(|index| !(index * 7 + skipped).is_multiple_of(5))
                .map(|index| {
                    let (kind, name) = match index % 6 {
                        0 => (FileKind::Directory, format!("folder {index}")),
                        1 => (FileKind::File, format!(".hidden {index}")),
                        _ => (FileKind::File, format!("file {}", index * 31 % 24)),
                    };
                    let hidden = name.starts_with('.');
                    DirectoryEntry::new(
                        directory.join(name),
                        kind,
                        EntryMetadata::default(),
                        hidden,
                    )
                })
                .collect(),
            ..Default::default()
        }),
    };
    let cursor = |session: &PickerSession| session.cursor_path().map(Path::to_path_buf);
    session.update(SessionMessage::ScanReady(Box::new(listed(&root, 0))));
    let mut kept = 0;
    for step in 0..4000 {
        let count = session.rows().len();
        if below(3) == 0 && count > 0 {
            let (from, to) = (below(count), below(count));
            let span = from.min(to)..from.max(to) + 1;
            let chosen = Selection::new(vec![span], Some(from), Some(to));
            session.update(SessionMessage::EntriesChosen(chosen));
        }
        let (before, cursor_before) = (session.selected_paths(), cursor(&session));
        let folder = root.join(format!("folder {}", below(4) * 6));
        session.update(match below(6) {
            0 => SessionMessage::ScanReady(Box::new(listed(&root, below(5)))),
            1 => SessionMessage::ScanReady(Box::new(listed(&folder, below(5)))),
            2 => SessionMessage::SortColumnClicked {
                column: ListColumn::Name,
            },
            3 => SessionMessage::HiddenFilesToggled,
            4 => SessionMessage::EntryExpandToggled { path: folder },
            _ => SessionMessage::ViewModeSelected {
                mode: [PickerViewMode::List, PickerViewMode::Icons][below(2)],
            },
        });
        let shown: Vec<_> = session.rows().iter().map(|row| row.entry.path()).collect();
        let after = session.selected_paths();
        let expected: Vec<_> = shown
            .iter()
            .filter(|path| before.iter().any(|chosen| chosen == *path))
            .collect();
        assert_eq!(
            after.iter().map(|path| path.as_path()).collect::<Vec<_>>(),
            expected.into_iter().copied().collect::<Vec<_>>(),
            "第 {step} 步"
        );
        kept += after.len();
        if let Some(was) = cursor_before.filter(|was| shown.contains(&was.as_path())) {
            assert_eq!(cursor(&session), Some(was), "第 {step} 步");
        }
    }
    assert!(kept > 4000, "多半时候都选着东西：{kept}");
}
