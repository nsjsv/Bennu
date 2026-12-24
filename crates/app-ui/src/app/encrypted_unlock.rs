//! 解锁加密分区的框：输密码、勾「记住密码」、提交后等结果。框的状态在 bennu-sidebar（文件选择器共用），
//! 这里只接主程序的消息、命令和打开挂载点。

use bennu_sidebar::Passphrase;
use desktop_linux::{PassphraseRetention, UnlockedStorageDevice};
use crate::task::Task;

use super::sidebar_devices::unlocked_without_filesystem_text;
use super::FileBrowser;
use crate::commands::encrypted_unlock_command;
use crate::model::{Message, NavigationMode};
use crate::sidebar_devices::SidebarDeviceActionRequest;

#[derive(Debug, Clone)]
pub(crate) enum EncryptedUnlockMessage {
    PassphraseChanged(Passphrase),
    RememberToggled(bool),
    Submitted,
    Finished(
        SidebarDeviceActionRequest,
        Result<UnlockedStorageDevice, String>,
    ),
}

impl FileBrowser {
    pub(super) fn handle_encrypted_unlock_message(
        &mut self,
        message: EncryptedUnlockMessage,
    ) -> Task<Message> {
        match message {
            EncryptedUnlockMessage::PassphraseChanged(passphrase) => {
                if let Some(unlock) = &mut self.encrypted_unlock {
                    unlock.set_passphrase(passphrase);
                }
                Task::none()
            }
            EncryptedUnlockMessage::RememberToggled(remember) => {
                if let Some(unlock) = &mut self.encrypted_unlock {
                    unlock.set_retention(if remember {
                        PassphraseRetention::Remember
                    } else {
                        PassphraseRetention::Forget
                    });
                }
                Task::none()
            }
            EncryptedUnlockMessage::Submitted => self.submit_encrypted_unlock(),
            EncryptedUnlockMessage::Finished(request, outcome) => {
                self.accept_encrypted_unlock_finished(request, outcome)
            }
        }
    }

    fn submit_encrypted_unlock(&mut self) -> Task<Message> {
        let Some(unlock) = &mut self.encrypted_unlock else {
            return Task::none();
        };
        if !unlock.can_submit() {
            return Task::none();
        }
        // 侧栏那一行显示「处理中」，期间这台设备上的别的动作都不接。
        let Some(request) = self.sidebar_devices.begin_action(unlock.device().clone()) else {
            return Task::none();
        };
        let Some(attempt) = unlock.submit() else {
            return Task::none();
        };
        encrypted_unlock_command(request, attempt)
    }

    fn accept_encrypted_unlock_finished(
        &mut self,
        request: SidebarDeviceActionRequest,
        outcome: Result<UnlockedStorageDevice, String>,
    ) -> Task<Message> {
        self.sidebar_devices.accept_action_finished(&request);
        let refresh_command = self.refresh_sidebar_devices();
        // 解锁途中关了框：盘照样解开了，只是不再替用户打开它，失败也不再提。
        let dialog_is_waiting = self
            .encrypted_unlock
            .as_ref()
            .is_some_and(|unlock| unlock.device() == &request.id && unlock.is_unlocking());
        if !dialog_is_waiting {
            return refresh_command;
        }
        let unlocked = match outcome {
            Ok(unlocked) => unlocked,
            Err(reason) => {
                if let Some(unlock) = &mut self.encrypted_unlock {
                    unlock.fail(reason);
                }
                return refresh_command;
            }
        };
        self.encrypted_unlock = None;
        if let Some(reason) = unlocked.retention_failure {
            self.show_global_error(tr!("The password was not saved: %1", reason));
        }
        match unlocked.mount_path {
            Some(path) => Task::batch([
                refresh_command,
                self.navigate_to(path, NavigationMode::RecordHistory),
            ]),
            None => {
                if let Some(device) = self.sidebar_devices.device(&request.id).cloned() {
                    self.show_global_error(unlocked_without_filesystem_text(&device));
                }
                refresh_command
            }
        }
    }
}

#[cfg(test)]
#[path = "encrypted_unlock_tests.rs"]
mod tests;
