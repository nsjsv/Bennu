//! 侧栏设备动作的执行：主程序和文件选择器共用，结果里带「要输密码」，界面据此开解锁框；没做成时给人看的
//! 话也在这里写好。

use std::path::PathBuf;

use bennu_localization::tr;
use desktop_linux::{
    eject_or_power_off_storage_device, mount_storage_device, unlock_storage_device,
    unlock_storage_device_with_saved_passphrase, unmount_storage_device, SavedPassphraseUnlock,
    StorageDeviceError, StorageDeviceId, StorageDeviceRemoval, UnlockedStorageDevice,
};

use crate::encrypted_unlock::UnlockAttempt;
use crate::entries::{SidebarDeviceAction, SidebarDeviceEntry};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidebarDeviceActionOutcome {
    /// 挂载、解锁好了：打开这里。
    Opened(PathBuf),
    Unmounted,
    /// 弹出、断电做完了，附给人看的一句。
    Removed(String),
    /// 系统问密码时用户取消了：不是出错，什么都不用说。
    Dismissed,
    /// 锁着，要输密码；没能用上钥匙串里存的密码时附一句为什么。
    NeedsPassphrase {
        saved_passphrase_problem: Option<String>,
    },
    /// 解锁了，但里面没有能直接挂载的文件系统（LVM 等）。
    UnlockedWithoutFilesystem,
}

pub async fn perform_sidebar_device_action(
    device: SidebarDeviceEntry,
    action: SidebarDeviceAction,
) -> Result<SidebarDeviceActionOutcome, String> {
    let id = device.id.clone();
    let outcome = match action {
        SidebarDeviceAction::Unlock => unlock_with_saved_passphrase(id).await,
        // 列表读完到点击之间被别处锁上了：和点锁着的盘一样走解锁。
        SidebarDeviceAction::Mount => match mount_storage_device(id.clone()).await {
            Err(StorageDeviceError::Locked) => unlock_with_saved_passphrase(id).await,
            mounted => mounted.map(SidebarDeviceActionOutcome::Opened),
        },
        SidebarDeviceAction::Unmount => unmount_storage_device(id)
            .await
            .map(|()| SidebarDeviceActionOutcome::Unmounted),
        SidebarDeviceAction::Eject => eject_or_power_off_storage_device(id)
            .await
            .map(|()| SidebarDeviceActionOutcome::Removed(removed_text(&device))),
    };
    match outcome {
        Err(StorageDeviceError::Dismissed) => Ok(SidebarDeviceActionOutcome::Dismissed),
        outcome => outcome.map_err(|error| failure_text(action, &device.label, &error)),
    }
}

async fn unlock_with_saved_passphrase(
    id: StorageDeviceId,
) -> Result<SidebarDeviceActionOutcome, StorageDeviceError> {
    Ok(
        match unlock_storage_device_with_saved_passphrase(id).await? {
            SavedPassphraseUnlock::NotSaved => SidebarDeviceActionOutcome::NeedsPassphrase {
                saved_passphrase_problem: None,
            },
            SavedPassphraseUnlock::Rejected(reason) => {
                SidebarDeviceActionOutcome::NeedsPassphrase {
                    saved_passphrase_problem: Some(tr!(
                        "The saved password did not work: %1",
                        unlock_refusal_text(&reason)
                    )),
                }
            }
            SavedPassphraseUnlock::KeyringUnavailable(reason) => {
                SidebarDeviceActionOutcome::NeedsPassphrase {
                    saved_passphrase_problem: Some(tr!(
                        "Could not look for a saved password: %1",
                        reason
                    )),
                }
            }
            SavedPassphraseUnlock::Unlocked(Some(path)) => SidebarDeviceActionOutcome::Opened(path),
            SavedPassphraseUnlock::Unlocked(None) => {
                SidebarDeviceActionOutcome::UnlockedWithoutFilesystem
            }
        },
    )
}

fn removed_text(device: &SidebarDeviceEntry) -> String {
    match device.removal {
        Some(StorageDeviceRemoval::SafelyRemove) => {
            tr!("“%1” can be unplugged now", device.label)
        }
        Some(StorageDeviceRemoval::Eject) | None => tr!("“%1” has been ejected", device.label),
    }
}

fn failure_text(action: SidebarDeviceAction, label: &str, error: &StorageDeviceError) -> String {
    let reason = reason_text(error);
    match action {
        SidebarDeviceAction::Unlock => tr!("Could not unlock “%1”: %2", label, reason),
        SidebarDeviceAction::Mount => tr!("Could not mount “%1”: %2", label, reason),
        SidebarDeviceAction::Unmount => tr!("Could not unmount “%1”: %2", label, reason),
        SidebarDeviceAction::Eject => tr!("Could not eject “%1”: %2", label, reason),
    }
}

fn reason_text(error: &StorageDeviceError) -> String {
    match error {
        StorageDeviceError::Busy { programs } if programs.is_empty() => {
            tr!("a program is using it")
        }
        StorageDeviceError::Busy { programs } => {
            tr!("in use by %1", programs.join(&tr!(", ")))
        }
        StorageDeviceError::Dismissed | StorageDeviceError::NotAuthorized => {
            tr!("the system did not allow it")
        }
        StorageDeviceError::Unlock(message) => unlock_refusal_text(message),
        error => error.to_string(),
    }
}

/// UDisks 没有「密码不对」这种错误，只写在话里。
fn unlock_refusal_text(message: &str) -> String {
    match message.contains("Incorrect passphrase") {
        true => tr!("Incorrect password. Try again."),
        false => message.to_owned(),
    }
}

/// 解锁框提交的一次解锁。
pub async fn unlock_sidebar_device(
    attempt: UnlockAttempt,
) -> Result<UnlockedStorageDevice, String> {
    unlock_storage_device(
        attempt.device,
        attempt.passphrase.as_str().to_owned(),
        attempt.retention,
    )
    .await
    .map_err(|error| reason_text(&error))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_busy_device_names_the_programs_that_keep_it() {
        let busy = |programs: &[&str]| StorageDeviceError::Busy {
            programs: programs.iter().map(|name| name.to_string()).collect(),
        };
        let text = |error| failure_text(SidebarDeviceAction::Eject, "KINGSTON", &error);
        assert_eq!(
            text(busy(&["fish", "mpv"])),
            "Could not eject “KINGSTON”: in use by fish, mpv"
        );
        assert_eq!(
            text(busy(&[])),
            "Could not eject “KINGSTON”: a program is using it"
        );
    }
}
