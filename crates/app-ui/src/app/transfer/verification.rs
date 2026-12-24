//! 已验证的设备：用户对照过两边的图标或字、确认是那台。按证书指纹记，指纹变了就不算。

use local_send::{DeviceInfo, Verification};

use super::super::FileBrowser;
use super::IncomingStep;
use crate::model::Message;
use crate::task::Task;

/// 每组几个字、每行几组：拼接的两个指纹正好四行，前两行是一台的，后两行是另一台的。
const GROUP_CHARS: usize = 4;
const GROUPS_PER_LINE: usize = 8;

/// 拿什么对照。图标一眼看得出，先显示它；对方的旧版本只有字。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(crate) enum VerificationLook {
    #[default]
    Icons,
    Text,
}

impl VerificationLook {
    pub(crate) const ALL: [Self; 2] = [Self::Icons, Self::Text];
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VerifiedTransferDevice {
    pub(crate) fingerprint: String,
    /// 验证时它自报的名字：同名却换了指纹时要明说。
    pub(crate) alias: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SenderTrust {
    Verified,
    NotVerified,
    /// 有同名的验证过，指纹不是这个。
    FingerprintChanged,
    /// 没开加密：指纹只是对方自报的。
    Unverifiable,
}

/// 对照用的字分组、分行显示（内容和不分组时一样）。
pub(crate) fn verification_lines(text: &str) -> Vec<String> {
    let characters: Vec<char> = text.chars().collect();
    characters
        .chunks(GROUP_CHARS * GROUPS_PER_LINE)
        .map(|line| {
            line.chunks(GROUP_CHARS)
                .map(|group| group.iter().collect::<String>())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect()
}

impl FileBrowser {
    pub(crate) fn sender_trust(&self, device: &DeviceInfo) -> SenderTrust {
        let verified = &self.user_config.transfer_verified_devices;
        if device.is_certified()
            && verified
                .iter()
                .any(|known| known.fingerprint == device.fingerprint)
        {
            SenderTrust::Verified
        } else if verified
            .iter()
            .any(|known| known.alias == device.alias && known.fingerprint != device.fingerprint)
        {
            SenderTrust::FingerprintChanged
        } else if device.is_certified() {
            SenderTrust::NotVerified
        } else {
            SenderTrust::Unverifiable
        }
    }

    /// 本机和这台设备对照的图标和字（发送时给发的一方看）。
    pub(crate) fn verification_with(&self, device: &DeviceInfo) -> Option<Verification> {
        self.transfer_runtime
            .as_ref()
            .and_then(|runtime| runtime.handle.verification(device))
    }

    pub(super) fn toggle_send_verification(&mut self, fingerprint: String) {
        self.send_verification_shown = match self.send_verification_shown.take() {
            Some(shown) if shown == fingerprint => None,
            _ => Some(fingerprint),
        };
    }

    pub(super) fn select_incoming_step(&mut self, step: IncomingStep) {
        if let Some(incoming) = self.incoming_transfers.front_mut() {
            incoming.step = step;
        }
    }

    /// 「一致，接收」：记下这台设备，再照常放行。请求已经没了时什么都不记。
    pub(super) fn accept_verified_transfer(&mut self, session_id: &str) -> Task<Message> {
        let Some(at) = self.incoming_transfer_at(session_id) else {
            return Task::none();
        };
        let device = &self.incoming_transfers[at].device;
        let record = VerifiedTransferDevice {
            fingerprint: device.fingerprint.clone(),
            alias: device.alias.clone(),
        };
        let verified = &mut self.user_config.transfer_verified_devices;
        verified.retain(|known| known.fingerprint != record.fingerprint);
        verified.push(record);
        let persist = self.persist_user_preferences_command();
        Task::batch([persist, self.confirm_incoming_transfer(session_id, true)])
    }

    pub(super) fn forget_verified_device(&mut self, fingerprint: &str) -> Task<Message> {
        self.user_config
            .transfer_verified_devices
            .retain(|known| known.fingerprint != fingerprint);
        self.persist_user_preferences_command()
    }
}
