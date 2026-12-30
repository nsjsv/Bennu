use std::path::PathBuf;

use crate::task::Task;
use desktop_linux::{StorageDeviceId, StorageDeviceSnapshot};

use super::FileBrowser;
use crate::commands::{sidebar_device_action_command, sidebar_devices_command};
use crate::model::{BrowserPaneId, Message, NavigationMode};
use crate::sidebar_devices::{SidebarDeviceAction, SidebarDeviceEntry};
use bennu_sidebar::{EncryptedUnlock, SidebarDeviceActionOutcome, SidebarSection};

impl FileBrowser {
    pub(crate) fn sidebar_device_is_selected(&self, id: &StorageDeviceId) -> bool {
        self.tab()
            .current_directory()
            .and_then(|directory| self.sidebar_devices.selected_device_id(directory))
            .is_some_and(|selected_id| selected_id == id)
    }

    pub(super) fn accept_sidebar_devices(
        &mut self,
        result: StorageDeviceSnapshot,
    ) -> Task<Message> {
        // 有读不出来的设备时，少了的不一定是卸了：不动。
        let whole_list = result.provider_failures.is_empty();
        let mounted_before = self.listed_mounts();
        let reload = match self.sidebar_devices.accept_loaded(result) {
            true => sidebar_devices_command(),
            false => Task::none(),
        };
        let left = match whole_list {
            true => self.leave_lost_mounts(mounted_before),
            false => Task::none(),
        };
        Task::batch([reload, left, self.rekey_sidebar_devices()])
    }

    /// 0.7.0-rc.2 和更早的版本按系统给的名字记设备的先后，那时拖好的换成按分区编号记。
    fn rekey_sidebar_devices(&mut self) -> Task<Message> {
        let devices = self.sidebar_devices.devices.iter();
        let renames = devices.map(|device| (device.id.as_str(), device.order_key()));
        let order = &mut self.user_config.sidebar_order;
        match order.rename_entries(SidebarSection::Devices, renames) {
            true => self.persist_user_preferences_command(),
            false => Task::none(),
        }
    }

    pub(super) fn refresh_sidebar_devices(&mut self) -> Task<Message> {
        if self.sidebar_devices.begin_refresh() {
            sidebar_devices_command()
        } else {
            Task::none()
        }
    }

    pub(super) fn handle_sidebar_device_pressed(&mut self, id: StorageDeviceId) -> Task<Message> {
        let rename_command = self.commit_rename_if_active();
        let Some(device) = self.sidebar_devices.device(&id) else {
            return rename_command;
        };

        if let Some(path) = device.primary_mount_path().map(PathBuf::from) {
            return Task::batch([
                rename_command,
                self.navigate_to(path, NavigationMode::RecordHistory),
            ]);
        }
        let action = if device.locked {
            SidebarDeviceAction::Unlock
        } else if device.can_mount {
            SidebarDeviceAction::Mount
        } else {
            return rename_command;
        };

        Task::batch([
            rename_command,
            self.perform_sidebar_device_action(id, action),
        ])
    }

    pub(super) fn handle_sidebar_device_middle_pressed(
        &mut self,
        pane_id: BrowserPaneId,
        id: StorageDeviceId,
    ) -> Task<Message> {
        self.activate_pane(pane_id);
        let rename_command = self.commit_rename_if_active();
        let Some(path) = self
            .sidebar_devices
            .device(&id)
            .and_then(|device| device.primary_mount_path().map(PathBuf::from))
        else {
            return rename_command;
        };

        Task::batch([rename_command, self.open_directory_from_middle_click(path)])
    }

    pub(super) fn perform_sidebar_device_action(
        &mut self,
        id: StorageDeviceId,
        action: SidebarDeviceAction,
    ) -> Task<Message> {
        match self.sidebar_devices.begin_action(&id) {
            Some(device) => sidebar_device_action_command(device, action),
            None => Task::none(),
        }
    }

    pub(super) fn accept_sidebar_device_action_finished(
        &mut self,
        id: &StorageDeviceId,
        result: Result<SidebarDeviceActionOutcome, String>,
    ) -> Task<Message> {
        self.sidebar_devices.finish_action(id);
        let refresh_command = self.refresh_sidebar_devices();
        // 拔掉了的设备不再打开、不再问密码；出的错照样报。
        let device = self.sidebar_devices.device(id).cloned();

        match (result, device) {
            (Ok(SidebarDeviceActionOutcome::Opened(path)), Some(_)) => Task::batch([
                refresh_command,
                self.navigate_to(path, NavigationMode::RecordHistory),
            ]),
            (
                Ok(SidebarDeviceActionOutcome::NeedsPassphrase {
                    saved_passphrase_problem,
                }),
                Some(device),
            ) => {
                self.encrypted_unlock =
                    Some(EncryptedUnlock::new(&device, saved_passphrase_problem));
                refresh_command
            }
            (Ok(SidebarDeviceActionOutcome::UnlockedWithoutFilesystem), Some(device)) => {
                self.show_global_error(unlocked_without_filesystem_text(&device));
                refresh_command
            }
            (Ok(SidebarDeviceActionOutcome::Removed(text)), _) => {
                Task::batch([refresh_command, self.show_hint(text)])
            }
            (Ok(_), _) => refresh_command,
            (Err(error), _) => {
                self.show_global_error(error);
                refresh_command
            }
        }
    }
}

