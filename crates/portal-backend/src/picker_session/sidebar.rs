//! 侧边栏状态机与数据加载（design.md 第 3 节）。纯逻辑 + 桌面平台层
//! 调用，不 import zbus 运行时类型；挂载/数据加载效果以
//! `SessionEffect` 输出由 main 层翻译执行。
//!
//! 数据时机与主程序一致：每次窗口打开读一次（`LoadSidebarData`，各来源分开回填），
//! 打开期间主程序改收藏/连接不影响已开窗口。宽度当次窗口有效，
//! 默认 180、clamp 140–360（bennu-sidebar 共享常量），不持久化。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use file_core::FolderStyle;
use file_search::KnownTags;

use bennu_localization::tr;
use bennu_sidebar::{
    normalize_sidebar_width, sidebar_locations, EncryptedUnlock, FoldedSections, Passphrase,
    SidebarDeviceAction, SidebarDeviceActionOutcome, SidebarDeviceEntry, SidebarLocation,
    SidebarNetworkConnectionEntry, SidebarOrder, SidebarTagTree, TagList, DEFAULT_SIDEBAR_WIDTH,
};
use desktop_linux::{
    load_network_mounts, load_storage_devices, MountedNetworkLocation, NetworkConnection,
    NetworkConnectionId, NetworkMountState, NetworkMounts, PassphraseRetention, StorageDeviceId,
    StorageDeviceProviderFailure, UnlockedStorageDevice,
};

use super::{PickerLocation, PickerSession, SessionEffect};
use crate::sidebar_settings::{read_sidebar_settings, PickerSidebarSettings};

/// PickerSession 的侧边栏子状态。
pub(crate) struct PickerSidebarState {
    pub(crate) locations: Vec<SidebarLocation>,
    pub(crate) connections: Vec<SidebarNetworkConnectionEntry>,
    /// 连着、但不在保存的连接里的网络位置。
    pub(crate) unsaved_connections: Vec<MountedNetworkLocation>,
    pub(crate) devices: Vec<SidebarDeviceEntry>,
    pub(crate) provider_failures: Vec<StorageDeviceProviderFailure>,
    /// 挂载进行中的设备（防重入：busy 期间同条目点击忽略）。
    mounting_devices: HashSet<StorageDeviceId>,
    pub(crate) width: f32,
    /// 最近一次失败提示（挂载失败等）；下次成功操作清除。
    pub(crate) notice: Option<String>,
    /// 解锁加密分区的表单（显示在确认栏上方）。
    pub(crate) unlock: Option<EncryptedUnlock>,
    /// 收藏的文件夹里设了样式（颜色、小图标）的，与主程序侧栏画法同。
    pub(crate) folder_styles: HashMap<PathBuf, FolderStyle>,
    /// 主程序存下的智能文件夹（搜索写法）。
    pub(crate) smart_folders: Vec<String>,
    /// 用户在主程序的侧栏里拖成的先后。
    pub(crate) order: SidebarOrder,
    /// 收着的几组：开始时和主程序一样，在这里收起、展开的只管这个窗口。
    pub(crate) folded: FoldedSections,
    pub(crate) bennu_folders_folded: bool,
    /// 主程序存下的标签清单。
    tag_list: TagList,
    /// 搜索服务索引到的标签，各有几个文件。
    pub(crate) known_tags: KnownTags,
    /// 标签一组列的各行。展开着哪些不记下来。
    pub(crate) tag_tree: SidebarTagTree,
    /// 开着的 Bennu 主窗口里看得见的文件夹（正在用的窗格在前）。
    pub(crate) bennu_folders: Vec<PathBuf>,
}

impl Default for PickerSidebarState {
    fn default() -> Self {
        Self {
            locations: Vec::new(),
            connections: Vec::new(),
            unsaved_connections: Vec::new(),
            devices: Vec::new(),
            provider_failures: Vec::new(),
            mounting_devices: HashSet::new(),
            width: DEFAULT_SIDEBAR_WIDTH,
            notice: None,
            unlock: None,
            folder_styles: HashMap::new(),
            smart_folders: Vec::new(),
            order: SidebarOrder::default(),
            folded: FoldedSections::default(),
            bennu_folders_folded: false,
            tag_list: TagList::default(),
            known_tags: KnownTags::default(),
            tag_tree: SidebarTagTree::default(),
            bennu_folders: Vec::new(),
        }
    }
}

