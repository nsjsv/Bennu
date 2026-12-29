//! 多栏视图（columns 子模块）单元测试：栏链截断/追加、扫描按路径
//! 回填、`target_directory`/`selected_paths` 焦点栏/最右栏取值、导航
//! 重置栏链、视图互切承接、键盘 ←↑↓→/Enter/type-ahead、Ctrl+A、
//! 预览目标与逐栏可见窗口。

use std::path::{Path, PathBuf};

use super::*;
use crate::dbus_file_chooser::PickerResolution;
use crate::picker_request::{PickerKind, PickerRequestSpec};
use crate::picker_session::context_menu::MenuAction;
use crate::picker_session::scan::{DirectoryScanOutcome, DirectoryScanResult};
use crate::picker_session::{PickerViewMode, SessionMessage};
use file_core::entry::EntryMetadata;
use tokio::sync::oneshot;
use tondo_ui::Settled;

/// OpenFile 文件多选（多栏最常用组合）；回收站/SaveFile 用例单独构造。
fn columns_session(kind: PickerKind) -> (PickerSession, oneshot::Receiver<PickerResolution>) {
    let (reply, receiver) = oneshot::channel();
    let base = tempfile::tempdir().unwrap();
    let mut session = PickerSession::new(
        &PickerRequestSpec {
            kind,
            accept_label: None,
            title: None,
            filters: Vec::new(),
            active_filter: None,
            start_folder: None,
            choices: Vec::new(),
        },
        "/req/columns".to_string(),
        base.keep(),
        crate::picker_session::DisplayChoices::viewing(crate::picker_session::PickerViewMode::List),
        reply,
    );
    // 消息管线进多栏：与真实切换路径同源。
    session.update(SessionMessage::ViewModeSelected {
        mode: PickerViewMode::Columns,
    });
    (session, receiver)
}

fn open_file_session(multiple: bool) -> (PickerSession, oneshot::Receiver<PickerResolution>) {
    columns_session(PickerKind::OpenFile {
        multiple,
        directory: false,
    })
}

/// 列表模式会话（视图互切用例用：不预先切到多栏）。
fn list_session(
    multiple: bool,
    directory: bool,
) -> (PickerSession, oneshot::Receiver<PickerResolution>) {
    let (reply, receiver) = oneshot::channel();
    let base = tempfile::tempdir().unwrap();
    let session = PickerSession::new(
        &PickerRequestSpec {
            kind: PickerKind::OpenFile {
                multiple,
                directory,
            },
            accept_label: None,
            title: None,
            filters: Vec::new(),
            active_filter: None,
            start_folder: None,
            choices: Vec::new(),
        },
        "/req/columns".to_string(),
        base.keep(),
        crate::picker_session::DisplayChoices::viewing(crate::picker_session::PickerViewMode::List),
        reply,
    );
    (session, receiver)
}

