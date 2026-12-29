use crate::task::Task;
use bennu_sidebar::{perform_sidebar_device_action, unlock_sidebar_device, UnlockAttempt};
use desktop_linux::{load_storage_devices, StorageDeviceSnapshot};

use crate::app::encrypted_unlock::EncryptedUnlockMessage;
use crate::model::Message;
use crate::sidebar_devices::{SidebarDeviceAction, SidebarDeviceEntry};

pub(crate) fn sidebar_devices_command() -> Task<Message> {
    Task::perform(load_sidebar_devices(), Message::SidebarDevicesLoaded)
}

pub(crate) fn sidebar_device_action_command(
    device: SidebarDeviceEntry,
    action: SidebarDeviceAction,
) -> Task<Message> {
    let id = device.id.clone();
    Task::perform(
        perform_sidebar_device_action(device, action),
        move |outcome| Message::SidebarDeviceActionFinished(id, outcome),
    )
}

async fn load_sidebar_devices() -> StorageDeviceSnapshot {
    load_storage_devices().await
}

/// 解锁框提交的一次解锁。
pub(crate) fn encrypted_unlock_command(attempt: UnlockAttempt) -> Task<Message> {
    let id = attempt.device.clone();
    Task::perform(unlock_sidebar_device(attempt), move |outcome| {
        Message::EncryptedUnlock(EncryptedUnlockMessage::Finished(id, outcome))
    })
}