impl PickerSidebarState {
    /// 上次的宽度（记下的值照样夹在允许范围里）；没记过用默认的。
    pub(crate) fn with_width(width: Option<f32>) -> Self {
        Self {
            width: width.map_or(DEFAULT_SIDEBAR_WIDTH, normalize_sidebar_width),
            ..Self::default()
        }
    }

    /// 标签、清单、先后、展开的变了：重列各行。
    pub(super) fn relist_tags(&mut self) {
        let all = self.tag_list.all(&self.known_tags.tags);
        self.tag_tree.relist(&all, &self.tag_list, &self.order);
    }
}

/// 侧边栏数据按来源分开回来，谁也不等谁：设置里的位置几毫秒就有，设备、网络挂载、标签、开着的
/// Bennu 要问别的服务（有的第一次还得被拉起来），慢的那个不能拖住本地位置一起出不来。
/// 任何一步失败都降级为空（portal 常驻进程不能因配置/系统异常 panic）。
#[derive(Debug, Clone)]
pub(crate) enum SidebarPart {
    Places(SidebarPlaces),
    /// 保存的连接挂没挂上，和连着、但不在保存的连接里的网络位置（点开就进去）。
    NetworkMounts(NetworkMounts),
    Devices {
        devices: Vec<SidebarDeviceEntry>,
        provider_failures: Vec<StorageDeviceProviderFailure>,
    },
    FolderStyles(HashMap<PathBuf, FolderStyle>),
    Tags(KnownTags),
    BennuFolders(Vec<PathBuf>),
}

/// 主程序设置行里的位置、收藏、保存的网络连接（还没查挂没挂上）、智能文件夹、标签清单。
#[derive(Debug, Clone)]
pub(crate) struct SidebarPlaces {
    pub(crate) locations: Vec<SidebarLocation>,
    pub(crate) connections: Vec<SidebarNetworkConnectionEntry>,
    pub(crate) smart_folders: Vec<String>,
    pub(crate) order: SidebarOrder,
    pub(crate) folded: FoldedSections,
    pub(crate) tag_list: TagList,
}

impl SidebarPlaces {
    pub(crate) fn favorites(&self) -> Vec<PathBuf> {
        self.locations
            .iter()
            .filter(|location| location.kind.is_user_favorite())
            .map(|location| location.path.clone())
            .collect()
    }

    pub(crate) fn saved_connections(&self) -> Vec<NetworkConnection> {
        self.connections
            .iter()
            .map(|entry| entry.connection.clone())
            .collect()
    }
}

/// 设置读不了时记日志、按没设置处理。
pub(crate) async fn load_sidebar_places() -> SidebarPlaces {
    let settings = match read_sidebar_settings(&crate::theme::state_database_path()) {
        Ok(settings) => settings,
        Err(error) => {
            tracing::warn!(%error, "Bennu settings could not be read; showing default places");
            PickerSidebarSettings::default()
        }
    };
    let config = settings.places;
    SidebarPlaces {
        locations: sidebar_locations(
            &file_core::app_dirs::home_dir(),
            config.favorites.as_deref(),
        ),
        connections: config
            .network_connections
            .into_iter()
            .map(SidebarNetworkConnectionEntry::new)
            .collect(),
        smart_folders: settings.smart_folders,
        order: settings.order,
        folded: settings.folded,
        tag_list: settings.tag_list,
    }
}

/// 每个收藏读一次扩展属性（阻塞，放阻塞线程）；没设样式的不记。
pub(crate) async fn load_folder_styles(favorites: Vec<PathBuf>) -> SidebarPart {
    let styles = tokio::task::spawn_blocking(move || {
        favorites
            .into_iter()
            .filter_map(|path| {
                let style = file_core::read_folder_style(&path).ok()?;
                (!style.is_default()).then_some((path, style))
            })
            .collect()
    })
    .await
    .unwrap_or_default();
    SidebarPart::FolderStyles(styles)
}

