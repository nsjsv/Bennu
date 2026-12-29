use std::collections::HashSet;
use std::path::Path;

use desktop_linux::{StorageDeviceId, StorageDeviceProviderFailure, StorageDeviceSnapshot};

// 纯搬移：SidebarDeviceEntry/SidebarDeviceAction（含 available_actions 与
// 最长前缀选中判定）已下沉 bennu-sidebar（portal 侧栏与主程序共用）；
// re-export 维持 crate::sidebar_devices::* 既有路径。
pub(crate) use bennu_sidebar::{selected_sidebar_device, SidebarDeviceAction, SidebarDeviceEntry};

/// 设备列表只在有变化时重新加载，没有下一次轮询来补漏：加载途中又来的变化
/// 不能丢，只能记下来，等这次跑完立刻再跑一次。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum DeviceListLoad {
    #[default]
    Idle,
    Running,
    RunningStale,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct SidebarDeviceState {
    pub(crate) devices: Vec<SidebarDeviceEntry>,
    pub(crate) provider_failures: Vec<StorageDeviceProviderFailure>,
    load: DeviceListLoad,
    /// 正在挂上、卸下、解锁的设备。
    pending_actions: HashSet<StorageDeviceId>,
}

impl SidebarDeviceState {
    pub(crate) fn loading() -> Self {
        Self {
            load: DeviceListLoad::Running,
            ..Self::default()
        }
    }

    pub(crate) fn is_loading(&self) -> bool {
        self.load != DeviceListLoad::Idle
    }

    /// 返回 true 表示加载途中又有变化，调用方要马上再加载一次。
    pub(crate) fn accept_loaded(&mut self, snapshot: StorageDeviceSnapshot) -> bool {
        self.devices = snapshot
            .devices
            .into_iter()
            .map(SidebarDeviceEntry::from_storage_device)
            .collect();
        self.provider_failures = snapshot.provider_failures;
        let reload = self.load == DeviceListLoad::RunningStale;
        self.load = if reload {
            DeviceListLoad::Running
        } else {
            DeviceListLoad::Idle
        };
        reload
    }

    /// 返回 true 表示调用方要发起加载；已有加载在跑时只记下「跑完再来一次」。
    pub(crate) fn begin_refresh(&mut self) -> bool {
        match self.load {
            DeviceListLoad::Idle => {
                self.load = DeviceListLoad::Running;
                true
            }
            DeviceListLoad::Running | DeviceListLoad::RunningStale => {
                self.load = DeviceListLoad::RunningStale;
                false
            }
        }
    }

    pub(crate) fn device(&self, id: &StorageDeviceId) -> Option<&SidebarDeviceEntry> {
        self.devices.iter().find(|device| &device.id == id)
    }

    pub(crate) fn selected_device_id(&self, current_dir: &Path) -> Option<&StorageDeviceId> {
        selected_sidebar_device(&self.devices, current_dir).map(|device| &device.id)
    }

    /// 这个设备上开始做一件事；已经在做别的、设备不在了是 `None`。
    pub(crate) fn begin_action(&mut self, id: &StorageDeviceId) -> Option<SidebarDeviceEntry> {
        let device = self.device(id)?.clone();
        self.pending_actions.insert(id.clone()).then_some(device)
    }

    pub(crate) fn finish_action(&mut self, id: &StorageDeviceId) {
        self.pending_actions.remove(id);
    }

    pub(crate) fn is_action_pending(&self, id: &StorageDeviceId) -> bool {
        self.pending_actions.contains(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use desktop_linux::{StorageDevice, StorageDeviceAccess, StorageDeviceMountState};
    use std::path::PathBuf;

    fn unmounted_disk() -> StorageDevice {
        StorageDevice {
            id: StorageDeviceId::new("disk"),
            uuid: None,
            label: "Disk".to_owned(),
            device_path: Some(PathBuf::from("/dev/sdb1")),
            filesystem_type: "vfat".to_owned(),
            size_bytes: 8,
            mount_state: StorageDeviceMountState::Unmounted,
            access: StorageDeviceAccess::LocalFilesystem,
            is_removable: true,
            can_mount: true,
            can_unmount: false,
            can_eject: false,
            can_power_off: false,
            removal: None,
        }
    }

    /// 一个 U 盘在慢慢写回、弹出时，别的盘照样能点。
    #[test]
    fn devices_are_busy_one_by_one() {
        let mut state = SidebarDeviceState::default();
        let [stick, disk] = ["stick", "disk"].map(StorageDeviceId::new);
        state.devices = [&stick, &disk]
            .map(|id| SidebarDeviceEntry {
                id: id.clone(),
                ..SidebarDeviceEntry::from_storage_device(unmounted_disk())
            })
            .into();

        assert!(state.begin_action(&stick).is_some());
        assert!(state.begin_action(&stick).is_none(), "it is already busy");
        assert!(state.begin_action(&disk).is_some());

        state.finish_action(&stick);
        assert!(!state.is_action_pending(&stick) && state.is_action_pending(&disk));
    }

    #[test]
    fn change_during_a_load_triggers_exactly_one_more_load() {
        let mut state = SidebarDeviceState::loading();
        assert!(!state.begin_refresh());
        assert!(!state.begin_refresh());

        assert!(state.accept_loaded(StorageDeviceSnapshot::default()));
        assert!(state.is_loading());
        assert!(!state.accept_loaded(StorageDeviceSnapshot::default()));
        assert!(!state.is_loading());
        assert!(state.begin_refresh());
    }

    #[test]
    fn partial_provider_failure_keeps_devices_and_failure() {
        let storage = StorageDeviceSnapshot {
            devices: vec![unmounted_disk()],
            provider_failures: vec![StorageDeviceProviderFailure {
                provider: desktop_linux::StorageDeviceProvider::Gvfs,
                message: "gvfs backend unavailable".to_owned(),
            }],
        };
        let mut state = SidebarDeviceState::default();

        state.accept_loaded(storage);

        assert_eq!(state.devices.len(), 1);
        assert_eq!(state.provider_failures.len(), 1);
    }
}
