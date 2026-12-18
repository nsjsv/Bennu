use crate::task::Task;
use bennu_sidebar::{perform_sidebar_device_action, unlock_sidebar_device, UnlockAttempt};
use desktop_linux::{load_storage_devices, StorageDeviceSnapshot};

use crate::app::encrypted_unlock::EncryptedUnlockMessage;
use crate::model::Message;
use crate::sidebar_devices::{SidebarDeviceAction, SidebarDeviceActionRequest};

pub(crate) fn sidebar_devices_command() -> Task<Message> {
    Task::perform(load_sidebar_devices(), Message::SidebarDevicesLoaded)
}

pub(crate) fn sidebar_device_action_command(
    request: SidebarDeviceActionRequest,
    action: SidebarDeviceAction,
) -> Task<Message> {
    let task_request = request.clone();
    Task::perform(
        perform_sidebar_device_action(request.id.clone(), action),
        move |outcome| Message::SidebarDeviceActionFinished(task_request, action, outcome),
    )
}

async fn load_sidebar_devices() -> StorageDeviceSnapshot {
    load_storage_devices().await
}

/// 解锁框提交的一次解锁；`request` 让侧栏那一行在解锁时显示「处理中」。
pub(crate) fn encrypted_unlock_command(
    request: SidebarDeviceActionRequest,
    attempt: UnlockAttempt,
) -> Task<Message> {
    Task::perform(unlock_sidebar_device(attempt), move |outcome| {
        Message::EncryptedUnlock(EncryptedUnlockMessage::Finished(request, outcome))
    })
}
