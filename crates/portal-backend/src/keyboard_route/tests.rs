use super::*;
use crate::picker_request::{PickerKind, PickerRequestSpec};
use crate::picker_session::scan::{DirectoryScanOutcome, DirectoryScanResult};
use crate::picker_session::SessionEffect;
use crate::PickerDaemon;
use bennu_preview::preview::PreviewWindowProfile;
use file_core::entry::{DirectoryEntry, EntryMetadata, FileKind};
use std::path::PathBuf;

fn picker_session(kind: PickerKind) -> PickerSession {
    let (reply, _receiver) = tokio::sync::oneshot::channel();
    let base = tempfile::tempdir().unwrap();
    PickerSession::new(
        &PickerRequestSpec {
            kind,
            accept_label: None,
            title: None,
            filters: Vec::new(),
            active_filter: None,
            start_folder: None,
            choices: Vec::new(),
        },
        "/req/route".to_string(),
        base.keep(),
        crate::picker_session::DisplayChoices::viewing(crate::picker_session::PickerViewMode::List),
        reply,
    )
}

fn seeded(session: &mut PickerSession, names: &[(&str, FileKind)]) {
    let entries = names
        .iter()
        .map(|&(name, kind)| {
            DirectoryEntry::new(
                session.current_directory().unwrap().join(name),
                kind,
                EntryMetadata::default(),
                false,
            )
        })
        .collect();
    session.update(SessionMessage::ScanReady(Box::new(DirectoryScanResult {
        location: session.location().clone(),
        outcome: Ok(DirectoryScanOutcome {
            entries,
            ..Default::default()
        }),
    })));
}

fn named(name: keyboard::key::Named) -> keyboard::Key {
    keyboard::Key::Named(name)
}

fn character(text: &str) -> keyboard::Key {
    keyboard::Key::Character(text.into())
}

fn no_modifiers() -> keyboard::Modifiers {
    keyboard::Modifiers::default()
}

#[test]
fn escape_prefers_editing_then_type_ahead_then_close() {
    let mut session = picker_session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    // 普通态：关窗。
    assert!(matches!(
        escape_message(&session),
        SessionMessage::DismissPressed
    ));

    // type-ahead 活跃：Esc 先清缓冲而不是关窗。
    session.update(SessionMessage::TypeAheadChar { ch: 'a' });
    assert!(matches!(
        escape_message(&session),
        SessionMessage::TypeAheadReset
    ));

    // 编辑态优先级最高：退编辑，即使同时有缓冲。
    session.update(SessionMessage::AddressEditingStarted);
    assert!(matches!(
        escape_message(&session),
        SessionMessage::AddressEditingCancelled
    ));
}

#[test]
fn list_keys_map_to_navigation_messages() {
    let mut session = picker_session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    seeded(&mut session, &[("a.txt", FileKind::File)]);
    let plain = |key: keyboard::Key| key_message(&session, &key, no_modifiers());

    assert!(matches!(
        plain(named(keyboard::key::Named::ArrowDown)),
        Some(SessionMessage::ListCursorMoved {
            delta: 1,
            gesture: SelectionGesture::Replace,
        })
    ));
    assert!(matches!(
        plain(named(keyboard::key::Named::ArrowUp)),
        Some(SessionMessage::ListCursorMoved {
            delta: -1,
            gesture: SelectionGesture::Replace,
        })
    ));
    assert!(matches!(
        plain(named(keyboard::key::Named::Home)),
        Some(SessionMessage::ListCursorJumped {
            to_end: false,
            gesture: SelectionGesture::Replace,
        })
    ));
    assert!(matches!(
        plain(named(keyboard::key::Named::End)),
        Some(SessionMessage::ListCursorJumped {
            to_end: true,
            gesture: SelectionGesture::Replace,
        })
    ));
    assert!(matches!(
        plain(named(keyboard::key::Named::PageUp)),
        Some(SessionMessage::ListPageMoved {
            pages: -1,
            gesture: SelectionGesture::Replace,
        })
    ));
    assert!(matches!(
        plain(named(keyboard::key::Named::PageDown)),
        Some(SessionMessage::ListPageMoved {
            pages: 1,
            gesture: SelectionGesture::Replace,
        })
    ));
    assert!(matches!(
        plain(named(keyboard::key::Named::Backspace)),
        Some(SessionMessage::NavigateUp)
    ));
    assert!(matches!(
        plain(character("k")),
        Some(SessionMessage::TypeAheadChar { ch: 'k' })
    ));
}

