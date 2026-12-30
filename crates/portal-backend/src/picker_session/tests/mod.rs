//! picker_session 单元测试（独立文件控制主文件行数）。

use super::*;
use crate::picker_request::FilePattern;
use crate::picker_session::scan::DirectoryScanOutcome;
use std::fs;
mod address_editing;
mod basics;
mod columns;
mod confirm_reply;
mod context_menu;
mod conversion;
mod drop_in;
mod keyboard_nav;
mod list_sort;
mod new_folder;
mod paste;
mod phone_receive;
mod search;
mod selection;
mod sidebar;

fn spec(kind: PickerKind, filters: Vec<FilterRule>) -> PickerRequestSpec {
    PickerRequestSpec {
        kind,
        accept_label: None,
        title: None,
        filters,
        active_filter: None,
        start_folder: None,
        choices: Vec::new(),
    }
}

pub(crate) fn session(kind: PickerKind) -> (PickerSession, oneshot::Receiver<PickerResolution>) {
    let (reply, receiver) = oneshot::channel();
    let base = tempfile::tempdir().unwrap();
    let session = PickerSession::new(
        &spec(kind.clone(), Vec::new()),
        "/req/test".to_string(),
        base.keep(),
        crate::picker_session::DisplayChoices::viewing(crate::picker_session::PickerViewMode::List),
        reply,
    );
    (session, receiver)
}

/// 点「保存」「选择」；要在后台看盘的就地看完，回信交回去。
fn press_confirm(session: &mut PickerSession) -> SessionEffect {
    match session.update(SessionMessage::ConfirmPressed) {
        SessionEffect::CheckAnswer(unchecked) => {
            let checked = now(confirm::check_answer(unchecked));
            session.update(SessionMessage::AnswerChecked(checked))
        }
        effect => effect,
    }
}

/// 地址栏回车；是文件还是文件夹就地看完。
fn submit_address(session: &mut PickerSession) -> SessionEffect {
    match session.update(SessionMessage::AddressEditingSubmitted) {
        SessionEffect::LookAtTypedPath(path) => {
            let kind = now(crate::location::kind_in_time(&path)).unwrap_or(FileKind::Directory);
            session.update(SessionMessage::OpenedByPath { path, kind })
        }
        effect => effect,
    }
}

fn now<T>(looking: impl std::future::Future<Output = T>) -> T {
    let runtime = tokio::runtime::Runtime::new().expect("起得来");
    runtime.block_on(looking)
}

pub(crate) fn seeded_listing(session: &mut PickerSession, names: &[(&str, FileKind)]) {
    let entries = names
        .iter()
        .map(|&(name, kind)| {
            DirectoryEntry::new(
                session.current_directory().unwrap().join(name),
                kind,
                file_core::entry::EntryMetadata::default(),
                name.starts_with('.'),
            )
        })
        .collect();
    session.apply_scan(DirectoryScanResult {
        location: session.location().clone(),
        outcome: Ok(DirectoryScanOutcome {
            entries,
            ..Default::default()
        }),
    });
}

#[test]
fn select_all_covers_selectable_entries_only_in_multi_open_mode() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: true,
        directory: false,
    });
    seeded_listing(
        &mut session,
        &[
            ("a.txt", FileKind::File),
            ("dir", FileKind::Directory),
            ("b.txt", FileKind::File),
        ],
    );
    session.update(SessionMessage::SelectAllPressed);
    // 文件夹排在前面（dir、a.txt、b.txt），全选只选文件。
    assert_eq!(session.selection(), &[1, 2]);
}

#[test]
fn select_all_is_ignored_outside_multi_open_mode() {
    let (mut session, _receiver) = session(PickerKind::SaveFile { default_name: None });
    seeded_listing(&mut session, &[("a.txt", FileKind::File)]);
    session.update(SessionMessage::SelectAllPressed);
    assert!(session.selection().is_empty());
}

#[test]
fn single_click_selects_and_double_click_confirms_file() {
    let (mut session, receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    seeded_listing(
        &mut session,
        &[("a.txt", FileKind::File), ("dir", FileKind::Directory)],
    );
    // 文件夹排在前面：a.txt 是第 1 行。
    session.update(session.entry_click(1, false, false));
    assert_eq!(session.selection(), &[1]);

    let effect = session.update(session.entry_double_click(1));
    assert!(matches!(effect, SessionEffect::Confirmed(_)));
    let expected = session.current_directory().unwrap().join("a.txt");
    assert!(matches!(
        receiver.blocking_recv().unwrap(),
        PickerResolution::Confirmed(payload) if payload.paths == vec![expected]
    ));
}

#[test]
fn directory_mode_rejects_file_selection() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: true,
    });
    seeded_listing(
        &mut session,
        &[("a.txt", FileKind::File), ("dir", FileKind::Directory)],
    );
    // 文件夹排在前面：dir 第 0 行、a.txt 第 1 行。
    session.update(session.entry_click(1, false, false));
    assert!(session.selection().is_empty());
    session.update(session.entry_click(0, false, false));
    assert_eq!(session.selection(), &[0]);
}

