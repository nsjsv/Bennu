//! 侧边栏状态机测试：数据回填、trash 列表行构造、宽度 clamp、
//! 挂载交互（防重入/成功导航/失败提示）、SaveFile 回收站确认禁用。

use super::*;
use crate::picker_session::sidebar::{SidebarPart, SidebarPlaces};
use bennu_sidebar::{
    Passphrase, SavedNetworkConnection, SidebarDeviceAction, SidebarDeviceActionOutcome,
    SidebarDeviceEntry, SidebarLocation, SidebarLocationKind, SidebarNetworkConnectionEntry,
};
use desktop_linux::{
    NetworkConnection, NetworkConnectionId, NetworkMountState, NetworkMounts, NetworkProtocol,
    PassphraseRetention, StorageDeviceAccess, StorageDeviceId, UnlockedStorageDevice,
};
use file_core::entry::{EntryMetadata, FileKind};

fn home_location() -> SidebarLocation {
    SidebarLocation {
        label: "Home".to_string(),
        path: PathBuf::from("/home/user"),
        kind: SidebarLocationKind::Home,
    }
}

fn unmounted_device(id: &str) -> SidebarDeviceEntry {
    SidebarDeviceEntry {
        id: StorageDeviceId::new(id),
        label: id.to_string(),
        detail: None,
        size_bytes: 1024,
        mount_points: Vec::new(),
        access: StorageDeviceAccess::LocalFilesystem,
        locked: false,
        can_mount: true,
        can_unmount: false,
        removal: None,
    }
}

fn saved_connection(id: &str) -> SidebarNetworkConnectionEntry {
    SidebarNetworkConnectionEntry::new(SavedNetworkConnection::new(
        NetworkConnection::new(
            NetworkConnectionId::new(id),
            id,
            NetworkProtocol::Smb,
            "smb://server/share",
        )
        .unwrap(),
        false,
    ))
}

fn places() -> SidebarPart {
    SidebarPart::Places(SidebarPlaces {
        locations: vec![home_location()],
        connections: vec![saved_connection("nas")],
        smart_folders: vec!["会议 类型:文档".to_owned()],
    })
}

fn devices(locked: bool) -> SidebarPart {
    SidebarPart::Devices {
        devices: vec![SidebarDeviceEntry {
            locked,
            ..unmounted_device("udisk")
        }],
        provider_failures: Vec::new(),
    }
}

fn nas_mount(state: NetworkMountState) -> SidebarPart {
    SidebarPart::NetworkMounts(NetworkMounts {
        states: vec![(NetworkConnectionId::new("nas"), state)],
        unsaved: Vec::new(),
    })
}

fn load(session: &mut PickerSession, part: SidebarPart) -> SessionEffect {
    session.update(SessionMessage::SidebarPartLoaded(Box::new(part)))
}

/// 本地位置不等设备、网络、开着的 Bennu：哪个先回来先填哪个，后来的不冲掉先到的。
#[test]
fn sidebar_parts_fill_in_independently_and_verify_scrollbar() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    assert!(session.sidebar().locations.is_empty());

    let effect = load(&mut session, places());
    assert!(matches!(effect, SessionEffect::VerifyScrollbarLayout));
    assert_eq!(session.sidebar().locations.len(), 1);
    assert_eq!(session.sidebar().smart_folders, ["会议 类型:文档"]);
    assert!(matches!(
        session.sidebar().connections[0].state,
        NetworkMountState::Disconnected
    ));
    assert!(session.sidebar().devices.is_empty());

    let effect = load(
        &mut session,
        SidebarPart::BennuFolders(vec![PathBuf::from("/srv/projects")]),
    );
    assert!(matches!(effect, SessionEffect::VerifyScrollbarLayout));
    load(&mut session, devices(false));
    load(
        &mut session,
        nas_mount(NetworkMountState::Mounted(PathBuf::from("/run/gvfs/nas"))),
    );

    assert_eq!(session.sidebar().locations.len(), 1);
    assert_eq!(
        session.sidebar().bennu_folders,
        [PathBuf::from("/srv/projects")]
    );
    assert_eq!(session.sidebar().devices.len(), 1);
    assert!(matches!(
        session.sidebar().connections[0].state,
        NetworkMountState::Mounted(ref path) if path == std::path::Path::new("/run/gvfs/nas")
    ));
}

#[test]
fn trash_navigation_scans_and_openfile_confirms_payload_path() {
    let (mut session, mut receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });

    let effect = session.update(SessionMessage::SidebarTrashPressed);
    assert!(matches!(
        effect,
        SessionEffect::NavigateLocation(PickerLocation::Trash)
    ));
    assert_eq!(*session.location(), PickerLocation::Trash);

    let trash_file = DirectoryEntry::new(
        PathBuf::from("/home/user/.local/share/Trash/files/old.txt"),
        FileKind::File,
        EntryMetadata::default(),
        false,
    );
    session.apply_scan(DirectoryScanResult {
        location: PickerLocation::Trash,
        outcome: Ok(DirectoryScanOutcome {
            entries: vec![trash_file],
            ..Default::default()
        }),
    });
    assert_eq!(session.rows().len(), 1);

    session.update(session.entry_click(0, false, false));
    let effect = session.update(SessionMessage::ConfirmPressed);
    assert!(
        matches!(effect, SessionEffect::Confirmed(paths) if paths == vec![PathBuf::from(
            "/home/user/.local/share/Trash/files/old.txt"
        )])
    );
    assert!(matches!(
        receiver.try_recv(),
        Ok(PickerResolution::Confirmed(payload)) if payload.paths.len() == 1
    ));
}

