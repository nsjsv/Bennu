//! 设备列表怎么找：有窗口在显示设备时服务才主动找（看列表的凭据由订阅拿着，见
//! `transfer_service`）。手动刷新时箭头一直转到这一轮找完，不然用户以为没点中会狂点；
//! 点一台设备又没东西可发时只连它这一台，比找一整轮快得多。
//!
//! 刷新、检测的结果按服务的代对号：服务重启后旧服务回来的结果作废。

use std::collections::HashSet;

use crate::task::Task;
use local_send::DeviceInfo;

use super::super::FileBrowser;
use super::{LocalSendPage, TransferMessage};
use crate::model::Message;

/// 跟着服务的那一代（`LocalSendRuntime`）走。
#[derive(Debug, Default)]
pub(crate) struct DeviceSearch {
    /// 手动刷新的这一轮还没找完。
    refreshing: bool,
    /// 正在单独检测的设备（证书指纹）。
    checking: HashSet<String>,
}

impl FileBrowser {
    /// 设备列表正显示在某个窗口里：只有这时服务才主动找设备。
    pub(crate) fn shows_device_list(&self) -> bool {
        self.transfer_session.is_some()
            || (self.local_send.is_some() && self.local_send_page == LocalSendPage::Devices)
    }

    /// 刷新按钮：清空列表，服务立刻找一轮整的；箭头转着时按钮点不了。
    pub(super) fn refresh_devices(&mut self) -> Task<Message> {
        let Some(runtime) = self
            .transfer_runtime
            .as_mut()
            .filter(|runtime| !runtime.search.refreshing)
        else {
            return Task::none();
        };
        runtime.search.refreshing = true;
        runtime.devices.clear();
        let generation = runtime.generation;
        Task::perform(runtime.handle.refresh_devices(), move |()| {
            Message::Transfer(TransferMessage::DevicesRefreshed(generation))
        })
    }

    pub(super) fn accept_devices_refreshed(&mut self, generation: u64) {
        if let Some(runtime) = self
            .transfer_runtime
            .as_mut()
            .filter(|runtime| runtime.generation == generation)
        {
            runtime.search.refreshing = false;
        }
    }

    /// 只连这一台：连上了它留在（或回到）列表里，连不上服务会把它拿掉（`DeviceLost`），
    /// 收藏就变成不在线。正在测的再点不重复连。
    pub(super) fn check_device(&mut self, device: DeviceInfo) -> Task<Message> {
        let Some(runtime) = self.transfer_runtime.as_mut() else {
            return Task::none();
        };
        if !runtime.search.checking.insert(device.fingerprint.clone()) {
            return Task::none();
        }
        let generation = runtime.generation;
        let fingerprint = device.fingerprint.clone();
        Task::perform(runtime.handle.check_device(&device), move |()| {
            Message::Transfer(TransferMessage::DeviceChecked {
                generation,
                fingerprint,
            })
        })
    }

    pub(super) fn accept_device_checked(&mut self, generation: u64, fingerprint: &str) {
        if let Some(runtime) = self
            .transfer_runtime
            .as_mut()
            .filter(|runtime| runtime.generation == generation)
        {
            runtime.search.checking.remove(fingerprint);
        }
    }

    pub(crate) fn is_checking_device(&self, fingerprint: &str) -> bool {
        self.transfer_runtime
            .as_ref()
            .is_some_and(|runtime| runtime.search.checking.contains(fingerprint))
    }

    /// 手动刷新的这一轮还没找完：刷新的箭头一直转、点不了。
    pub(crate) fn devices_refreshing(&self) -> bool {
        self.transfer_runtime
            .as_ref()
            .is_some_and(|runtime| runtime.search.refreshing)
    }
}