pub(crate) async fn load_network_states(connections: Vec<NetworkConnection>) -> SidebarPart {
    SidebarPart::NetworkMounts(load_network_mounts(connections).await.unwrap_or_default())
}

pub(crate) async fn load_devices() -> SidebarPart {
    let snapshot = load_storage_devices().await;
    SidebarPart::Devices {
        devices: snapshot
            .devices
            .into_iter()
            .map(SidebarDeviceEntry::from_storage_device)
            .collect(),
        provider_failures: snapshot.provider_failures,
    }
}

pub(crate) async fn load_tags() -> SidebarPart {
    SidebarPart::Tags(super::sidebar_searches::known_tags().await)
}

pub(crate) async fn load_bennu_folders() -> SidebarPart {
    SidebarPart::BennuFolders(desktop_linux::shown_folders_of_running_bennu().await)
}

impl PickerSession {
    pub(crate) fn sidebar(&self) -> &PickerSidebarState {
        &self.sidebar
    }

    pub(crate) fn sidebar_width(&self) -> f32 {
        self.sidebar.width
    }

    /// 拖宽写入收口：宽度永远经过共享 clamp（140–360），非有限值回落默认。
    pub(crate) fn set_sidebar_width(&mut self, width: f32) {
        self.sidebar.width = normalize_sidebar_width(width);
    }

    /// 挂载中的连接凭证：main 层翻译 `MountConnection` 时取完整连接
    /// 身份做密钥环查找与挂载（先查主程序已存凭证，查不到按无 app
    /// 凭证挂载——选择器没有凭据表单，失败只提示）。
    pub(crate) fn sidebar_connection(&self, id: &NetworkConnectionId) -> Option<NetworkConnection> {
        self.sidebar
            .connections
            .iter()
            .find(|entry| entry.id() == id)
            .map(|entry| entry.connection.clone())
    }

    pub(crate) fn accept_sidebar_part(&mut self, part: SidebarPart) -> SessionEffect {
        let sidebar = &mut self.sidebar;
        match part {
            SidebarPart::Places(places) => {
                sidebar.locations = places.locations;
                sidebar.connections = places.connections;
                sidebar.smart_folders = places.smart_folders;
                sidebar.order = places.order;
                sidebar.folded = places.folded;
                sidebar.tag_list = places.tag_list;
                sidebar.relist_tags();
            }
            SidebarPart::NetworkMounts(mounts) => {
                for entry in &mut sidebar.connections {
                    if let Some((_, state)) = mounts.states.iter().find(|(id, _)| id == entry.id())
                    {
                        entry.state = state.clone();
                    }
                }
                sidebar.unsaved_connections = mounts.unsaved;
            }
            SidebarPart::Devices {
                devices,
                provider_failures,
            } => {
                sidebar.devices = devices;
                sidebar.provider_failures = provider_failures;
            }
            SidebarPart::FolderStyles(styles) => sidebar.folder_styles = styles,
            SidebarPart::Tags(known) => {
                sidebar.known_tags = known;
                sidebar.relist_tags();
            }
            SidebarPart::BennuFolders(folders) => sidebar.bennu_folders = folders,
        }
        // 侧栏内容高度变了：核实滚动条溢出。
        SessionEffect::None
    }

    pub(crate) fn sidebar_location_pressed(&mut self, path: PathBuf) -> SessionEffect {
        self.begin_navigation(PickerLocation::Directory(path))
    }

    pub(crate) fn sidebar_trash_pressed(&mut self) -> SessionEffect {
        self.begin_navigation(PickerLocation::Trash)
    }