#[test]
fn control_keys_are_not_list_keys() {
    let mut session = picker_session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    seeded(&mut session, &[("a.txt", FileKind::File)]);
    let ctrl = keyboard::Modifiers::CTRL;

    assert!(matches!(
        key_message(&session, &character("a"), ctrl),
        Some(SessionMessage::SelectAllPressed)
    ));
    // ctrl/alt/command 组合不触发列表键与 type-ahead。
    assert!(key_message(&session, &named(keyboard::key::Named::ArrowDown), ctrl).is_none());
    assert!(key_message(&session, &character("x"), ctrl).is_none());
}

#[test]
fn enter_activates_directory_cursor_and_confirms_otherwise() {
    let mut session = picker_session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    seeded(
        &mut session,
        &[("a.txt", FileKind::File), ("dir", FileKind::Directory)],
    );
    // 光标未在目录行：Enter 走确认。
    assert!(matches!(
        key_message(
            &session,
            &named(keyboard::key::Named::Enter),
            no_modifiers()
        ),
        Some(SessionMessage::ConfirmPressed)
    ));
    // 光标移到目录行（文件夹排在前面，第 0 行）：Enter 复用双击激活（进入目录）。
    session.update(SessionMessage::ListCursorMoved {
        delta: 1,
        gesture: SelectionGesture::Replace,
    });
    assert!(matches!(
        key_message(
            &session,
            &named(keyboard::key::Named::Enter),
            no_modifiers()
        ),
        Some(SessionMessage::EntryDoubleClicked { path }) if path == session.row_path(0)
    ));

    // 选目录模式：目录行的 Enter 也走确认（选中目录而非进入）。
    let mut dir_session = picker_session(PickerKind::OpenFile {
        multiple: false,
        directory: true,
    });
    seeded(&mut dir_session, &[("dir", FileKind::Directory)]);
    dir_session.update(SessionMessage::ListCursorMoved {
        delta: 1,
        gesture: SelectionGesture::Replace,
    });
    assert!(matches!(
        key_message(
            &dir_session,
            &named(keyboard::key::Named::Enter),
            no_modifiers()
        ),
        Some(SessionMessage::ConfirmPressed)
    ));
}

#[test]
fn grid_arrows_move_cursor_by_columns_and_list_arrows_keep_expansion_semantics() {
    // 大图模式：↑↓ 位移 = ∓列数、←→ = ±1（不再劫持折叠开关）。
    let mut session = picker_session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    seeded(&mut session, &[("dir", FileKind::Directory)]);
    session.update(SessionMessage::ViewModeSelected {
        mode: crate::picker_session::PickerViewMode::Icons,
    });
    let plain = |key: keyboard::Key| key_message(&session, &key, no_modifiers());
    assert!(matches!(
        plain(named(keyboard::key::Named::ArrowDown)),
        Some(SessionMessage::ListCursorMoved { delta, .. }) if delta > 0
    ));
    assert!(matches!(
        plain(named(keyboard::key::Named::ArrowUp)),
        Some(SessionMessage::ListCursorMoved { delta, .. }) if delta < 0
    ));
    assert!(matches!(
        plain(named(keyboard::key::Named::ArrowRight)),
        Some(SessionMessage::ListCursorMoved {
            delta: 1,
            gesture: SelectionGesture::Replace,
        })
    ));
    assert!(matches!(
        plain(named(keyboard::key::Named::ArrowLeft)),
        Some(SessionMessage::ListCursorMoved {
            delta: -1,
            gesture: SelectionGesture::Replace,
        })
    ));
}

