//! 列表键盘导航的会话级测试：三模式移动语义、type-ahead、光标重验证、
//! 翻页步长与滚动跟随。共享构造器见 tests/mod.rs。

use super::{seeded_listing, session};
use crate::picker_request::PickerKind;

use crate::picker_session::scan::DirectoryScanOutcome;

use crate::picker_session::PickerSession;
use crate::picker_session::PickerViewMode;
use crate::picker_session::SelectionGesture;
use crate::picker_session::{DirectoryScanResult, SessionMessage};
use file_core::entry::FileKind;

fn files(session: &mut PickerSession, count: usize) {
    let names: Vec<String> = (0..count).map(|index| format!("f{index:03}.txt")).collect();
    let refs: Vec<(&str, FileKind)> = names
        .iter()
        .map(|name| (name.as_str(), FileKind::File))
        .collect();
    seeded_listing(session, &refs);
}

#[test]
fn cursor_moves_follow_click_selection_rules_in_single_file_mode() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    seeded_listing(
        &mut session,
        &[
            ("alpha.txt", FileKind::File),
            ("docs", FileKind::Directory),
            ("beta.txt", FileKind::File),
        ],
    );

    // 文件夹排在前面：docs、alpha.txt、beta.txt。首次 ↓ 落在第 0 行（目录，文件模式不可选，
    // 只落光标）。
    session.update(SessionMessage::ListCursorMoved {
        delta: 1,
        gesture: SelectionGesture::Replace,
    });
    assert_eq!(session.list_cursor(), Some(0));
    assert!(session.selection().is_empty());

    // ↓ 到文件行：按单击规则选中。
    session.update(SessionMessage::ListCursorMoved {
        delta: 1,
        gesture: SelectionGesture::Replace,
    });
    assert_eq!(session.list_cursor(), Some(1));
    assert_eq!(session.selection(), &[1]);

    session.update(SessionMessage::ListCursorMoved {
        delta: 1,
        gesture: SelectionGesture::Replace,
    });
    assert_eq!(session.list_cursor(), Some(2));
    assert_eq!(session.selection(), &[2]);

    // 顶部/底部饱和，不越界。
    session.update(SessionMessage::ListCursorMoved {
        delta: -9,
        gesture: SelectionGesture::Replace,
    });
    assert_eq!(session.list_cursor(), Some(0));
    session.update(SessionMessage::ListCursorMoved {
        delta: 9,
        gesture: SelectionGesture::Replace,
    });
    assert_eq!(session.list_cursor(), Some(2));
}

#[test]
fn click_records_cursor_and_arrow_moves_from_last_click() {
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
        ],
    );
    session.update(session.entry_click(0, true, false));
    session.update(session.entry_click(2, true, false));
    assert_eq!(session.selection(), &[0, 2]);
    // 点击即落光标：最后点击行=键盘导航起点。
    assert_eq!(session.list_cursor(), Some(2));

    session.update(SessionMessage::ListCursorMoved {
        delta: 1,
        gesture: SelectionGesture::Replace,
    });
    assert_eq!(session.list_cursor(), Some(3));
    // 多选模式下光标移动重置选中集为光标行（shift
    // 范围扩展不在本任务范围）。
    assert_eq!(session.selection(), &[3]);
    session.update(SessionMessage::ListCursorMoved {
        delta: -1,
        gesture: SelectionGesture::Replace,
    });
    assert_eq!(session.list_cursor(), Some(2));
    assert_eq!(session.selection(), &[2]);
}

#[test]
fn cursor_movement_respects_directory_mode_gating() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: true,
    });
    seeded_listing(
        &mut session,
        &[("a.txt", FileKind::File), ("dir", FileKind::Directory)],
    );

    // 选目录模式（dir 排在前面）：目录行进入选中集；文件行光标可落但不进选中集。
    session.update(SessionMessage::ListCursorMoved {
        delta: 1,
        gesture: SelectionGesture::Replace,
    });
    assert_eq!(session.list_cursor(), Some(0));
    assert_eq!(session.selection(), &[0]);
    session.update(SessionMessage::ListCursorMoved {
        delta: 1,
        gesture: SelectionGesture::Replace,
    });
    assert_eq!(session.list_cursor(), Some(1));
    assert!(session.selection().is_empty());
}