    /// 已挂载设备点击导航挂载点；未挂载的挂载、锁着的解锁（先试钥匙串里存的密码），
    /// 置 busy 并发起效果；busy 期间同条目点击忽略（防重入）。
    pub(crate) fn sidebar_device_pressed(&mut self, id: StorageDeviceId) -> SessionEffect {
        let Some(device) = self.sidebar.devices.iter().find(|device| device.id == id) else {
            return SessionEffect::None;
        };
        if let Some(mount_path) = device.primary_mount_path() {
            return self.begin_navigation(PickerLocation::Directory(mount_path.to_path_buf()));
        }
        let action = if device.locked {
            SidebarDeviceAction::Unlock
        } else if device.can_mount {
            SidebarDeviceAction::Mount
        } else {
            return SessionEffect::None;
        };
        if self.sidebar.mounting_devices.contains(&id) {
            return SessionEffect::None;
        }
        self.sidebar.mounting_devices.insert(id.clone());
        SessionEffect::DeviceAction(id, action)
    }

    /// 挂载 / 解锁回信：打开了就刷新该条目挂载状态并导航（清除提示），要密码就开解锁表单，
    /// 失败只在侧栏底部提示。数据重载后条目已消失的迟到回信直接丢弃。
    pub(crate) fn sidebar_device_action_finished(
        &mut self,
        id: StorageDeviceId,
        outcome: Result<SidebarDeviceActionOutcome, String>,
    ) -> SessionEffect {
        self.sidebar.mounting_devices.remove(&id);
        let Some(device) = self.sidebar.devices.iter().find(|device| device.id == id) else {
            return SessionEffect::None;
        };
        match outcome {
            Ok(SidebarDeviceActionOutcome::Opened(mount_path)) => {
                self.open_mounted_device(&id, mount_path)
            }
            Ok(SidebarDeviceActionOutcome::NeedsPassphrase {
                saved_passphrase_problem,
            }) => {
                self.sidebar.unlock = Some(match saved_passphrase_problem {
                    Some(problem) => {
                        EncryptedUnlock::after_rejected_saved_passphrase(device, &problem)
                    }
                    None => EncryptedUnlock::new(device),
                });
                SessionEffect::None
            }
            Ok(SidebarDeviceActionOutcome::UnlockedWithoutFilesystem) => {
                self.sidebar.notice = Some(unlocked_without_filesystem_text(device));
                SessionEffect::None
            }
            Ok(SidebarDeviceActionOutcome::Done) => SessionEffect::None,
            Err(details) => {
                self.sidebar.notice = Some(details);
                SessionEffect::None
            }
        }
    }

    fn open_mounted_device(&mut self, id: &StorageDeviceId, mount_path: PathBuf) -> SessionEffect {
        if let Some(device) = self
            .sidebar
            .devices
            .iter_mut()
            .find(|device| &device.id == id)
        {
            device.mount_points = vec![mount_path.clone()];
            device.locked = false;
        }
        self.sidebar.notice = None;
        self.begin_navigation(PickerLocation::Directory(mount_path))
    }

    pub(crate) fn unlock_passphrase_changed(&mut self, passphrase: Passphrase) -> SessionEffect {
        if let Some(unlock) = &mut self.sidebar.unlock {
            unlock.set_passphrase(passphrase);
        }
        SessionEffect::None
    }

    pub(crate) fn unlock_remember_toggled(&mut self, remember: bool) -> SessionEffect {
        if let Some(unlock) = &mut self.sidebar.unlock {
            unlock.set_retention(if remember {
                PassphraseRetention::Remember
            } else {
                PassphraseRetention::Forget
            });
        }
        SessionEffect::None
    }

    pub(crate) fn unlock_submitted(&mut self) -> SessionEffect {
        let Some(unlock) = &mut self.sidebar.unlock else {
            return SessionEffect::None;
        };
        if self.sidebar.mounting_devices.contains(unlock.device()) {
            return SessionEffect::None;
        }
        let Some(attempt) = unlock.submit() else {
            return SessionEffect::None;
        };
        self.sidebar.mounting_devices.insert(attempt.device.clone());
        SessionEffect::UnlockDevice(attempt)
    }

    pub(crate) fn unlock_cancelled(&mut self) -> SessionEffect {
        self.sidebar.unlock = None;
        SessionEffect::None
    }