#[test]
fn savefile_cannot_confirm_in_trash_view() {
    let (mut session, mut receiver) = session(PickerKind::SaveFile { default_name: None });
    session.update(SessionMessage::SidebarTrashPressed);
    session.apply_scan(DirectoryScanResult {
        location: PickerLocation::Trash,
        outcome: Ok(DirectoryScanOutcome {
            entries: Vec::new(),
            ..Default::default()
        }),
    });
    session.update(SessionMessage::NameInputChanged("new.txt".to_string()));

    assert!(!session.can_confirm());
    // 回车（输入框 on_submit）也不得消费 reply。
    let effect = session.update(SessionMessage::ConfirmPressed);
    assert!(matches!(effect, SessionEffect::None));
    assert!(receiver.try_recv().is_err());
}

#[test]
fn unmounted_device_press_mounts_once_and_navigates_on_success() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    load(&mut session, places());
    load(&mut session, devices(false));

    let effect = session.update(SessionMessage::SidebarDevicePressed {
        id: StorageDeviceId::new("udisk"),
    });
    assert!(matches!(
        effect,
        SessionEffect::DeviceAction(_, SidebarDeviceAction::Mount)
    ));
    assert!(session.sidebar_device_is_mounting(&StorageDeviceId::new("udisk")));

    // busy 防重入：挂载期间重复点击忽略。
    let effect = session.update(SessionMessage::SidebarDevicePressed {
        id: StorageDeviceId::new("udisk"),
    });
    assert!(matches!(effect, SessionEffect::None));

    let effect = session.update(SessionMessage::SidebarDeviceActionFinished {
        id: StorageDeviceId::new("udisk"),
        outcome: Ok(SidebarDeviceActionOutcome::Opened(PathBuf::from(
            "/run/media/user/udisk",
        ))),
    });
    assert!(matches!(
        effect,
        SessionEffect::NavigateLocation(ref path) if *path == PickerLocation::Directory(PathBuf::from("/run/media/user/udisk"))
    ));
    assert!(!session.sidebar_device_is_mounting(&StorageDeviceId::new("udisk")));
    assert_eq!(
        session.sidebar().devices[0].mount_points,
        vec![PathBuf::from("/run/media/user/udisk")]
    );
}

#[test]
fn device_mount_failure_shows_notice_and_clears_on_next_success() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    load(&mut session, places());
    load(&mut session, devices(false));

    session.update(SessionMessage::SidebarDevicePressed {
        id: StorageDeviceId::new("udisk"),
    });
    session.update(SessionMessage::SidebarDeviceActionFinished {
        id: StorageDeviceId::new("udisk"),
        outcome: Err("mount failed".to_string()),
    });

    assert_eq!(session.sidebar().notice.as_deref(), Some("mount failed"));
    assert!(!session.sidebar_device_is_mounting(&StorageDeviceId::new("udisk")));

    // 下次成功操作清除提示。
    session.update(SessionMessage::SidebarDevicePressed {
        id: StorageDeviceId::new("udisk"),
    });
    session.update(SessionMessage::SidebarDeviceActionFinished {
        id: StorageDeviceId::new("udisk"),
        outcome: Ok(SidebarDeviceActionOutcome::Opened(PathBuf::from(
            "/media/udisk",
        ))),
    });
    assert!(session.sidebar().notice.is_none());
}

fn locked_session() -> PickerSession {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    load(&mut session, places());
    load(&mut session, devices(true));
    session
}

#[test]
fn a_locked_device_tries_the_saved_password_then_asks_for_one() {
    let mut session = locked_session();
    let udisk = StorageDeviceId::new("udisk");

    let effect = session.update(SessionMessage::SidebarDevicePressed { id: udisk.clone() });
    assert!(matches!(
        effect,
        SessionEffect::DeviceAction(_, SidebarDeviceAction::Unlock)
    ));
    session.update(SessionMessage::SidebarDeviceActionFinished {
        id: udisk.clone(),
        outcome: Ok(SidebarDeviceActionOutcome::NeedsPassphrase {
            saved_passphrase_problem: None,
        }),
    });
    assert!(session.sidebar().unlock.is_some());
    assert!(!session.sidebar_device_is_mounting(&udisk));

    session.update(SessionMessage::UnlockPassphraseChanged(Passphrase::new(
        "secret".to_owned(),
    )));
    session.update(SessionMessage::UnlockRememberToggled(true));
    let SessionEffect::UnlockDevice(attempt) = session.update(SessionMessage::UnlockSubmitted)
    else {
        panic!("submitting starts the unlock");
    };
    assert_eq!(attempt.passphrase.as_str(), "secret");
    assert_eq!(attempt.retention, PassphraseRetention::Remember);
    assert!(session.sidebar_device_is_mounting(&udisk));

    let effect = session.update(SessionMessage::UnlockFinished {
        id: udisk.clone(),
        outcome: Ok(UnlockedStorageDevice {
            mount_path: Some(PathBuf::from("/run/media/user/udisk")),
            retention_failure: None,
        }),
    });
    assert!(session.sidebar().unlock.is_none());
    assert!(matches!(
        effect,
        SessionEffect::NavigateLocation(PickerLocation::Directory(ref path))
            if *path == std::path::Path::new("/run/media/user/udisk")
    ));
    assert!(!session.sidebar().devices[0].locked);
}