#[test]
fn cursor_row_stays_highlighted_when_not_selectable() {
    // 文件模式下的目录行：点击与方向键都不落选中集，但高亮必须跟随
    // 光标（否则纯目录页里点击/方向键全部隐身）。
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    seeded_listing(
        &mut session,
        &[("dir", FileKind::Directory), ("a.txt", FileKind::File)],
    );

    session.update(session.entry_click(0, false, false));
    assert!(session.selection().is_empty());
    assert!(session.row_highlighted(0));

    session.update(SessionMessage::ListCursorMoved {
        delta: 1,
        gesture: SelectionGesture::Replace,
    });
    assert_eq!(session.selection(), &[1]);
    // 光标移走后高亮跟随：第 0 行既非选中也非光标，熄灭。
    assert!(!session.row_highlighted(0));
    assert!(session.row_highlighted(1));

    // 反向：从文件移回文件夹，旧文件的选中集必须熄灭（否则双高亮）。
    session.update(SessionMessage::ListCursorMoved {
        delta: -1,
        gesture: SelectionGesture::Replace,
    });
    assert!(session.selection().is_empty());
    assert!(session.row_highlighted(0));
    assert!(!session.row_highlighted(1));
}

#[test]
fn save_file_cursor_movement_syncs_name_input_for_files_only() {
    let (mut session, _receiver) = session(PickerKind::SaveFile { default_name: None });
    seeded_listing(
        &mut session,
        &[("模板.txt", FileKind::File), ("dir", FileKind::Directory)],
    );

    // dir 排在前面：目录行不改名（与点击语义一致）。
    session.update(SessionMessage::ListCursorMoved {
        delta: 1,
        gesture: SelectionGesture::Replace,
    });
    assert_eq!(session.list_cursor(), Some(0));
    assert_eq!(session.name_input(), "");
    // 光标落文件行 = 点击文件行：文件名同步进输入框。
    session.update(SessionMessage::ListCursorMoved {
        delta: 1,
        gesture: SelectionGesture::Replace,
    });
    assert_eq!(session.list_cursor(), Some(1));
    assert_eq!(session.name_input(), "模板.txt");
}

#[test]
fn home_and_end_jump_cursor_to_list_bounds() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    seeded_listing(
        &mut session,
        &[
            ("a", FileKind::File),
            ("b", FileKind::File),
            ("c", FileKind::File),
        ],
    );

    session.update(SessionMessage::ListCursorJumped {
        to_end: true,
        gesture: SelectionGesture::Replace,
    });
    assert_eq!(session.list_cursor(), Some(2));
    assert_eq!(session.selection(), &[2]);
    session.update(SessionMessage::ListCursorJumped {
        to_end: false,
        gesture: SelectionGesture::Replace,
    });
    assert_eq!(session.list_cursor(), Some(0));
    assert_eq!(session.selection(), &[0]);
}

#[test]
fn cursor_revalidates_after_row_set_shrinks() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    files(&mut session, 5);
    session.update(SessionMessage::ListCursorJumped {
        to_end: true,
        gesture: SelectionGesture::Replace,
    });
    assert_eq!(session.list_cursor(), Some(4));

    // 扫描回填只剩 2 行：光标回退到最近合法行。
    session.apply_scan(DirectoryScanResult {
        location: session.location().clone(),
        outcome: Ok(DirectoryScanOutcome {
            entries: vec![
                file_core::entry::DirectoryEntry::new(
                    session.current_directory().unwrap().join("only.txt"),
                    FileKind::File,
                    file_core::entry::EntryMetadata::default(),
                    false,
                ),
                file_core::entry::DirectoryEntry::new(
                    session.current_directory().unwrap().join("second.txt"),
                    FileKind::File,
                    file_core::entry::EntryMetadata::default(),
                    false,
                ),
            ],
            ..Default::default()
        }),
    });
    assert_eq!(session.rows().len(), 2);
    assert_eq!(session.list_cursor(), Some(1));
}

/// 选着的被别的程序删了、改了名字：光标留在原位置、指着下一个，按回车不能把它交出去，用户没选过它。
#[test]
fn enter_never_hands_over_a_file_the_user_did_not_choose() {
    for view in [PickerViewMode::List, PickerViewMode::Columns] {
        let (mut session, mut receiver) = session(PickerKind::OpenFile {
            multiple: true,
            directory: false,
        });
        files(&mut session, 3);
        session.update(SessionMessage::ViewModeSelected { mode: view });
        session.update(session.entry_click(1, false, false));
        let left = [0, 2].map(|row| session.scope().entry(row).clone());
        session.apply_scan(DirectoryScanResult {
            location: session.location().clone(),
            outcome: Ok(DirectoryScanOutcome {
                entries: left.to_vec(),
                ..Default::default()
            }),
        });
        assert_eq!(session.list_cursor(), Some(1), "光标还在那个位置");
        assert!(!session.can_confirm());

        let path = session.scope().entry(1).path().to_path_buf();
        session.update(match view {
            PickerViewMode::Columns => SessionMessage::ColumnEntryDoubleClicked { lane: 0, path },
            PickerViewMode::List | PickerViewMode::Icons => {
                SessionMessage::EntryDoubleClicked { path }
            }
        });

        assert!(receiver.try_recv().is_err(), "{view:?}");
    }
}