fn scan(session: &mut PickerSession, directory: &Path, names: &[(&str, FileKind)]) {
    let entries = names
        .iter()
        .map(|&(name, kind)| {
            DirectoryEntry::new(directory.join(name), kind, EntryMetadata::default(), false)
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

fn chain(session: &PickerSession) -> Vec<PathBuf> {
    session.columns_chain().to_vec()
}

/// 预置根目录：{adir, bdir}。子目录内容在点开栏后再扫描（未开
/// 栏前扫描会被会话丢弃——既非根也非展开目标）。
fn seeded_root(session: &mut PickerSession) -> (PathBuf, PathBuf, PathBuf) {
    let root = session.current_directory().unwrap().to_path_buf();
    let adir = root.join("adir");
    let bdir = root.join("bdir");
    let deep = adir.join("deep");
    scan(
        session,
        &root,
        &[("adir", FileKind::Directory), ("bdir", FileKind::Directory)],
    );
    (adir, bdir, deep)
}

/// 点开 adir 栏并回填其内容（deep 目录 + note.txt）。
fn open_adir_lane(session: &mut PickerSession) -> (PathBuf, PathBuf) {
    let root = session.current_directory().unwrap().to_path_buf();
    let adir = root.join("adir");
    let deep = adir.join("deep");
    scan(
        session,
        &root,
        &[("adir", FileKind::Directory), ("bdir", FileKind::Directory)],
    );
    session.click_in_column(0, 0, false, false);
    scan(
        session,
        &adir,
        &[("deep", FileKind::Directory), ("note.txt", FileKind::File)],
    );
    (adir, deep)
}

#[test]
fn clicking_directory_appends_and_truncates_right_side() {
    let (mut session, _rx) = open_file_session(true);
    let (adir, bdir, deep) = seeded_root(&mut session);
    let root = session.current_directory().unwrap().to_path_buf();

    // 点 adir → 栏链 [root, adir]，需要扫描。
    let effect = session.click_in_column(0, 0, false, false);
    assert!(matches!(effect, SessionEffect::ScanDirectory(path, _) if path == adir));
    assert_eq!(chain(&session), vec![root.clone(), adir.clone()]);
    scan(
        &mut session,
        &adir,
        &[("deep", FileKind::Directory), ("note.txt", FileKind::File)],
    );

    // 点 adir 里的 deep → [root, adir, deep]。
    session.click_in_column(1, 0, false, false);
    assert_eq!(
        chain(&session),
        vec![root.clone(), adir.clone(), deep.clone()]
    );

    // 点中间栏另一目录 bdir：右侧栏被替换 → [root, bdir]。
    session.click_in_column(0, 1, false, false);
    assert_eq!(chain(&session), vec![root.clone(), bdir.clone()]);

    // 点文件 → 截断右侧（无右侧），焦点留在文件所在栏。
    scan(&mut session, &bdir, &[("x.txt", FileKind::File)]);
    session.click_in_column(1, 0, false, false);
    assert_eq!(chain(&session), vec![root, bdir]);
    assert_eq!(session.columns_focused(), 1);
}

#[test]
fn scan_results_route_to_their_own_lane_by_path() {
    let (mut session, _rx) = open_file_session(false);
    let (adir, _deep) = open_adir_lane(&mut session);
    assert_eq!(session.lane_rows(1).len(), 2);
    assert_eq!(
        session.column_entry(1, 0).map(|e| e.path().to_path_buf()),
        Some(adir.join("deep"))
    );
    assert_eq!(
        session.column_entry(1, 1).map(|e| e.path().to_path_buf()),
        Some(adir.join("note.txt"))
    );
}

#[test]
fn target_directory_and_selected_paths_come_from_columns() {
    let (mut session, _rx) = open_file_session(false);
    let (adir, _deep) = open_adir_lane(&mut session);

    // 焦点进入点开的栏：目标目录 = 焦点栏目录。
    assert_eq!(session.target_directory(), Some(adir.as_path()));

    // 点文件：选中集落文件所在栏，确认集 = 该栏选中。
    session.click_in_column(1, 1, false, false);
    assert_eq!(session.selected_paths(), vec![adir.join("note.txt")]);
}

#[test]
fn confirmation_takes_rightmost_lane_with_selection() {
    // 选目录模式：多栏逐级点击目录时各栏都留下选中，确认取最右。
    let (mut session, mut receiver) = columns_session(PickerKind::OpenFile {
        multiple: false,
        directory: true,
    });
    let (adir, _bdir, deep) = seeded_root(&mut session);
    std::fs::create_dir_all(&deep).unwrap();
    // 点 adir（第 0 栏选中）→ 点 deep（第 1 栏选中，第 2 栏打开）。
    session.click_in_column(0, 0, false, false);
    scan(&mut session, &adir, &[("deep", FileKind::Directory)]);
    session.click_in_column(1, 0, false, false);
    session.update(SessionMessage::ConfirmPressed);
    let crate::dbus_file_chooser::PickerResolution::Confirmed(payload) =
        receiver.try_recv().unwrap()
    else {
        panic!("期望确认回信")
    };
    // 最右有选中项的那栏 = 第 1 栏（deep），不是第 0 栏的 adir。
    assert_eq!(payload.paths, vec![deep]);
}

#[test]
fn multi_selection_in_one_lane_confirms_as_a_set() {
    let (mut session, mut receiver) = open_file_session(true);
    let (adir, _bdir, _deep) = seeded_root(&mut session);
    session.click_in_column(0, 0, false, false);
    // 第 1 栏 Ctrl 多选两个文件。
    let second_file = adir.join("pic.png");
    scan(
        &mut session,
        &adir,
        &[
            ("deep", FileKind::Directory),
            ("note.txt", FileKind::File),
            ("pic.png", FileKind::File),
        ],
    );
    session.click_in_column(1, 1, false, false);
    session.click_in_column(1, 2, true, false);
    session.update(SessionMessage::ConfirmPressed);
    let crate::dbus_file_chooser::PickerResolution::Confirmed(payload) =
        receiver.try_recv().unwrap()
    else {
        panic!("期望确认回信")
    };
    let mut expected = vec![adir.join("note.txt"), second_file];
    expected.sort_unstable();
    let mut actual = payload.paths;
    actual.sort_unstable();
    assert_eq!(actual, expected);
}

#[test]
fn multi_selection_is_confined_within_one_lane() {
    let (mut session, _rx) = open_file_session(true);
    let root = session.current_directory().unwrap().to_path_buf();
    scan(
        &mut session,
        &root,
        &[
            ("a.txt", FileKind::File),
            ("b.txt", FileKind::File),
            ("sub", FileKind::Directory),
        ],
    );
    // 点 sub（文件夹排在前面，第 0 行，打开子栏）→ 点 c.txt（第 1 栏选中）→ 回第 0 栏点 a.txt。
    session.click_in_column(0, 0, false, false);
    scan(
        &mut session,
        &root.join("sub"),
        &[("c.txt", FileKind::File)],
    );
    session.click_in_column(1, 0, false, false);
    session.click_in_column(0, 1, false, false);
    // 点击第 0 栏文件截断了第 1 栏，选中集 = 第 0 栏的 a.txt。
    assert_eq!(session.selected_paths(), vec![root.join("a.txt")]);
}

#[test]
fn save_file_saves_into_focused_lane_directory() {
    let (mut session, mut receiver) = columns_session(PickerKind::SaveFile {
        default_name: Some("out.png".to_string()),
    });
    let root = session.current_directory().unwrap().to_path_buf();
    let adir = root.join("adir");
    std::fs::create_dir(&adir).unwrap();
    scan(&mut session, &root, &[("adir", FileKind::Directory)]);
    session.click_in_column(0, 0, false, false);
    // 焦点在第 1 栏（点击目录后进入）：保存路径 = 第 1 栏目录 + 名字。
    assert_eq!(session.columns_focused(), 1);
    session.update(SessionMessage::ConfirmPressed);
    let crate::dbus_file_chooser::PickerResolution::Confirmed(payload) =
        receiver.try_recv().unwrap()
    else {
        panic!("期望确认回信")
    };
    assert_eq!(payload.paths, vec![adir.join("out.png")]);
}

#[test]
fn navigation_resets_chain_to_single_lane() {
    let (mut session, _rx) = open_file_session(false);
    let (adir, bdir, _deep) = seeded_root(&mut session);
    let root = session.current_directory().unwrap().to_path_buf();
    session.click_in_column(0, 0, false, false);
    scan(&mut session, &adir, &[("deep", FileKind::Directory)]);
    session.click_in_column(1, 0, false, false);
    assert_eq!(chain(&session).len(), 3);

    // 面包屑导航（历史导航/侧边栏/地址栏同一 enter_directory 收口）。
    session.update(SessionMessage::BreadcrumbActivated {
        target: bdir.clone(),
    });
    assert_eq!(chain(&session), vec![bdir.clone()]);
    assert_eq!(session.columns_focused(), 0);
    // 上级导航同样重置。
    session.update(SessionMessage::NavigateUp);
    assert_eq!(chain(&session), vec![root]);
}

#[test]
fn view_switch_hands_over_selection_and_directory_both_ways() {
    let (mut session, _rx) = list_session(true, false);
    let root = session.current_directory().unwrap().to_path_buf();
    scan(
        &mut session,
        &root,
        &[
            ("a.txt", FileKind::File),
            ("b.txt", FileKind::File),
            ("sub", FileKind::Directory),
        ],
    );

    // 列表多选根级条目（sub 排在前面，两个文件是第 1、2 行）→ 进多栏：选中承接为第 0 栏选中。
    session.update(session.entry_click(1, false, false));
    session.update(session.entry_click(2, true, false));
    session.update(SessionMessage::ViewModeSelected {
        mode: PickerViewMode::Columns,
    });
    assert_eq!(session.selected_paths().len(), 2);

    // 多栏里点进 sub 选中 c.txt → 回列表：目录 = 焦点栏目录，选中承接。
    session.click_in_column(0, 0, false, false);
    scan(
        &mut session,
        &root.join("sub"),
        &[("c.txt", FileKind::File)],
    );
    session.click_in_column(1, 0, false, false);
    session.update(SessionMessage::ViewModeSelected {
        mode: PickerViewMode::List,
    });
    assert_eq!(session.current_directory().unwrap(), root.join("sub"));
    assert_eq!(
        session.selected_paths(),
        vec![root.join("sub").join("c.txt")]
    );
    // 行集合 = 焦点栏条目（子内容上移为根列表）。
    assert_eq!(session.rows().len(), 1);
}

#[test]
fn entering_columns_with_single_directory_selection_opens_child_lane() {
    // 选目录模式：列表里单选目录 → 进多栏追加其子栏。
    let (mut session, _rx) = list_session(false, true);
    let root = session.current_directory().unwrap().to_path_buf();
    scan(
        &mut session,
        &root,
        &[("sub", FileKind::Directory), ("f.txt", FileKind::File)],
    );
    session.update(session.entry_click(0, false, false));
    session.update(SessionMessage::ViewModeSelected {
        mode: PickerViewMode::Columns,
    });
    assert_eq!(chain(&session), vec![root.clone(), root.join("sub")]);
    // 焦点进了子栏，那里什么都没选：确认的是焦点栏，也就是被进入的 sub。
    assert!(session.selected_paths().is_empty());
    assert_eq!(session.target_directory(), Some(root.join("sub").as_path()));
    assert!(session.can_confirm());
}

#[test]
fn entering_columns_with_file_selection_keeps_single_lane() {
    // 文件模式：单选文件 → 进多栏不开子栏。
    let (mut session, _rx) = list_session(false, false);
    let root = session.current_directory().unwrap().to_path_buf();
    scan(
        &mut session,
        &root,
        &[("sub", FileKind::Directory), ("f.txt", FileKind::File)],
    );
    session.update(session.entry_click(1, false, false));
    session.update(SessionMessage::ViewModeSelected {
        mode: PickerViewMode::Columns,
    });
    assert_eq!(chain(&session), vec![root.clone()]);
    assert_eq!(session.selected_paths(), vec![root.join("f.txt")]);
}

#[test]
fn arrow_keys_move_within_lane_and_cross_lanes_without_crossing_bounds() {
    let (mut session, _rx) = open_file_session(false);
    let (adir, _bdir, _deep) = seeded_root(&mut session);
    let root = session.current_directory().unwrap().to_path_buf();

    // ↓：首次键盘移动落在第 0 行（adir，文件模式不可选，仅光标）；
    // 边界：继续 ↓ 不越界。
    session.update(SessionMessage::ListCursorMoved {
        delta: 1,
        gesture: SelectionGesture::Replace,
    });
    assert_eq!(session.columns_cursor(0), Some(0));
    session.update(SessionMessage::ListCursorMoved {
        delta: -5,
        gesture: SelectionGesture::Replace,
    });
    assert_eq!(session.columns_cursor(0), Some(0));

    // →：进入光标目录；新栏还在读，列出来后光标落到首项。
    session.update(SessionMessage::ColumnsForwardRequested);
    assert_eq!(chain(&session), vec![root.clone(), adir.clone()]);
    assert_eq!(session.columns_focused(), 1);
    assert_eq!(session.columns_cursor(1), None);
    scan(
        &mut session,
        &adir,
        &[("deep", FileKind::Directory), ("note.txt", FileKind::File)],
    );
    assert_eq!(session.columns_cursor(1), Some(0));

    // 第 1 栏 ↓ 后 ←：回到父栏光标落在打开本栏的 adir 上。
    session.update(SessionMessage::ListCursorMoved {
        delta: 1,
        gesture: SelectionGesture::Replace,
    });
    session.update(SessionMessage::ColumnsBackwardRequested);
    assert_eq!(session.columns_focused(), 0);
    assert_eq!(session.columns_cursor(0), Some(0));

    // 第 0 栏 ←：边界不越界。
    session.update(SessionMessage::ColumnsBackwardRequested);
    assert_eq!(session.columns_focused(), 0);
}

#[test]
fn enter_key_activates_directory_cursor_and_otherwise_confirms() {
    let (mut session, mut receiver) = open_file_session(false);
    let (adir, _deep) = open_adir_lane(&mut session);
    // 焦点栏光标在文件行 → Enter 确认该选中。
    session.update(SessionMessage::ListCursorMoved {
        delta: -1,
        gesture: SelectionGesture::Replace,
    });
    session.update(SessionMessage::ListCursorJumped {
        to_end: true,
        gesture: SelectionGesture::Replace,
    });
    session.update(SessionMessage::ConfirmPressed);
    match receiver.try_recv().unwrap() {
        crate::dbus_file_chooser::PickerResolution::Confirmed(payload) => {
            assert_eq!(payload.paths, vec![adir.join("note.txt")]);
        }
        _ => panic!("期望确认回信"),
    }
}

#[test]
fn type_ahead_matches_within_focused_lane() {
    let (mut session, _rx) = open_file_session(false);
    open_adir_lane(&mut session);
    // 焦点在第 1 栏：type-ahead 匹配本栏的 note（不匹配第 0 栏）。
    session.update(SessionMessage::TypeAheadChar { ch: 'n' });
    assert_eq!(session.columns_focused(), 1);
    assert_eq!(session.columns_cursor(1), Some(1));
    // 回父栏：type-ahead 重新在焦点栏匹配（adir 首字符）。
    session.update(SessionMessage::ColumnsBackwardRequested);
    session.update(SessionMessage::TypeAheadChar { ch: 'a' });
    assert_eq!(session.columns_focused(), 0);
    assert_eq!(session.columns_cursor(0), Some(0));
}

#[test]
fn select_all_covers_focused_lane_only() {
    let (mut session, _rx) = open_file_session(true);
    let (adir, _deep) = open_adir_lane(&mut session);
    // 焦点在第 1 栏（adir）：Ctrl+A 全选本栏可选文件（note.txt）。
    session.update(SessionMessage::SelectAllPressed);
    assert_eq!(session.selected_paths(), vec![adir.join("note.txt")]);
}

#[test]
fn preview_target_is_focused_lane_anchor_entry() {
    let (mut session, _rx) = open_file_session(false);
    let (adir, _deep) = open_adir_lane(&mut session);
    session.click_in_column(1, 1, false, false);
    assert_eq!(
        session
            .preview_target_entry()
            .map(|e| e.path().to_path_buf()),
        Some(adir.join("note.txt"))
    );
}

#[test]
fn columns_storage_value_round_trips() {
    assert_eq!(
        PickerViewMode::from_storage_value(Some("columns")),
        PickerViewMode::Columns
    );
    assert_eq!(PickerViewMode::Columns.storage_value(), "columns");
}

#[test]
fn emphasis_only_lives_in_focused_lane() {
    // 栏链上父层级行不亮强调色：高亮只归焦点栏，父层级的被点开
    // 目录行走 open_child 态（视觉层职责）。
    let (mut session, _rx) = open_file_session(false);
    let (adir, _bdir, _deep) = seeded_root(&mut session);

    session.click_in_column(0, 0, false, false);
    scan(&mut session, &adir, &[("deep", FileKind::Directory)]);

    // 点击把焦点推进到子栏（lane1）；cursor 留在 lane0 但 lane0 已非
    // 焦点栏：父层级不亮（open_child 灰态由视觉层画），新栏无选中
    // 无光标也不亮。绿只归焦点栏里的真选中。
    assert_eq!(session.columns.focused(), 1);
    assert!(!session.columns_row_highlighted(0, 0));
    assert!(!session.columns_row_highlighted(1, 0));
}

#[test]
fn lane_click_clears_other_lanes_selection() {
    // 跨栏点击重置：选中集只允许存在于一栏（design 决策）。
    let (mut session, _rx) = open_file_session(true);
    let (adir, _bdir, _deep) = seeded_root(&mut session);

    // lane0 点 adir 开子栏；回填后 lane1 选中 note.txt。
    session.click_in_column(0, 0, false, false);
    scan(
        &mut session,
        &adir,
        &[("deep", FileKind::Directory), ("note.txt", FileKind::File)],
    );
    session.click_in_column(1, 1, false, false);
    assert_eq!(session.selected_paths(), &[adir.join("note.txt")]);

    // 点回 lane0 的 bdir：lane1 选中熄灭；文件模式下 bdir 不可选，
    // 选中集整体为空（目录导航不等于选中）。
    let root = session.current_directory().unwrap().to_path_buf();
    scan(
        &mut session,
        &root,
        &[("adir", FileKind::Directory), ("bdir", FileKind::Directory)],
    );
    session.click_in_column(0, 1, false, false);
    assert!(session.selected_paths().is_empty());
}

/// 一栏的列表认完交来的选中只标出来（可能正在拉框、按着 Ctrl 选好几个），右边的栏不动；定下来了才照它开、收。
#[test]
fn a_lane_opens_and_closes_only_once_its_choice_settles() {
    let (mut session, _rx) = open_file_session(true);
    let (adir, bdir, _) = seeded_root(&mut session);
    let root = session.current_directory().unwrap().to_path_buf();
    let mark = |chosen| SessionMessage::ColumnEntriesChosen { lane: 0, chosen };
    let settled = |how| SessionMessage::ColumnChoiceSettled { lane: 0, how };

    session.update(mark(Selection::only(0)));
    assert_eq!(chain(&session), vec![root.clone()]);
    let effect = session.update(settled(Settled::Clicked));
    assert!(matches!(effect, SessionEffect::ScanDirectory(path, _) if path == adir));
    assert_eq!(chain(&session), vec![root.clone(), adir.clone()]);
    assert_eq!(session.columns_focused(), 1, "点开的走进去");

    session.update(mark(Selection::default().all(2).focused_on(1)));
    assert_eq!(chain(&session), vec![root.clone(), adir]);

    session.update(mark(Selection::only(1)));
    session.update(settled(Settled::Stepped));
    assert_eq!(chain(&session), vec![root.clone(), bdir]);
    assert_eq!(session.columns_focused(), 0, "方向键挪到的只打开给人看");

    session.update(mark(Selection::default()));
    session.update(settled(Settled::Clicked));
    assert_eq!(chain(&session), vec![root]);
}

/// 方向键走过去的文件夹不再读完：只有停下的那个要用。
#[test]
fn folders_walked_past_are_no_longer_read() {
    let (mut session, _rx) = open_file_session(true);
    seeded_root(&mut session);
    let mut step = |row| {
        let chosen = Selection::only(row);
        session.update(SessionMessage::ColumnEntriesChosen { lane: 0, chosen });
        let how = Settled::Stepped;
        match session.update(SessionMessage::ColumnChoiceSettled { lane: 0, how }) {
            SessionEffect::ScanDirectory(_, cancellation) => cancellation,
            _ => panic!("要读新的一栏"),
        }
    };
    let passed = step(0);
    let stopped_at = step(1);
    assert!(passed.is_cancelled());
    assert!(!stopped_at.is_cancelled());
}

/// 在一栏里按右键：菜单对着按到的，右边开着的栏、停在哪一栏都不动；空白处的菜单是那一栏的文件夹的。
#[test]
fn a_right_click_in_a_lane_neither_opens_nor_moves_there() {
    let (mut session, _rx) = open_file_session(true);
    seeded_root(&mut session);
    let root = session.current_directory().unwrap().to_path_buf();
    session.update(SessionMessage::ColumnEntriesChosen {
        lane: 0,
        chosen: Selection::only(0),
    });
    let standing = |session: &PickerSession| {
        (
            chain(session),
            session.columns_focused(),
            session.cursor_path().map(Path::to_path_buf),
            session.selected_paths(),
        )
    };
    let before = standing(&session);

    let effect = session.update(SessionMessage::MenuTargeted {
        lane: Some(0),
        targets: Selection::only(1),
    });
    assert!(matches!(effect, SessionEffect::None));
    assert_eq!(session.unselected_menu_target(Some(0)), Some(1));
    assert_eq!(session.unselected_menu_target(Some(1)), None);

    session.update(SessionMessage::MenuTargeted {
        lane: Some(0),
        targets: Selection::default(),
    });
    let effect = session.update(SessionMessage::MenuActionChosen(MenuAction::CopyPaths));
    assert!(matches!(
        &effect,
        SessionEffect::CopyText(text) if *text == root.display().to_string()
    ));
    session.update(SessionMessage::MenuClosed);
    assert_eq!(standing(&session), before);
}

/// 菜单对着的那一栏被截掉了：菜单不再对着它。
#[test]
fn a_menu_over_a_lane_that_is_gone_points_at_nothing() {
    let (mut session, _rx) = open_file_session(true);
    let (adir, ..) = seeded_root(&mut session);
    session.click_in_column(0, 0, false, false);
    scan(&mut session, &adir, &[("note.txt", FileKind::File)]);
    session.update(SessionMessage::MenuTargeted {
        lane: Some(1),
        targets: Selection::only(0),
    });
    session.update(SessionMessage::ColumnEntriesChosen {
        lane: 0,
        chosen: Selection::default(),
    });
    session.update(SessionMessage::ColumnChoiceSettled {
        lane: 0,
        how: Settled::Clicked,
    });
    let effect = session.update(SessionMessage::MenuActionChosen(MenuAction::MoveToTrash));
    assert!(matches!(effect, SessionEffect::TrashEntries(paths) if paths.is_empty()));
}