#[test]
fn ctrl_click_accumulates_selection() {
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
        ],
    );
    session.update(session.entry_click(0, true, false));
    session.update(session.entry_click(2, true, false));
    assert_eq!(session.selection(), &[0, 2]);
    session.update(session.entry_click(0, true, false));
    assert_eq!(session.selection(), &[2]);
}

#[test]
fn shift_click_selects_range() {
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
    session.update(session.entry_click(1, false, false));
    session.update(session.entry_click(3, false, true));
    assert_eq!(session.selection(), &[1, 2, 3]);
}

#[test]
fn save_file_requires_name_and_confirms_target() {
    let (mut session, receiver) = session(PickerKind::SaveFile {
        default_name: Some("报告.txt".to_string()),
    });
    assert_eq!(session.name_input(), "报告.txt");
    assert!(session.can_confirm());

    session.update(SessionMessage::NameInputChanged("   ".to_string()));
    assert!(!session.can_confirm());

    session.update(SessionMessage::NameInputChanged("新名字.md".to_string()));
    let effect = press_confirm(&mut session);
    assert!(matches!(effect, SessionEffect::Confirmed(_)));
    assert!(matches!(
        receiver.blocking_recv().unwrap(),
        PickerResolution::Confirmed(payload) if payload.paths.len() == 1 && payload.paths[0].ends_with("新名字.md")
    ));
}

#[test]
fn save_file_existing_target_requires_overwrite_step() {
    let existing = tempfile::tempdir().unwrap();
    let existing_file = existing.path().join("已存在.txt");
    fs::write(&existing_file, "x").unwrap();

    let (reply, receiver) = oneshot::channel();
    let mut session = PickerSession::new(
        &spec(
            PickerKind::SaveFile {
                default_name: Some("已存在.txt".to_string()),
            },
            Vec::new(),
        ),
        "/req/test".to_string(),
        existing.path().to_path_buf(),
        crate::picker_session::DisplayChoices::viewing(crate::picker_session::PickerViewMode::List),
        reply,
    );
    let effect = press_confirm(&mut session);
    // 第一步：进入覆盖确认，不立即完成。
    assert!(matches!(effect, SessionEffect::None));
    assert_eq!(session.overwrite_targets(), [existing_file.as_path()]);
    assert_eq!(session.accept_button_label(), tr!("Overwrite"));

    let effect = press_confirm(&mut session);
    assert!(matches!(effect, SessionEffect::Confirmed(_)));
    assert!(matches!(
        receiver.blocking_recv().unwrap(),
        PickerResolution::Confirmed(payload) if payload.paths == vec![existing_file]
    ));
}

#[test]
fn save_file_entry_click_adopts_file_name() {
    let (mut session, _receiver) = session(PickerKind::SaveFile { default_name: None });
    seeded_listing(
        &mut session,
        &[("模板.txt", FileKind::File), ("dir", FileKind::Directory)],
    );
    // 文件夹排在前面：模板.txt 是第 1 行。
    session.update(session.entry_click(1, false, false));
    assert_eq!(session.name_input(), "模板.txt");
    // 目录点击不改名字
    session.update(session.entry_click(0, false, false));
    assert_eq!(session.name_input(), "模板.txt");
}

#[test]
fn double_click_directory_navigates() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    let base = tempfile::tempdir().unwrap();
    let child = base.path().join("child");
    fs::create_dir(&child).unwrap();
    seeded_listing(
        &mut session,
        &[("child", FileKind::Directory), ("a", FileKind::File)],
    );
    // seeded listing 的路径是假名；改为真实路径验证导航。
    session.apply_scan(DirectoryScanResult {
        location: session.location().clone(),
        outcome: Ok(DirectoryScanOutcome {
            entries: vec![DirectoryEntry::new(
                child.clone(),
                FileKind::Directory,
                file_core::entry::EntryMetadata::default(),
                false,
            )],
            ..Default::default()
        }),
    });
    let effect = session.update(session.entry_double_click(0));
    assert!(
        matches!(effect, SessionEffect::NavigateLocation(target) if target == PickerLocation::Directory(child))
    );
}