#[test]
fn navigation_resets_cursor_and_type_ahead() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    seeded_listing(
        &mut session,
        &[("sub", FileKind::Directory), ("a.txt", FileKind::File)],
    );
    session.update(SessionMessage::ListCursorJumped {
        to_end: true,
        gesture: SelectionGesture::Replace,
    });
    session.update(SessionMessage::TypeAheadChar { ch: 's' });
    assert!(session.type_ahead_is_active());

    // 进入目录：光标与缓冲随目录作废。
    session.update(session.entry_double_click(0));
    assert_eq!(session.list_cursor(), None);
    assert!(!session.type_ahead_is_active());
}

#[test]
fn type_ahead_accumulates_narrows_and_keeps_buffer_without_match() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    seeded_listing(
        &mut session,
        &[
            ("apple.txt", FileKind::File),
            ("apricot.txt", FileKind::File),
            ("banana.txt", FileKind::File),
        ],
    );

    session.update(SessionMessage::TypeAheadChar { ch: 'a' });
    assert_eq!(session.list_cursor(), Some(0));
    // 累积收窄："ap" 仍命中 apple，"apr" 跳到 apricot。
    session.update(SessionMessage::TypeAheadChar { ch: 'p' });
    assert_eq!(session.list_cursor(), Some(0));
    session.update(SessionMessage::TypeAheadChar { ch: 'r' });
    assert_eq!(session.list_cursor(), Some(1));
    assert_eq!(session.selection(), &[1]);

    // 无匹配：保持原位且不清缓冲（大小写不敏感由匹配层小写化保证）。
    session.update(SessionMessage::TypeAheadChar { ch: 'Z' });
    assert_eq!(session.list_cursor(), Some(1));
    assert!(session.type_ahead_is_active());

    // Esc 清缓冲（TypeAheadReset）后缓冲失效。
    session.update(SessionMessage::TypeAheadReset);
    assert!(!session.type_ahead_is_active());
}

#[test]
fn list_keys_clear_type_ahead_buffer() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    seeded_listing(
        &mut session,
        &[("a", FileKind::File), ("b", FileKind::File)],
    );
    session.update(SessionMessage::TypeAheadChar { ch: 'b' });
    assert!(session.type_ahead_is_active());

    // ↑↓Home/End/Page 等列表键打断 type-ahead：缓冲清空。
    session.update(SessionMessage::ListCursorMoved {
        delta: -1,
        gesture: SelectionGesture::Replace,
    });
    assert!(!session.type_ahead_is_active());
    session.update(SessionMessage::TypeAheadChar { ch: 'b' });
    session.update(SessionMessage::ListCursorJumped {
        to_end: true,
        gesture: SelectionGesture::Replace,
    });
    assert!(!session.type_ahead_is_active());
    session.update(SessionMessage::TypeAheadChar { ch: 'b' });
    session.update(SessionMessage::ListPageMoved {
        pages: -1,
        gesture: SelectionGesture::Replace,
    });
    assert!(!session.type_ahead_is_active());
}

#[test]
fn enter_and_arrow_targets_depend_on_cursor_row_kind() {
    // 文件模式：光标在目录行 → Enter 激活（进入目录）、←/→ 折叠开关。
    let (mut file_session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    seeded_listing(
        &mut file_session,
        &[("a.txt", FileKind::File), ("dir", FileKind::Directory)],
    );
    // dir 排在前面：首次 ↓ 落在它上面。
    file_session.update(SessionMessage::ListCursorMoved {
        delta: 1,
        gesture: SelectionGesture::Replace,
    });
    assert!(matches!(
        file_session.keyboard_enter_activation(),
        Some(SessionMessage::EntryDoubleClicked { ref path }) if *path == file_session.row_path(0)
    ));
    assert_eq!(file_session.cursor_directory_row(), Some(0));
    // 文件行：Enter 走确认、←/→ 不劫持。
    file_session.update(SessionMessage::ListCursorMoved {
        delta: 1,
        gesture: SelectionGesture::Replace,
    });
    assert!(file_session.keyboard_enter_activation().is_none());
    assert_eq!(file_session.cursor_directory_row(), None);

    // 选目录模式：目录行的 Enter 也走确认（选中目录而非进入）。
    let (mut dir_session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: true,
    });
    seeded_listing(&mut dir_session, &[("dir", FileKind::Directory)]);
    dir_session.update(SessionMessage::ListCursorMoved {
        delta: 1,
        gesture: SelectionGesture::Replace,
    });
    assert!(dir_session.keyboard_enter_activation().is_none());
    assert_eq!(dir_session.cursor_directory_row(), Some(0));
}