pub(super) fn unlocked_without_filesystem_text(device: &SidebarDeviceEntry) -> String {
    tr!(
        "%1 is unlocked, but it has no filesystem that can be opened.",
        device.label
    )
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::model::{BrowserPane, BrowserTab, HistoryEntry};
    use desktop_linux::{
        StorageDevice, StorageDeviceAccess, StorageDeviceMountState, StorageDeviceProvider,
        StorageDeviceProviderFailure,
    };

    #[test]
    fn file_browser_remote_mount_includes_portable_device_path() {
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        browser
            .sidebar_devices
            .accept_loaded(StorageDeviceSnapshot {
                devices: vec![StorageDevice {
                    id: StorageDeviceId::GvfsVolume("activation:mtp://phone/".to_owned()),
                    uuid: None,
                    label: "Phone".to_owned(),
                    device_path: None,
                    filesystem_type: "GVfs".to_owned(),
                    size_bytes: 0,
                    mount_state: StorageDeviceMountState::Mounted(vec![PathBuf::from(
                        "/run/user/1000/gvfs/mtp:host=phone",
                    )]),
                    access: StorageDeviceAccess::RemoteFilesystem,
                    is_removable: true,
                    can_mount: true,
                    can_unmount: true,
                    can_eject: true,
                    can_power_off: false,
                    removal: Some(desktop_linux::StorageDeviceRemoval::Eject),
                }],
                provider_failures: Vec::new(),
            });

        assert!(browser.path_is_remote_mount(Path::new("/run/user/1000/gvfs/mtp:host=phone/DCIM")));
        assert!(!browser.path_is_remote_mount(Path::new("/home/user/DCIM")));
    }

    fn disk(name: &str, uuid: &str) -> StorageDevice {
        StorageDevice {
            id: StorageDeviceId::new(name),
            uuid: Some(uuid.to_owned()),
            label: uuid.to_owned(),
            device_path: None,
            filesystem_type: "ext4".to_owned(),
            size_bytes: 0,
            mount_state: StorageDeviceMountState::Unmounted,
            access: StorageDeviceAccess::LocalFilesystem,
            is_removable: false,
            can_mount: true,
            can_unmount: false,
            can_eject: false,
            can_power_off: false,
            removal: None,
        }
    }

    /// 拔掉 U 盘：看着它的标签都回主目录，后退也不再回到里面；看着别处的不动。有设备读不出来时，少了的不一定是卸了。
    #[test]
    fn folders_on_a_disk_that_is_gone_go_home() {
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        let [home, stick] = ["/home/me", "/run/media/me/USB"].map(PathBuf::from);
        browser.home_dir = home.clone();
        let mounted = StorageDevice {
            mount_state: StorageDeviceMountState::Mounted(vec![stick.clone()]),
            ..disk("sdb1", "USB")
        };
        let listed = |device, provider_failures| StorageDeviceSnapshot {
            devices: vec![device],
            provider_failures,
        };
        drop(browser.accept_sidebar_devices(listed(mounted, Vec::new())));
        let photos = stick.join("photos");
        let elsewhere = home.join("work");
        let pane = browser.pane_mut();
        pane.tabs = vec![
            BrowserTab::directory(0, photos.clone()),
            BrowserTab::directory(1, stick.clone()),
            BrowserTab::directory(2, elsewhere.clone()),
        ];
        pane.active_tab_id = 0;
        pane.tab_mut().back_stack = vec![HistoryEntry::Directory(stick.clone())];
        let beside = BrowserPaneId(9);
        browser
            .panes
            .push(BrowserPane::new(beside, BrowserTab::directory(3, stick)));
        let shown = |browser: &FileBrowser| -> Vec<PathBuf> {
            let tabs = browser.panes.iter().flat_map(|pane| &pane.tabs);
            tabs.map(|tab| tab.current_directory().unwrap().to_path_buf())
                .collect()
        };

        let unread = StorageDeviceProviderFailure {
            provider: StorageDeviceProvider::Udisks,
            message: "no answer".to_owned(),
        };
        let before = browser.sidebar_devices.clone();
        drop(browser.accept_sidebar_devices(listed(disk("sda1", "music"), vec![unread])));
        assert_eq!(shown(&browser)[0], photos, "没读全的不算");

        browser.sidebar_devices = before;
        drop(browser.accept_sidebar_devices(listed(disk("sdb1", "USB"), Vec::new())));
        assert_eq!(
            shown(&browser),
            [home.clone(), home.clone(), elsewhere, home]
        );
        assert!(browser.tab().back_stack.is_empty());
    }

    /// 重启后系统把两块盘的名字对调了，侧栏里的先后还跟着盘走；原来按名字记下的也一样。
    #[test]
    fn disks_stay_where_they_were_dragged_when_the_system_swaps_their_names() {
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        let load = |browser: &mut FileBrowser, devices: [StorageDevice; 2]| {
            drop(browser.accept_sidebar_devices(StorageDeviceSnapshot {
                devices: devices.into(),
                provider_failures: Vec::new(),
            }));
        };
        let shown = |browser: &FileBrowser| -> Vec<String> {
            let devices = browser.sidebar_devices.devices.clone();
            let order = &browser.user_config.sidebar_order;
            order
                .entries(
                    SidebarSection::Devices,
                    devices,
                    SidebarDeviceEntry::order_key,
                )
                .into_iter()
                .map(|device| device.label)
                .collect()
        };
        let by_name = ["sdb1", "sda1"].map(str::to_owned).into();
        let order = &mut browser.user_config.sidebar_order;
        order.arrange_entries(SidebarSection::Devices, by_name);

        load(
            &mut browser,
            [disk("sda1", "photos"), disk("sdb1", "music")],
        );
        assert_eq!(shown(&browser), ["music", "photos"]);

        load(
            &mut browser,
            [disk("sda1", "music"), disk("sdb1", "photos")],
        );
        assert_eq!(shown(&browser), ["music", "photos"], "名字对调以后");
    }
}
