//! 侧栏设备动作的执行：主程序和文件选择器共用，结果里带「要输密码」，界面据此开解锁框。

use std::path::PathBuf;

use desktop_linux::{
    eject_or_power_off_storage_device, mount_storage_device, unlock_storage_device,
    unlock_storage_device_with_saved_passphrase, unmount_storage_device, SavedPassphraseUnlock,
    StorageDeviceError, StorageDeviceId, UnlockedStorageDevice,
};

use crate::encrypted_unlock::UnlockAttempt;
use crate::entries::SidebarDeviceAction;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidebarDeviceActionOutcome {
    /// 挂载、解锁好了：打开这里。
    Opened(PathBuf),
    /// 卸载、弹出做完了。
    Done,
    /// 锁着，要输密码；钥匙串里存的密码解不开时附原因。
    NeedsPassphrase {
        saved_passphrase_problem: Option<String>,
    },
    /// 解锁了，但里面没有能直接挂载的文件系统（LVM 等）。
    UnlockedWithoutFilesystem,
}

pub async fn perform_sidebar_device_action(
    id: StorageDeviceId,
    action: SidebarDeviceAction,
) -> Result<SidebarDeviceActionOutcome, String> {
    match action {
        SidebarDeviceAction::Unlock => unlock_with_saved_passphrase(id).await,
        // 列表读完到点击之间被别处锁上了：和点锁着的盘一样走解锁。
        SidebarDeviceAction::Mount => match mount_storage_device(id.clone()).await {
            Ok(path) => Ok(SidebarDeviceActionOutcome::Opened(path)),
            Err(StorageDeviceError::Locked) => unlock_with_saved_passphrase(id).await,
            Err(error) => Err(error.to_string()),
        },
        SidebarDeviceAction::Unmount => unmount_storage_device(id)
            .await
            .map(|()| SidebarDeviceActionOutcome::Done)
            .map_err(|error| error.to_string()),
        SidebarDeviceAction::Eject => eject_or_power_off_storage_device(id)
            .await
            .map(|()| SidebarDeviceActionOutcome::Done)
            .map_err(|error| error.to_string()),
    }
}

async fn unlock_with_saved_passphrase(
    id: StorageDeviceId,
) -> Result<SidebarDeviceActionOutcome, String> {
    match unlock_storage_device_with_saved_passphrase(id).await {
        Ok(SavedPassphraseUnlock::NotSaved) => Ok(SidebarDeviceActionOutcome::NeedsPassphrase {
            saved_passphrase_problem: None,
        }),
        Ok(SavedPassphraseUnlock::Rejected(reason)) => {
            Ok(SidebarDeviceActionOutcome::NeedsPassphrase {
                saved_passphrase_problem: Some(reason),
            })
        }
        Ok(SavedPassphraseUnlock::Unlocked(Some(path))) => {
            Ok(SidebarDeviceActionOutcome::Opened(path))
        }
        Ok(SavedPassphraseUnlock::Unlocked(None)) => {
            Ok(SidebarDeviceActionOutcome::UnlockedWithoutFilesystem)
        }
        Err(error) => Err(error.to_string()),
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
    .map_err(|error| error.to_string())
}