#[test]
fn arrows_toggle_expansion_only_on_directory_rows() {
    let mut session = picker_session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    seeded(
        &mut session,
        &[("dir", FileKind::Directory), ("a.txt", FileKind::File)],
    );
    // 文件行（首按落第 0 行是目录……先移到文件行验证不劫持）。
    session.update(SessionMessage::ListCursorJumped {
        to_end: true,
        gesture: SelectionGesture::Replace,
    });
    assert!(key_message(
        &session,
        &named(keyboard::key::Named::ArrowRight),
        no_modifiers()
    )
    .is_none());
    // 目录行：←/→ 都映射折叠开关。
    session.update(SessionMessage::ListCursorJumped {
        to_end: false,
        gesture: SelectionGesture::Replace,
    });
    assert!(matches!(
        key_message(
            &session,
            &named(keyboard::key::Named::ArrowRight),
            no_modifiers()
        ),
        Some(SessionMessage::EntryExpandToggled { path }) if path == session.row_path(0)
    ));
    assert!(matches!(
        key_message(
            &session,
            &named(keyboard::key::Named::ArrowLeft),
            no_modifiers()
        ),
        Some(SessionMessage::EntryExpandToggled { path }) if path == session.row_path(0)
    ));
}

#[test]
fn suggestion_panel_takes_priority_over_list_navigation() {
    let mut session = picker_session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    seeded(&mut session, &[("a.txt", FileKind::File)]);
    session.update(SessionMessage::AddressEditingStarted);
    // 走消息管线装填建议：改稿 → 防抖回信 → 读取回信。
    let stabilize = session.update(SessionMessage::AddressEditChanged("/tm".to_string()));
    let SessionEffect::StabilizeAddressInput { request } = stabilize else {
        panic!("改稿必须发起防抖");
    };
    let load = session.update(SessionMessage::AddressSuggestionInputStabilized { request });
    let SessionEffect::LoadPathSuggestions { request } = load else {
        panic!("防抖回信必须升级为读取");
    };
    session.update(SessionMessage::AddressSuggestionsLoaded {
        request,
        suggestions: vec![PathBuf::from("/tmp/pics")],
    });
    assert!(session.address_suggestion_keyboard_is_active());

    // 补全面板活跃：↓ 归补全（即使被 text_input 捕获），列表导航
    // 不抢；Tab/Shift+Tab 同理。
    assert!(matches!(
        key_message(
            &session,
            &named(keyboard::key::Named::ArrowDown),
            no_modifiers()
        ),
        Some(SessionMessage::MoveSuggestionSelection { .. })
    ));
    assert!(matches!(
        key_message(&session, &named(keyboard::key::Named::Tab), no_modifiers()),
        Some(SessionMessage::CompleteSuggestion { .. })
    ));
}

fn daemon_with_open_file_session() -> (PickerDaemon, window::Id) {
    let mut daemon = crate::test_daemon();
    let (reply, _receiver) = tokio::sync::oneshot::channel();
    let base = tempfile::tempdir().unwrap();
    let session = PickerSession::new(
        &PickerRequestSpec {
            kind: PickerKind::OpenFile {
                multiple: false,
                directory: false,
            },
            accept_label: None,
            title: None,
            filters: Vec::new(),
            active_filter: None,
            start_folder: None,
            choices: Vec::new(),
        },
        "/req/space".to_string(),
        base.keep(),
        crate::picker_session::DisplayChoices::viewing(crate::picker_session::PickerViewMode::List),
        reply,
    );
    let window_id = window::Id::unique();
    daemon.windows.insert(window_id, session);
    (daemon, window_id)
}

