//! 列头排序与隐藏文件开关：重排、重显示都不改用户选中的东西。

use super::session;
use crate::picker_request::PickerKind;
use crate::picker_session::scan::{DirectoryScanOutcome, DirectoryScanResult};
use crate::picker_session::{ListColumn, PickerSession, SessionMessage};
use file_core::entry::{DirectoryEntry, EntryMetadata, FileKind};
use file_core::DirectoryMetadataAvailability;

fn entry(session: &PickerSession, name: &str, kind: FileKind, len: u64) -> DirectoryEntry {
    DirectoryEntry::new(
        session.current_directory().unwrap().join(name),
        kind,
        EntryMetadata {
            filesystem_availability: DirectoryMetadataAvailability::Complete,
            len,
            ..EntryMetadata::default()
        },
        name.starts_with('.'),
        false,
        false,
    )
}

fn names(session: &PickerSession) -> Vec<String> {
    session
        .rows()
        .iter()
        .map(|row| row.entry.name().to_string_lossy().into_owned())
        .collect()
}

fn seeded(session: &mut PickerSession) {
    let entries = vec![
        entry(session, "small.txt", FileKind::File, 1),
        entry(session, "big.txt", FileKind::File, 300),
        entry(session, "docs", FileKind::Directory, 0),
        entry(session, "mid.txt", FileKind::File, 20),
        entry(session, ".hidden", FileKind::File, 5),
    ];
    session.update(SessionMessage::ScanReady(Box::new(DirectoryScanResult {
        location: session.location().clone(),
        outcome: Ok(DirectoryScanOutcome {
            entries,
            ..Default::default()
        }),
    })));
}

#[test]
fn sorting_by_size_keeps_folders_first_and_the_selection() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    seeded(&mut session);
    assert_eq!(names(&session), ["docs", "big.txt", "mid.txt", "small.txt"]);
    session.update(session.entry_click(2, false, false));
    let picked = session.row_path(2);

    // 大小：升序，再点一次降序。
    session.update(SessionMessage::SortColumnClicked {
        column: ListColumn::Size,
    });
    assert_eq!(names(&session), ["docs", "small.txt", "mid.txt", "big.txt"]);
    session.update(SessionMessage::SortColumnClicked {
        column: ListColumn::Size,
    });
    assert_eq!(names(&session), ["docs", "big.txt", "mid.txt", "small.txt"]);
    assert_eq!(session.selected_paths(), vec![picked]);
}

#[test]
fn hidden_files_appear_and_disappear_with_ctrl_h_and_leave_the_selection() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: true,
        directory: false,
    });
    seeded(&mut session);
    assert!(!names(&session).contains(&".hidden".to_owned()));

    session.update(SessionMessage::HiddenFilesToggled);
    assert!(names(&session).contains(&".hidden".to_owned()));
    let hidden_row = names(&session)
        .iter()
        .position(|name| name == ".hidden")
        .unwrap();
    session.update(session.entry_click(hidden_row, false, false));
    assert_eq!(session.selected_paths().len(), 1);

    session.update(SessionMessage::HiddenFilesToggled);
    assert!(!names(&session).contains(&".hidden".to_owned()));
    assert!(session.selected_paths().is_empty());
}
