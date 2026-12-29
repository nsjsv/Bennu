use std::path::PathBuf;

use bennu_sidebar::{Passphrase, SidebarDeviceActionOutcome};
use desktop_linux::{
    PassphraseRetention, StorageDevice, StorageDeviceAccess, StorageDeviceId,
    StorageDeviceMountState, StorageDeviceSnapshot, UnlockedStorageDevice,
};

use super::*;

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
fn open_unlock_dialog(browser: &mut FileBrowser) {
    drop(browser.update(Message::SidebarDevicePressed(luks_id())));
    assert!(browser.sidebar_devices.is_action_pending(&luks_id()));
    drop(browser.update(Message::SidebarDeviceActionFinished(
        luks_id(),
        Ok(SidebarDeviceActionOutcome::NeedsPassphrase {
            saved_passphrase_problem: None,
        }),
    )));
    assert!(!browser.sidebar_devices.is_action_pending(&luks_id()));
}

fn type_and_submit(browser: &mut FileBrowser, passphrase: &str) {
    drop(browser.update(Message::EncryptedUnlock(
        EncryptedUnlockMessage::PassphraseChanged(Passphrase::new(passphrase.to_owned())),
    )));
    drop(browser.update(Message::EncryptedUnlock(EncryptedUnlockMessage::Submitted)));
    assert!(browser.sidebar_devices.is_action_pending(&luks_id()));
}

#[test]
fn a_locked_drive_without_a_saved_password_opens_the_unlock_dialog() {
    let mut browser = browser_with_locked_drive();
    open_unlock_dialog(&mut browser);

    let unlock = browser.encrypted_unlock.as_ref().expect("dialog open");
    assert_eq!(unlock.device(), &luks_id());
    assert!(!unlock.remembers());
}

#[test]
fn cancelling_the_system_password_prompt_says_nothing_and_an_ejected_stick_says_so() {
    let mut browser = browser_with_locked_drive();
    let finished = |outcome| Message::SidebarDeviceActionFinished(luks_id(), Ok(outcome));

    drop(browser.update(finished(SidebarDeviceActionOutcome::Dismissed)));
    assert!(browser.global_error_notification.is_none());

    let text = "“Backup” can be unplugged now".to_owned();
    drop(browser.update(finished(SidebarDeviceActionOutcome::Removed(text.clone()))));
    assert_eq!(browser.action_hint.map(|hint| hint.text), Some(text));
}

#[test]
fn a_wrong_password_keeps_the_dialog_and_a_right_one_opens_the_drive() {
    let mut browser = browser_with_locked_drive();
    open_unlock_dialog(&mut browser);
    drop(browser.update(Message::EncryptedUnlock(
        EncryptedUnlockMessage::RememberToggled(true),
    )));

    type_and_submit(&mut browser, "wrong");
    assert!(browser
        .encrypted_unlock
        .as_ref()
        .is_some_and(|unlock| unlock.is_unlocking()));
    drop(
        browser.update(Message::EncryptedUnlock(EncryptedUnlockMessage::Finished(
            luks_id(),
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
    assert!(!browser.sidebar_devices.is_action_pending(&luks_id()));

    type_and_submit(&mut browser, "right");
    let mount = PathBuf::from("/run/media/user/Backup");
    drop(
        browser.update(Message::EncryptedUnlock(EncryptedUnlockMessage::Finished(
            luks_id(),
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
    type_and_submit(&mut browser, "secret");
    let before = browser.tab().current_directory().map(PathBuf::from);

    drop(browser.update(Message::DismissFloating));
    assert!(browser.encrypted_unlock.is_none());
    drop(
        browser.update(Message::EncryptedUnlock(EncryptedUnlockMessage::Finished(
            luks_id(),
            Ok(UnlockedStorageDevice {
                mount_path: Some(PathBuf::from("/run/media/user/Backup")),
                retention_failure: None,
            }),
        ))),
    );

    assert_eq!(browser.tab().current_directory().map(PathBuf::from), before);
    assert!(!browser.sidebar_devices.is_action_pending(&luks_id()));
}

#[test]
fn the_unlock_attempt_carries_the_remember_choice() {
    let mut unlock = bennu_sidebar::EncryptedUnlock::new(
        browser_with_locked_drive()
            .sidebar_devices
            .device(&luks_id())
            .expect("listed"),
        None,
    );
    unlock.set_passphrase(Passphrase::new("secret".to_owned()));
    unlock.set_retention(PassphraseRetention::Remember);

    assert_eq!(
        unlock.submit().map(|attempt| attempt.retention),
        Some(PassphraseRetention::Remember)
    );
}