#[test]
fn filter_rule_hides_non_matching_files_but_keeps_directories() {
    let (reply, _receiver) = oneshot::channel();
    let base = tempfile::tempdir().unwrap();
    let filter = vec![FilterRule {
        name: "PNG".to_string(),
        patterns: vec![FilePattern::Glob("*.png".to_string())],
    }];
    let mut session = PickerSession::new(
        &spec(
            PickerKind::OpenFile {
                multiple: false,
                directory: false,
            },
            filter,
        ),
        "/req/test".to_string(),
        base.keep(),
        crate::picker_session::DisplayChoices::viewing(crate::picker_session::PickerViewMode::List),
        reply,
    );
    seeded_listing(
        &mut session,
        &[
            ("a.png", FileKind::File),
            // 文本转不成 PNG：过滤规则不收就不显示（能转换的见 conversion 测试）。
            ("b.txt", FileKind::File),
            ("dir", FileKind::Directory),
        ],
    );
    assert_eq!(session.rows().len(), 2);
    assert_eq!(session.rows()[0].entry.name().to_string_lossy(), "dir");
    assert_eq!(session.rows()[1].entry.name().to_string_lossy(), "a.png");
}

#[test]
fn dismiss_cancels_reply() {
    let (mut session, receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    let effect = session.update(SessionMessage::DismissPressed);
    assert!(matches!(effect, SessionEffect::Dismissed));
    assert!(matches!(
        receiver.blocking_recv().unwrap(),
        PickerResolution::Cancelled
    ));
}

#[test]
fn external_window_close_without_reply_counts_as_cancel() {
    let (session, receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    session.window_closed();
    assert!(matches!(
        receiver.blocking_recv().unwrap(),
        PickerResolution::Cancelled
    ));
}

fn scan_result(
    directory: &Path,
    outcome: Result<Vec<(&str, FileKind)>, String>,
) -> DirectoryScanResult {
    DirectoryScanResult {
        location: PickerLocation::Directory(directory.to_path_buf()),
        outcome: outcome.map(|entries| DirectoryScanOutcome {
            entries: entries
                .into_iter()
                .map(|(name, kind)| {
                    DirectoryEntry::new(
                        directory.join(name),
                        kind,
                        file_core::entry::EntryMetadata::default(),
                        name.starts_with('.'),
                    )
                })
                .collect(),
            ..Default::default()
        }),
    }
}

#[test]
fn failed_expansion_scan_collapses_the_node() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    seeded_listing(&mut session, &[("sub", FileKind::Directory)]);
    let child = session.current_directory().unwrap().join("sub");
    session.update(session.expand_toggle(0));
    assert_eq!(session.rows().len(), 1);

    session.apply_scan(scan_result(&child, Err("permission denied".to_string())));
    assert_eq!(session.rows().len(), 1);
}

#[test]
fn toggling_an_open_folder_puts_its_rows_away() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    seeded_listing(&mut session, &[("sub", FileKind::Directory)]);
    let child = session.current_directory().unwrap().join("sub");
    session.update(session.expand_toggle(0));
    session.update(basics::scan_ready(
        PickerLocation::Directory(child),
        &["inner.txt"],
    ));
    assert_eq!(session.rows().len(), 2);
    assert!(session.rows()[0].is_open);

    session.update(session.expand_toggle(0));
    assert_eq!(session.rows().len(), 1);
    assert!(!session.rows()[0].is_open);
}

#[test]
fn history_back_and_forward_follow_the_visit_order() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    seeded_listing(&mut session, &[("a", FileKind::Directory)]);
    let start = session.current_directory().unwrap().to_path_buf();
    let a = start.join("a");
    let b = a.join("b");

    session.update(session.entry_double_click(0));
    assert_eq!(session.current_directory().unwrap(), a);
    session.apply_scan(scan_result(&a, Ok(vec![("b", FileKind::Directory)])));
    session.update(session.entry_double_click(0));
    assert_eq!(session.current_directory().unwrap(), b);

    // 后退两次回到起点，前进按原路径回来；边界外再走无效。
    session.update(SessionMessage::NavigateBack);
    assert_eq!(session.current_directory().unwrap(), a);
    session.update(SessionMessage::NavigateBack);
    assert_eq!(session.current_directory().unwrap(), start);
    let stuck = session.update(SessionMessage::NavigateBack);
    assert!(matches!(stuck, SessionEffect::None));

    session.update(SessionMessage::NavigateForward);
    assert_eq!(session.current_directory().unwrap(), a);
    session.update(SessionMessage::NavigateForward);
    assert_eq!(session.current_directory().unwrap(), b);
    let stuck = session.update(SessionMessage::NavigateForward);
    assert!(matches!(stuck, SessionEffect::None));
}