#[test]
fn a_wrong_password_keeps_the_form_open_and_escape_closes_it() {
    let mut session = locked_session();
    let udisk = StorageDeviceId::new("udisk");
    session.update(SessionMessage::SidebarDevicePressed { id: udisk.clone() });
    session.update(SessionMessage::SidebarDeviceActionFinished {
        id: udisk.clone(),
        outcome: Ok(SidebarDeviceActionOutcome::NeedsPassphrase {
            saved_passphrase_problem: Some("old".to_owned()),
        }),
    });
    session.update(SessionMessage::UnlockPassphraseChanged(Passphrase::new(
        "wrong".to_owned(),
    )));
    session.update(SessionMessage::UnlockSubmitted);
    session.update(SessionMessage::UnlockFinished {
        id: udisk,
        outcome: Err("No key available with this passphrase".to_owned()),
    });

    let unlock = session.sidebar().unlock.as_ref().expect("form stays open");
    assert!(!unlock.is_unlocking());
    assert_eq!(
        unlock.problem(),
        Some("No key available with this passphrase")
    );

    session.update(SessionMessage::UnlockCancelled);
    assert!(session.sidebar().unlock.is_none());
}

#[test]
fn connection_press_navigates_mounted_and_mounts_disconnected() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    load(&mut session, places());
    load(
        &mut session,
        nas_mount(NetworkMountState::Mounted(PathBuf::from(
            "/run/gvfs/server",
        ))),
    );

    // 已挂载：直接导航挂载点。
    let effect = session.update(SessionMessage::SidebarConnectionPressed {
        id: NetworkConnectionId::new("nas"),
    });
    assert!(matches!(
        effect,
        SessionEffect::NavigateLocation(ref path) if *path == PickerLocation::Directory(PathBuf::from("/run/gvfs/server"))
    ));

    // 未挂载：置 Connecting + 挂载效果；Connecting 期间点击忽略。
    load(&mut session, nas_mount(NetworkMountState::Disconnected));
    let effect = session.update(SessionMessage::SidebarConnectionPressed {
        id: NetworkConnectionId::new("nas"),
    });
    assert!(matches!(effect, SessionEffect::MountConnection(_)));
    let effect = session.update(SessionMessage::SidebarConnectionPressed {
        id: NetworkConnectionId::new("nas"),
    });
    assert!(matches!(effect, SessionEffect::None));

    // 失败：回落未连接 + 提示；条目被数据重载顶掉的迟到回信丢弃。
    session.update(SessionMessage::SidebarConnectionMountFinished {
        id: NetworkConnectionId::new("nas"),
        mount_path: Err("unreachable".to_string()),
    });
    assert!(matches!(
        session.sidebar().connections[0].state,
        NetworkMountState::Disconnected
    ));
    assert_eq!(session.sidebar().notice.as_deref(), Some("unreachable"));

    session.update(SessionMessage::SidebarConnectionMountFinished {
        id: NetworkConnectionId::new("gone"),
        mount_path: Ok(PathBuf::from("/run/gvfs/other")),
    });
    assert!(matches!(
        session.sidebar().connections[0].state,
        NetworkMountState::Disconnected
    ));
}

#[test]
fn location_press_navigates_and_records_history() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    load(&mut session, places());
    load(&mut session, devices(false));

    let effect = session.update(SessionMessage::SidebarLocationPressed {
        path: PathBuf::from("/home/user"),
    });
    assert!(matches!(
        effect,
        SessionEffect::NavigateLocation(ref path) if *path == PickerLocation::Directory(PathBuf::from("/home/user"))
    ));
    assert!(session.can_navigate_back());
}

#[test]
fn a_columns_choice_shows_the_trash_as_a_list_and_returns_in_a_directory() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    session.update(SessionMessage::ViewModeSelected {
        mode: PickerViewMode::Columns,
    });

    session.update(SessionMessage::SidebarTrashPressed);
    assert_eq!(session.view_mode(), PickerViewMode::List);
    assert_eq!(session.chosen_view_mode(), PickerViewMode::Columns);
    assert_eq!(session.target_directory(), None);

    session.update(SessionMessage::NavigateBack);
    assert_eq!(session.view_mode(), PickerViewMode::Columns);
    assert!(session.target_directory().is_some());
}