#[test]
fn space_toggles_the_preview_unless_the_address_is_being_edited() {
    let (mut daemon, window_id) = daemon_with_open_file_session();
    // 干净状态：空格触发 toggle，来源为按下窗。
    assert_eq!(
        space_toggle_source(&daemon, window_id),
        Some(Some(window_id))
    );
    // 编辑态：空格归地址输入框。
    daemon
        .windows
        .get_mut(&window_id)
        .unwrap()
        .update(SessionMessage::AddressEditingStarted);
    assert_eq!(space_toggle_source(&daemon, window_id), None);
}

#[test]
fn space_inside_preview_window_toggles_from_request_window() {
    let (mut daemon, window_id) = daemon_with_open_file_session();
    let (preview_window, _task) = daemon
        .preview
        .engine
        .ensure_preview_window(PreviewWindowProfile::Regular);
    daemon.preview.engine.owner_window = Some(window_id);
    // 预览窗内空格作用于请求窗选中项。
    assert_eq!(
        space_toggle_source(&daemon, preview_window),
        Some(Some(window_id))
    );
    // 请求窗已亡：toggle 退化为关闭（选中项元 None）。
    daemon.preview.engine.owner_window = None;
    assert_eq!(space_toggle_source(&daemon, preview_window), Some(None));
}

#[test]
fn escape_layers_between_preview_and_picker_windows() {
    // Esc 分层：预览窗的 Esc 只关预览，不穿透到选择窗的关窗/退编辑
    // 裁决；选择窗的 Esc 维持既有会话路由；预览窗的其余键不触发。
    let (mut daemon, window_id) = daemon_with_open_file_session();
    let (preview_window, _task) = daemon
        .preview
        .engine
        .ensure_preview_window(PreviewWindowProfile::Regular);
    let escape = named(keyboard::key::Named::Escape);
    let arrow = named(keyboard::key::Named::ArrowDown);
    assert!(preview_escape_requested(&daemon, preview_window, &escape));
    // 预览窗内非 Esc 键不关预览（归控件）。
    assert!(!preview_escape_requested(&daemon, preview_window, &arrow));
    // 选择窗的 Esc 走会话裁决，不进预览分支。
    assert!(!preview_escape_requested(&daemon, window_id, &escape));
    // 未知窗口（预览窗已关）：不落入预览分支。
    daemon.preview.engine.preview_window = None;
    assert!(!preview_escape_requested(&daemon, preview_window, &escape));
}

#[test]
fn navigation_shortcuts_match_the_main_window() {
    let session = picker_session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    let ctrl = keyboard::Modifiers::CTRL;
    let alt = keyboard::Modifiers::ALT;
    let none = keyboard::Modifiers::empty();
    let message = |key: keyboard::Key, modifiers| key_message(&session, &key, modifiers);
    assert!(matches!(
        message(character("l"), ctrl),
        Some(SessionMessage::AddressEditingStarted)
    ));
    assert!(matches!(
        message(named(keyboard::key::Named::ArrowLeft), alt),
        Some(SessionMessage::NavigateBack)
    ));
    assert!(matches!(
        message(named(keyboard::key::Named::ArrowRight), alt),
        Some(SessionMessage::NavigateForward)
    ));
    assert!(matches!(
        message(named(keyboard::key::Named::ArrowUp), alt),
        Some(SessionMessage::NavigateUp)
    ));
    assert!(matches!(
        message(named(keyboard::key::Named::Home), alt),
        Some(SessionMessage::NavigateHome)
    ));
    assert!(matches!(
        message(named(keyboard::key::Named::F5), none),
        Some(SessionMessage::RefreshPressed)
    ));
    // 打 `/`、`~` 开始输路径；正在打字找名字时照旧是找名字的一部分。
    assert!(matches!(
        message(character("/"), none),
        Some(SessionMessage::AddressEditingStartedWith { text }) if text == "/"
    ));
    assert!(matches!(
        message(character("~"), none),
        Some(SessionMessage::AddressEditingStartedWith { text }) if text == "~"
    ));
}
