use std::path::PathBuf;

use bennu_sidebar::{Passphrase, SidebarDeviceActionOutcome};
use desktop_linux::{
    PassphraseRetention, StorageDevice, StorageDeviceAccess, StorageDeviceId,
    StorageDeviceMountState, StorageDeviceSnapshot, UnlockedStorageDevice,
};

use super::*;
use crate::sidebar_devices::SidebarDeviceAction;

fn luks_id() -> StorageDeviceId {
    StorageDeviceId::new("/org/freedesktop/UDisks2/block_devices/loop0")
}

fn browser_with_locked_drive() -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser
        .sidebar_devices
        .accept_loaded(StorageDeviceSnapshot {
            devices: vec![StorageDevice {
                id: luks_id(),
                uuid: None,
                label: "Backup".to_owned(),
                device_path: Some(PathBuf::from("/dev/loop0")),
                filesystem_type: "crypto_LUKS".to_owned(),
                size_bytes: 64 << 20,
                mount_state: StorageDeviceMountState::Locked,
                access: StorageDeviceAccess::LocalFilesystem,
                is_removable: false,
                can_mount: true,
                can_unmount: false,
                can_eject: false,
                can_power_off: false,
                removal: None,
            }],
            provider_failures: Vec::new(),
        });
    browser
}

/// 点锁着的盘 → 钥匙串里没存 → 开框。
fn open_unlock_dialog(browser: &mut FileBrowser) -> SidebarDeviceActionRequest {
    drop(browser.update(Message::SidebarDevicePressed(luks_id())));
    let request = browser
        .sidebar_devices
        .pending_action
        .clone()
        .expect("pressing a locked drive starts the unlock");
    drop(browser.update(Message::SidebarDeviceActionFinished(
        request.clone(),
        SidebarDeviceAction::Unlock,
        Ok(SidebarDeviceActionOutcome::NeedsPassphrase {
            saved_passphrase_problem: None,
        }),
    )));
    request
}

fn type_and_submit(browser: &mut FileBrowser, passphrase: &str) -> SidebarDeviceActionRequest {
    drop(browser.update(Message::EncryptedUnlock(
        EncryptedUnlockMessage::PassphraseChanged(Passphrase::new(passphrase.to_owned())),
    )));
    drop(browser.update(Message::EncryptedUnlock(EncryptedUnlockMessage::Submitted)));
    browser
        .sidebar_devices
        .pending_action
        .clone()
        .expect("submitting marks the drive busy")
}

#[test]
fn a_locked_drive_without_a_saved_password_opens_the_unlock_dialog() {
    let mut browser = browser_with_locked_drive();
    open_unlock_dialog(&mut browser);

    let unlock = browser.encrypted_unlock.as_ref().expect("dialog open");
    assert_eq!(unlock.device(), &luks_id());
    assert!(!unlock.remembers());
    assert!(browser.sidebar_devices.pending_action.is_none());
}

#[test]
fn a_wrong_password_keeps_the_dialog_and_a_right_one_opens_the_drive() {
    let mut browser = browser_with_locked_drive();
    open_unlock_dialog(&mut browser);
    drop(browser.update(Message::EncryptedUnlock(
        EncryptedUnlockMessage::RememberToggled(true),
    )));

    let request = type_and_submit(&mut browser, "wrong");
    assert!(browser
        .encrypted_unlock
        .as_ref()
        .is_some_and(|unlock| unlock.is_unlocking()));
    drop(
        browser.update(Message::EncryptedUnlock(EncryptedUnlockMessage::Finished(
            request,
            Err("No key available with this passphrase".to_owned()),
        ))),
    );
    let unlock = browser
        .encrypted_unlock
        .as_ref()
        .expect("dialog stays open");
    assert_eq!(
        unlock.problem(),
        Some("No key available with this passphrase")
    );
    assert!(unlock.remembers(), "the checkbox survives a failed attempt");
    assert!(browser.sidebar_devices.pending_action.is_none());

    let request = type_and_submit(&mut browser, "right");
    let mount = PathBuf::from("/run/media/user/Backup");
    drop(
        browser.update(Message::EncryptedUnlock(EncryptedUnlockMessage::Finished(
            request,
            Ok(UnlockedStorageDevice {
                mount_path: Some(mount.clone()),
                retention_failure: None,
            }),
        ))),
    );
    assert!(browser.encrypted_unlock.is_none());
    assert_eq!(browser.tab().current_directory(), Some(mount.as_path()));
}

#[test]
fn closing_the_dialog_while_unlocking_does_not_open_the_drive_afterwards() {
    let mut browser = browser_with_locked_drive();
    open_unlock_dialog(&mut browser);
    let request = type_and_submit(&mut browser, "secret");
    let before = browser.tab().current_directory().map(PathBuf::from);

    drop(browser.update(Message::DismissFloating));
    assert!(browser.encrypted_unlock.is_none());
    drop(
        browser.update(Message::EncryptedUnlock(EncryptedUnlockMessage::Finished(
            request,
            Ok(UnlockedStorageDevice {
                mount_path: Some(PathBuf::from("/run/media/user/Backup")),
                retention_failure: None,
            }),
        ))),
    );

    assert_eq!(browser.tab().current_directory().map(PathBuf::from), before);
    assert!(browser.sidebar_devices.pending_action.is_none());
}

#[test]
fn the_unlock_attempt_carries_the_remember_choice() {
    let mut unlock = bennu_sidebar::EncryptedUnlock::new(
        browser_with_locked_drive()
            .sidebar_devices
            .device(&luks_id())
            .expect("listed"),
    );
    unlock.set_passphrase(Passphrase::new("secret".to_owned()));
    unlock.set_retention(PassphraseRetention::Remember);

    assert_eq!(
        unlock.submit().map(|attempt| attempt.retention),
        Some(PassphraseRetention::Remember)
    );
}