#[test]
fn new_navigation_after_back_truncates_the_forward_branch() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    seeded_listing(
        &mut session,
        &[("a", FileKind::Directory), ("c", FileKind::Directory)],
    );
    let start = session.current_directory().unwrap().to_path_buf();

    session.update(session.entry_double_click(0));
    session.update(SessionMessage::NavigateBack);
    let forward = session.update(SessionMessage::NavigateForward);
    assert!(matches!(forward, SessionEffect::NavigateLocation(_)));
    session.update(SessionMessage::NavigateBack);

    // 回退后走新分支：前进历史被截断。
    seeded_listing(
        &mut session,
        &[("a", FileKind::Directory), ("c", FileKind::Directory)],
    );
    session.update(session.entry_double_click(1));
    assert_eq!(session.current_directory().unwrap(), start.join("c"));
    // 前进分支已截断：再前进无效，但仍可后退。
    let stuck = session.update(SessionMessage::NavigateForward);
    assert!(matches!(stuck, SessionEffect::None));
    let back = session.update(SessionMessage::NavigateBack);
    assert!(matches!(back, SessionEffect::NavigateLocation(_)));
}

#[test]
fn save_file_click_selects_file_and_directory_rows() {
    let (mut session, _receiver) = session(PickerKind::SaveFile { default_name: None });
    seeded_listing(
        &mut session,
        &[("模板.txt", FileKind::File), ("dir", FileKind::Directory)],
    );

    // 文件点击（文件夹排在前面，文件是第 1 行）：选中集 + anchor + 名字同步填入，预览目标可得。
    session.update(session.entry_click(1, false, false));
    assert_eq!(session.selection(), &[1]);
    assert_eq!(session.primary_selected_row(), Some(1));
    assert_eq!(session.name_input(), "模板.txt");

    // 目录点击：同样选中（单击选中、双击进入），预览目标可得。
    session.update(session.entry_click(0, false, false));
    assert_eq!(session.selection(), &[0]);
    assert_eq!(session.primary_selected_row(), Some(0));
    // 目录不改名字（既有行为）。
    assert_eq!(session.name_input(), "模板.txt");
}

/// 文件夹预览里双击文件：进入它所在的文件夹，列表载好后等于在列表里双击它。
#[test]
fn a_file_opened_from_the_folder_preview_is_double_clicked_once_its_folder_is_listed() {
    let (mut session, receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    let base = session.current_directory().unwrap().to_path_buf();
    let inner = base.join("inner");
    let file = inner.join("photo.png");

    let effect = session.update(SessionMessage::OpenedByPath {
        path: file.clone(),
        kind: FileKind::File,
    });
    assert!(matches!(
        effect,
        SessionEffect::NavigateLocation(PickerLocation::Directory(ref target)) if *target == inner
    ));

    let effect = session.update(SessionMessage::ScanReady(Box::new(DirectoryScanResult {
        location: PickerLocation::Directory(inner.clone()),
        outcome: Ok(DirectoryScanOutcome {
            entries: vec![DirectoryEntry::new(
                file.clone(),
                FileKind::File,
                file_core::entry::EntryMetadata::default(),
                false,
            )],
            ..Default::default()
        }),
    })));

    assert!(matches!(effect, SessionEffect::Confirmed(_)));
    assert!(matches!(
        receiver.blocking_recv().unwrap(),
        PickerResolution::Confirmed(payload) if payload.paths == vec![file]
    ));
}

#[test]
fn a_folder_opened_from_the_folder_preview_is_entered_and_nothing_is_picked() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    let inner = session.current_directory().unwrap().join("inner");

    let effect = session.update(SessionMessage::OpenedByPath {
        path: inner.clone(),
        kind: FileKind::Directory,
    });
    let after_scan = session.update(SessionMessage::ScanReady(Box::new(DirectoryScanResult {
        location: PickerLocation::Directory(inner.clone()),
        outcome: Ok(DirectoryScanOutcome {
            entries: Vec::new(),
            ..Default::default()
        }),
    })));

    assert!(matches!(
        effect,
        SessionEffect::NavigateLocation(PickerLocation::Directory(ref target)) if *target == inner
    ));
    assert!(matches!(after_scan, SessionEffect::None));
}
