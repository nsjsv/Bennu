//! 解锁加密分区的会话：主程序和文件选择器各自用自己的弹窗外框套这个状态。
//!
//! 先试钥匙串里存的密码（宿主发起，结果回来再决定开不开框）；开了框就是：输密码、勾不勾
//! 「记住密码」、提交后等结果，失败时框不关、显示原因。

use std::fmt;

use bennu_localization::tr;
use desktop_linux::{PassphraseRetention, StorageDeviceId};

use crate::entries::SidebarDeviceEntry;

/// 输入中的密码。`Debug` 不打印内容：消息会进日志。
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Passphrase(String);

impl Passphrase {
    pub fn new(text: String) -> Self {
        Self(text)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Passphrase {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Passphrase(..)")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnlockPhase {
    Editing,
    Unlocking,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncryptedUnlock {
    device: StorageDeviceId,
    label: String,
    passphrase: Passphrase,
    retention: PassphraseRetention,
    phase: UnlockPhase,
    problem: Option<String>,
}

/// 提交出去的一次解锁。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnlockAttempt {
    pub device: StorageDeviceId,
    pub passphrase: Passphrase,
    pub retention: PassphraseRetention,
}

impl EncryptedUnlock {
    pub fn new(device: &SidebarDeviceEntry) -> Self {
        Self {
            device: device.id.clone(),
            label: device.label.clone(),
            passphrase: Passphrase::default(),
            retention: PassphraseRetention::Forget,
            phase: UnlockPhase::Editing,
            problem: None,
        }
    }

    /// 钥匙串里存的密码解不开时开的框：先说清楚为什么又要输。
    pub fn after_rejected_saved_passphrase(device: &SidebarDeviceEntry, reason: &str) -> Self {
        Self {
            problem: Some(tr!("The saved password did not work: %1", reason)),
            ..Self::new(device)
        }
    }

    pub fn device(&self) -> &StorageDeviceId {
        &self.device
    }

    pub fn title(&self) -> String {
        tr!("Unlock %1", self.label)
    }

    pub fn passphrase(&self) -> &Passphrase {
        &self.passphrase
    }

    pub fn remembers(&self) -> bool {
        self.retention == PassphraseRetention::Remember
    }

    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    pub fn is_unlocking(&self) -> bool {
        self.phase == UnlockPhase::Unlocking
    }

    pub fn can_submit(&self) -> bool {
        self.phase == UnlockPhase::Editing && !self.passphrase.as_str().is_empty()
    }

    pub fn set_passphrase(&mut self, passphrase: Passphrase) {
        if self.phase == UnlockPhase::Editing {
            self.passphrase = passphrase;
            self.problem = None;
        }
    }

    pub fn set_retention(&mut self, retention: PassphraseRetention) {
        if self.phase == UnlockPhase::Editing {
            self.retention = retention;
        }
    }

    /// 能提交就进入「解锁中」，返回这次要做的；空密码、已经在解锁时为 None。
    pub fn submit(&mut self) -> Option<UnlockAttempt> {
        if !self.can_submit() {
            return None;
        }
        self.phase = UnlockPhase::Unlocking;
        self.problem = None;
        Some(UnlockAttempt {
            device: self.device.clone(),
            passphrase: self.passphrase.clone(),
            retention: self.retention,
        })
    }

    /// 解锁失败：框不关，回到可编辑，显示原因。
    pub fn fail(&mut self, reason: String) {
        self.phase = UnlockPhase::Editing;
        self.problem = Some(reason);
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use desktop_linux::StorageDeviceAccess;

    use super::*;

    fn locked_device() -> SidebarDeviceEntry {
        SidebarDeviceEntry {
            id: StorageDeviceId::new("/org/freedesktop/UDisks2/block_devices/sdb1"),
            uuid: None,
            label: "Backup".to_owned(),
            detail: None,
            size_bytes: 1 << 30,
            mount_points: Vec::<PathBuf>::new(),
            access: StorageDeviceAccess::LocalFilesystem,
            locked: true,
            can_mount: true,
            can_unmount: false,
            removal: None,
        }
    }

    #[test]
    fn an_empty_passphrase_cannot_be_submitted() {
        let mut unlock = EncryptedUnlock::new(&locked_device());

        assert_eq!(unlock.submit(), None);
        assert!(!unlock.is_unlocking());
    }

    #[test]
    fn submitting_locks_the_form_until_the_result_and_a_failure_reopens_it() {
        let mut unlock = EncryptedUnlock::new(&locked_device());
        unlock.set_passphrase(Passphrase::new("secret".to_owned()));
        unlock.set_retention(PassphraseRetention::Remember);

        let attempt = unlock.submit().expect("submitted");
        assert_eq!(attempt.passphrase.as_str(), "secret");
        assert_eq!(attempt.retention, PassphraseRetention::Remember);
        assert!(unlock.is_unlocking());
        assert_eq!(unlock.submit(), None, "no second attempt while one runs");
        unlock.set_passphrase(Passphrase::new("changed".to_owned()));
        assert_eq!(unlock.passphrase().as_str(), "secret");

        unlock.fail("No key available with this passphrase".to_owned());
        assert!(!unlock.is_unlocking());
        assert_eq!(
            unlock.problem(),
            Some("No key available with this passphrase")
        );
        unlock.set_passphrase(Passphrase::new("secret2".to_owned()));
        assert_eq!(unlock.problem(), None, "typing again clears the old error");
        assert!(unlock.submit().is_some());
    }

    #[test]
    fn a_rejected_saved_passphrase_explains_why_the_form_opened() {
        let unlock = EncryptedUnlock::after_rejected_saved_passphrase(&locked_device(), "wrong");

        assert!(unlock
            .problem()
            .is_some_and(|problem| problem.contains("wrong")));
        assert!(!unlock.remembers());
    }

    #[test]
    fn the_passphrase_never_shows_in_debug_output() {
        let mut unlock = EncryptedUnlock::new(&locked_device());
        unlock.set_passphrase(Passphrase::new("hunter2".to_owned()));

        assert!(!format!("{unlock:?}").contains("hunter2"));
    }
}