    /// 解锁表单提交的回信；途中取消了表单就只记下设备不再忙，不替用户打开。
    pub(crate) fn unlock_finished(
        &mut self,
        id: StorageDeviceId,
        outcome: Result<UnlockedStorageDevice, String>,
    ) -> SessionEffect {
        self.sidebar.mounting_devices.remove(&id);
        let Some(unlock) = self
            .sidebar
            .unlock
            .as_mut()
            .filter(|unlock| unlock.device() == &id && unlock.is_unlocking())
        else {
            return SessionEffect::None;
        };
        let unlocked = match outcome {
            Ok(unlocked) => unlocked,
            Err(reason) => {
                unlock.fail(reason);
                return SessionEffect::None;
            }
        };
        self.sidebar.unlock = None;
        let effect = match unlocked.mount_path {
            Some(mount_path) => self.open_mounted_device(&id, mount_path),
            None => {
                self.sidebar.notice = self
                    .sidebar
                    .devices
                    .iter()
                    .find(|device| device.id == id)
                    .map(unlocked_without_filesystem_text);
                SessionEffect::None
            }
        };
        if let Some(reason) = unlocked.retention_failure {
            self.sidebar.notice = Some(tr!("The password was not saved: %1", reason));
        }
        effect
    }

    pub(crate) fn sidebar_connection_pressed(&mut self, id: NetworkConnectionId) -> SessionEffect {
        let Some(entry) = self
            .sidebar
            .connections
            .iter_mut()
            .find(|entry| entry.id() == &id)
        else {
            return SessionEffect::None;
        };
        if let NetworkMountState::Mounted(mount_path) = &entry.state {
            let mount_path = mount_path.clone();
            return self.begin_navigation(PickerLocation::Directory(mount_path));
        }
        if matches!(entry.state, NetworkMountState::Connecting) {
            return SessionEffect::None;
        }
        entry.state = NetworkMountState::Connecting;
        SessionEffect::MountConnection(id)
    }

    /// 连接挂载回信：成功置 Mounted 并导航；失败回落未连接 + 侧栏提示。
    pub(crate) fn sidebar_connection_mount_finished(
        &mut self,
        id: NetworkConnectionId,
        outcome: Result<PathBuf, String>,
    ) -> SessionEffect {
        let Some(entry) = self
            .sidebar
            .connections
            .iter_mut()
            .find(|entry| entry.id() == &id)
        else {
            return SessionEffect::None;
        };
        if !matches!(entry.state, NetworkMountState::Connecting) {
            return SessionEffect::None;
        }
        match outcome {
            Ok(mount_path) => {
                entry.state = NetworkMountState::Mounted(mount_path.clone());
                self.sidebar.notice = None;
                self.begin_navigation(PickerLocation::Directory(mount_path))
            }
            Err(details) => {
                entry.state = NetworkMountState::Disconnected;
                self.sidebar.notice = Some(details);
                SessionEffect::None
            }
        }
    }
}

fn unlocked_without_filesystem_text(device: &SidebarDeviceEntry) -> String {
    tr!(
        "%1 is unlocked, but it has no filesystem that can be opened.",
        device.label
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::picker_request::PickerKind;
    use crate::picker_session::tests::session;
    use bennu_sidebar::{MAX_SIDEBAR_WIDTH, MIN_SIDEBAR_WIDTH};

    #[test]
    fn resize_clamps_into_shared_bounds() {
        let (mut session, _receiver) = session(PickerKind::OpenFile {
            multiple: false,
            directory: false,
        });
        session.set_sidebar_width(-1000.0);
        assert_eq!(session.sidebar_width(), MIN_SIDEBAR_WIDTH);
        session.set_sidebar_width(10000.0);
        assert_eq!(session.sidebar_width(), MAX_SIDEBAR_WIDTH);
        session.set_sidebar_width(f32::NAN);
        assert_eq!(session.sidebar_width(), DEFAULT_SIDEBAR_WIDTH);
    }
}
