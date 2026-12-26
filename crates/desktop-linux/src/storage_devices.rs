mod fuse_mounts;

use std::collections::{HashMap, HashSet};
use std::convert::Infallible;
use std::ffi::OsString;
use std::fmt;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::encrypted_volumes::{
    has_filesystem, udisks_row_kind, unlock, unlock_with_saved_passphrase, PassphraseRetention,
    SavedPassphraseUnlock, UdisksRowKind, UdisksVolume, UnlockedStorageDevice,
};
use crate::gvfs_devices;
use crate::storage_device_visibility::{
    udisks_device_is_visible, DesktopUserContext, UdisksFstabEntry, UdisksVisibilityFacts,
};
use thiserror::Error;
use udisks2::zbus::names::OwnedInterfaceName;
use udisks2::zbus::zvariant::{OwnedObjectPath, OwnedValue};
use udisks2::{standard_options, Client};

pub(crate) const FILESYSTEM_INTERFACE: &str = "org.freedesktop.UDisks2.Filesystem";
const LOOP_INTERFACE: &str = "org.freedesktop.UDisks2.Loop";
/// `gio::VolumeMonitor` 首次经 D-Bus 拉起远端服务时可能阻塞数十秒；超时先返回本地设备，
/// 并在后台就绪后由 `storage_changes` 补刷一次。
const GVFS_DEVICE_LOAD_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum StorageDeviceId {
    UdisksObject(String),
    GvfsVolume(String),
    FuseMount(String),
}

impl StorageDeviceId {
    pub fn new(value: impl Into<String>) -> Self {
        Self::UdisksObject(value.into())
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::UdisksObject(value) | Self::GvfsVolume(value) | Self::FuseMount(value) => value,
        }
    }
}

impl fmt::Display for StorageDeviceId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UdisksObject(value) => write!(formatter, "udisks:{value}"),
            Self::GvfsVolume(value) => write!(formatter, "gvfs:{value}"),
            Self::FuseMount(value) => write!(formatter, "fuse:{value}"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageDeviceAccess {
    LocalFilesystem,
    RemoteFilesystem,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageDeviceRemoval {
    Eject,
    SafelyRemove,
}

/// 卷走到哪一步了：加密分区先要解锁才谈得上挂载，所以锁着是同一条线上更前面的一步。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StorageDeviceMountState {
    Mounted(Vec<PathBuf>),
    Unmounted,
    Locked,
}

impl StorageDeviceMountState {
    pub fn mount_points(&self) -> &[PathBuf] {
        match self {
            Self::Mounted(paths) => paths,
            Self::Unmounted | Self::Locked => &[],
        }
    }

    pub fn primary_mount_path(&self) -> Option<&Path> {
        self.mount_points().first().map(PathBuf::as_path)
    }

    pub fn is_mounted(&self) -> bool {
        matches!(self, Self::Mounted(paths) if !paths.is_empty())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageDevice {
    pub id: StorageDeviceId,
    /// 分区自己的编号：重启后系统可能把两块盘的名字（`sda`、`sdb`）对调，编号不变。没有的是 `None`。
    pub uuid: Option<String>,
    pub label: String,
    pub device_path: Option<PathBuf>,
    pub filesystem_type: String,
    pub size_bytes: u64,
    pub mount_state: StorageDeviceMountState,
    pub access: StorageDeviceAccess,
    pub is_removable: bool,
    pub can_mount: bool,
    pub can_unmount: bool,
    pub can_eject: bool,
    pub can_power_off: bool,
    pub removal: Option<StorageDeviceRemoval>,
}

impl StorageDevice {
    pub fn is_mounted(&self) -> bool {
        self.mount_state.is_mounted()
    }

    pub fn primary_mount_path(&self) -> Option<&Path> {
        self.mount_state.primary_mount_path()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageDeviceProvider {
    Udisks,
    Gvfs,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageDeviceProviderFailure {
    pub provider: StorageDeviceProvider,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StorageDeviceSnapshot {
    pub devices: Vec<StorageDevice>,
    pub provider_failures: Vec<StorageDeviceProviderFailure>,
}

#[derive(Debug, Error)]
pub enum StorageDeviceError {
    #[error("UDisks2 error: {0}")]
    UDisks(#[from] udisks2::Error),
    #[error("D-Bus error: {0}")]
    Dbus(#[from] udisks2::zbus::Error),
    #[error("D-Bus object manager error: {0}")]
    Fdo(#[from] udisks2::zbus::fdo::Error),
    #[error("D-Bus object path error: {0}")]
    ObjectPath(#[from] udisks2::zbus::zvariant::Error),
    #[error("GVfs error: {0}")]
    Gvfs(#[source] Box<dyn std::error::Error + Send + Sync>),
    #[error("umount {path:?}: {source}")]
    UnmountIo {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("umount {path:?}: {status}: {stderr}")]
    UnmountFailed {
        path: PathBuf,
        status: std::process::ExitStatus,
        stderr: String,
    },
    #[error("storage device action is unavailable: {0}")]
    ActionUnavailable(&'static str),
    #[error("the encrypted volume is locked")]
    Locked,
    #[error("the unlocked volume has no filesystem that can be mounted")]
    NoFilesystem,
    #[error("{0}")]
    Unlock(String),
    #[error("keyring error: {0}")]
    Keyring(String),
}

impl From<Infallible> for StorageDeviceError {
    fn from(value: Infallible) -> Self {
        match value {}
    }
}

pub async fn load_storage_devices() -> StorageDeviceSnapshot {
    let gvfs_was_initializing = !crate::gio_runtime::volume_monitor_is_ready();
    let (udisks_result, gvfs_result, mounts) = tokio::join!(
        load_udisks_storage_devices(),
        load_gvfs_storage_devices_with_timeout(
            GVFS_DEVICE_LOAD_TIMEOUT,
            gvfs_was_initializing,
            gvfs_devices::load_gvfs_storage_devices(),
            crate::gio_runtime::mark_volume_monitor_refresh_deferred,
        ),
        fuse_mounts::load(),
    );
    merge_storage_device_results(
        udisks_result.map_err(|error| error.to_string()),
        gvfs_result,
        mounts,
    )
}

async fn load_gvfs_storage_devices_with_timeout<F>(
    timeout: Duration,
    was_initializing: bool,
    load: F,
    on_deferred_timeout: impl FnOnce(),
) -> Result<Vec<StorageDevice>, String>
where
    F: std::future::Future<Output = Result<Vec<StorageDevice>, gvfs_devices::GvfsDeviceError>>,
{
    match tokio::time::timeout(timeout, load).await {
        Ok(result) => result.map_err(|error| error.to_string()),
        Err(_) => {
            if was_initializing {
                on_deferred_timeout();
            }
            let message = format!("GVfs volume monitor did not respond within {timeout:?}");
            tracing::warn!(
                timeout_ms = timeout.as_millis(),
                was_initializing,
                "{message}; returning local devices first"
            );
            Err(message)
        }
    }
}

fn merge_storage_device_results(
    udisks_result: Result<Vec<StorageDevice>, String>,
    gvfs_result: Result<Vec<StorageDevice>, String>,
    mut mounts: Vec<fuse_mounts::FuseMount>,
) -> StorageDeviceSnapshot {
    let mut snapshot = StorageDeviceSnapshot::default();
    for (provider, devices) in [
        (StorageDeviceProvider::Udisks, udisks_result),
        (StorageDeviceProvider::Gvfs, gvfs_result),
    ] {
        match devices {
            Ok(devices) => snapshot.devices.extend(devices),
            Err(message) => snapshot
                .provider_failures
                .push(StorageDeviceProviderFailure { provider, message }),
        }
    }
    let claimed: HashSet<_> = snapshot
        .devices
        .iter()
        .flat_map(|device| device.mount_state.mount_points())
        .collect();
    mounts.retain(|mount| !claimed.contains(&mount.path));
    snapshot
        .devices
        .extend(mounts.into_iter().map(StorageDevice::from));
    snapshot.devices.sort_by(|left, right| {
        left.label
            .to_lowercase()
            .cmp(&right.label.to_lowercase())
            .then_with(|| left.id.cmp(&right.id))
    });
    snapshot
}

async fn load_udisks_storage_devices() -> Result<Vec<StorageDevice>, StorageDeviceError> {
    let client = Client::new().await?;
    let managed_objects = client.object_manager().get_managed_objects().await?;
    let user = DesktopUserContext::from_process_environment();
    let mut devices = Vec::new();

    for (object_path, interfaces) in &managed_objects {
        let content = match udisks_row_kind(interfaces) {
            UdisksRowKind::Skipped => continue,
            UdisksRowKind::Filesystem => {
                RowContent::Filesystem(client.object(object_path.clone())?)
            }
            UdisksRowKind::Encrypted { cleartext: None } => RowContent::Locked,
            UdisksRowKind::Encrypted {
                cleartext: Some(cleartext),
            } => match managed_objects.get(&cleartext) {
                Some(cleartext_interfaces) if has_filesystem(cleartext_interfaces) => {
                    RowContent::Filesystem(client.object(cleartext)?)
                }
                _ => RowContent::NoFilesystem,
            },
        };
        let row = UdisksRow {
            id: object_path.clone(),
            device: client.object(object_path.clone())?,
            content,
            is_loop_device: has_interface(interfaces, LOOP_INTERFACE),
        };
        if let Some(device) = storage_device_from_row(&client, row, &user).await? {
            devices.push(device);
        }
    }

    Ok(devices)
}

pub async fn mount_storage_device(id: StorageDeviceId) -> Result<PathBuf, StorageDeviceError> {
    match id {
        StorageDeviceId::FuseMount(_) => Err(StorageDeviceError::ActionUnavailable("mount")),
        StorageDeviceId::GvfsVolume(identity) => gvfs_devices::mount_gvfs_storage_device(identity)
            .await
            .map_err(|error| StorageDeviceError::Gvfs(Box::new(error))),
        StorageDeviceId::UdisksObject(object_path) => {
            let client = Client::new().await?;
            UdisksVolume::resolve(&client, object_path)
                .await?
                .mount()
                .await
        }
    }
}

/// 锁着的加密分区：先用钥匙串里存的密码试。
pub async fn unlock_storage_device_with_saved_passphrase(
    id: StorageDeviceId,
) -> Result<SavedPassphraseUnlock, StorageDeviceError> {
    let StorageDeviceId::UdisksObject(object_path) = id else {
        return Err(StorageDeviceError::ActionUnavailable(
            "device is not encrypted",
        ));
    };
    let client = Client::new().await?;
    let volume = UdisksVolume::resolve(&client, object_path).await?;
    unlock_with_saved_passphrase(&client, &volume).await
}

/// 用解锁框里输入的密码解锁并挂载。
pub async fn unlock_storage_device(
    id: StorageDeviceId,
    passphrase: String,
    retention: PassphraseRetention,
) -> Result<UnlockedStorageDevice, StorageDeviceError> {
    let StorageDeviceId::UdisksObject(object_path) = id else {
        return Err(StorageDeviceError::ActionUnavailable(
            "device is not encrypted",
        ));
    };
    let client = Client::new().await?;
    let volume = UdisksVolume::resolve(&client, object_path).await?;
    unlock(&client, &volume, &passphrase, retention).await
}

pub async fn unmount_storage_device(id: StorageDeviceId) -> Result<(), StorageDeviceError> {
    match id {
        StorageDeviceId::FuseMount(identity) => fuse_mounts::unmount(identity).await,
        StorageDeviceId::GvfsVolume(identity) => {
            gvfs_devices::unmount_gvfs_storage_device(identity)
                .await
                .map_err(|error| StorageDeviceError::Gvfs(Box::new(error)))
        }
        StorageDeviceId::UdisksObject(object_path) => {
            let client = Client::new().await?;
            UdisksVolume::resolve(&client, object_path)
                .await?
                .unmount()
                .await
        }
    }
}

pub async fn eject_or_power_off_storage_device(
    id: StorageDeviceId,
) -> Result<(), StorageDeviceError> {
    match id {
        StorageDeviceId::FuseMount(_) => Err(StorageDeviceError::ActionUnavailable("eject")),
        StorageDeviceId::GvfsVolume(identity) => gvfs_devices::remove_gvfs_storage_device(identity)
            .await
            .map_err(|error| StorageDeviceError::Gvfs(Box::new(error))),
        StorageDeviceId::UdisksObject(object_path) => {
            let client = Client::new().await?;
            let volume = UdisksVolume::resolve(&client, object_path).await?;
            volume.unmount().await?;
            let block = volume.device().block().await?;
            let drive = client.drive_for_block(&block).await?;

            if drive.can_power_off().await.unwrap_or(false) {
                drive.power_off(standard_options(false)).await?;
                return Ok(());
            }
            if drive.ejectable().await.unwrap_or(false) {
                drive.eject(standard_options(false)).await?;
                return Ok(());
            }

            Err(StorageDeviceError::ActionUnavailable(
                "device cannot be ejected or safely removed",
            ))
        }
    }
}

/// 设备列表里的一行。`device` 是这一行自己：普通分区，或加密分区的承载设备；`content`
/// 是要显示、挂载的文件系统，普通分区就是它自己，加密分区解锁后是明文设备。
struct UdisksRow {
    id: OwnedObjectPath,
    device: udisks2::Object,
    content: RowContent,
    is_loop_device: bool,
}

enum RowContent {
    Filesystem(udisks2::Object),
    /// 锁着的加密分区。
    Locked,
    /// 解锁了，但里面不是能直接挂载的文件系统（LVM 等）。
    NoFilesystem,
}

async fn storage_device_from_row(
    client: &Client,
    row: UdisksRow,
    user: &DesktopUserContext,
) -> Result<Option<StorageDevice>, StorageDeviceError> {
    let block = row.device.block().await?;
    let (content_block, mount_points) = match &row.content {
        RowContent::Filesystem(content) => {
            let mount_points = content
                .filesystem()
                .await?
                .mount_points()
                .await?
                .into_iter()
                .filter_map(path_from_udisks_bytes)
                .collect::<Vec<_>>();
            (Some(content.block().await?), mount_points)
        }
        RowContent::Locked | RowContent::NoFilesystem => (None, Vec::new()),
    };
    // 解锁了就按里面的文件系统判（GVfs 对明文设备的判法）；锁着按加密分区自己。
    let shown_block = content_block.as_ref().unwrap_or(&block);
    let configuration = udisks_configuration(shown_block).await;
    let facts = UdisksVisibilityFacts {
        hint_ignore: block.hint_ignore().await.unwrap_or(false)
            || shown_block.hint_ignore().await.unwrap_or(false),
        fstab_entries: configuration.fstab_entries,
        crypttab_visibility: configuration.crypttab_visibility,
        mount_points: mount_points.clone(),
        loop_setup_by_uid: if row.is_loop_device {
            match row.device.r#loop().await {
                Ok(loop_device) => loop_device.setup_by_uid().await.ok(),
                Err(_) => None,
            }
        } else {
            None
        },
    };
    if !udisks_device_is_visible(&facts, user) {
        return Ok(None);
    }

    let drive = client.drive_for_block(&block).await.ok();
    let is_removable = if let Some(drive) = drive.as_ref() {
        drive.removable().await.unwrap_or(false)
            || drive.media_removable().await.unwrap_or(false)
            || matches!(
                drive.connection_bus().await.as_deref(),
                Ok("usb") | Ok("firewire")
            )
    } else {
        false
    };
    let device_path = match block
        .preferred_device()
        .await
        .ok()
        .and_then(path_from_udisks_bytes)
    {
        Some(path) => Some(path),
        None => block.device().await.ok().and_then(path_from_udisks_bytes),
    };
    let filesystem_type = shown_block.id_type().await.unwrap_or_default();
    let size_bytes = shown_block.size().await.unwrap_or(0);
    let (can_eject, can_power_off, drive_label) = if let Some(drive) = drive.as_ref() {
        (
            drive.ejectable().await.unwrap_or(false),
            drive.can_power_off().await.unwrap_or(false),
            Some(DriveLabelParts {
                vendor: drive.vendor().await.unwrap_or_default(),
                model: drive.model().await.unwrap_or_default(),
            }),
        )
    } else {
        (false, false, None)
    };
    let label = storage_device_label(
        shown_block.hint_name().await.unwrap_or_default(),
        shown_block.id_label().await.unwrap_or_default(),
        drive_label,
        device_path.as_deref(),
        &filesystem_type,
    );
    let mount_state = match row.content {
        RowContent::Locked => StorageDeviceMountState::Locked,
        _ if mount_points.is_empty() => StorageDeviceMountState::Unmounted,
        _ => StorageDeviceMountState::Mounted(mount_points),
    };
    // 解锁了但里面挂载不了的（LVM 等），里面的卷各自成行，这一行只剩弹出。
    let can_mount = !matches!(row.content, RowContent::NoFilesystem);

    let can_unmount = mount_state.is_mounted();
    // 读不到按没有算：只是侧栏的先后改按系统给的名字记，不为它让整张列表读不出来。
    let uuid = block.id_uuid().await.ok();
    Ok(Some(StorageDevice {
        id: StorageDeviceId::UdisksObject(row.id.to_string()),
        uuid: uuid.filter(|uuid| !uuid.is_empty()),
        label,
        device_path,
        filesystem_type,
        size_bytes,
        mount_state,
        access: StorageDeviceAccess::LocalFilesystem,
        is_removable,
        can_mount,
        can_unmount,
        can_eject,
        can_power_off,
        removal: if can_power_off {
            Some(StorageDeviceRemoval::SafelyRemove)
        } else if can_eject {
            Some(StorageDeviceRemoval::Eject)
        } else {
            None
        },
    }))
}

/// `Block.Configuration` 里和可见性有关的部分：fstab 行和 crypttab 的 `x-gvfs-show` / `x-gvfs-hide`。
#[derive(Default)]
struct UdisksConfiguration {
    fstab_entries: Vec<UdisksFstabEntry>,
    crypttab_visibility: Option<bool>,
}

async fn udisks_configuration(block: &udisks2::block::BlockProxy<'_>) -> UdisksConfiguration {
    let Ok(configuration) = block.configuration().await else {
        return UdisksConfiguration::default();
    };
    let mut parsed = UdisksConfiguration::default();
    for (entry_type, values) in &configuration {
        match entry_type.as_str() {
            "fstab" => parsed
                .fstab_entries
                .extend(fstab_entry_from_udisks_values(values)),
            "crypttab" => {
                parsed.crypttab_visibility = parsed
                    .crypttab_visibility
                    .or_else(|| gvfs_visibility_override(&bytestring_text(values.get("options"))));
            }
            _ => {}
        }
    }
    parsed
}

fn fstab_entry_from_udisks_values(
    values: &HashMap<String, OwnedValue>,
) -> Option<UdisksFstabEntry> {
    let dir = path_from_udisks_bytes(udisks_bytestring_value(values.get("dir")?)?)?;
    Some(UdisksFstabEntry {
        dir,
        visibility_override: gvfs_visibility_override(&bytestring_text(values.get("opts"))),
    })
}

fn bytestring_text(value: Option<&OwnedValue>) -> String {
    value
        .and_then(udisks_bytestring_value)
        .map(|bytes| String::from_utf8_lossy(&trim_nul_bytes(bytes)).into_owned())
        .unwrap_or_default()
}

fn gvfs_visibility_override(options: &str) -> Option<bool> {
    if options.split(',').any(|option| option == "x-gvfs-show") {
        Some(true)
    } else if options.split(',').any(|option| option == "x-gvfs-hide") {
        Some(false)
    } else {
        None
    }
}

/// UDisks encodes `fstab` fields as `ay` bytestrings, which zvariant surfaces
/// as an array of `u8` values.
fn udisks_bytestring_value(value: &OwnedValue) -> Option<Vec<u8>> {
    let array = value
        .downcast_ref::<udisks2::zbus::zvariant::Array>()
        .ok()?;
    array
        .iter()
        .map(|item| item.downcast_ref::<u8>())
        .collect::<Result<Vec<u8>, _>>()
        .ok()
}

fn has_interface(
    interfaces: &HashMap<OwnedInterfaceName, HashMap<String, OwnedValue>>,
    expected: &str,
) -> bool {
    interfaces.keys().any(|name| name.as_str() == expected)
}

struct DriveLabelParts {
    vendor: String,
    model: String,
}

fn storage_device_label(
    hint_name: String,
    id_label: String,
    drive: Option<DriveLabelParts>,
    device_path: Option<&Path>,
    filesystem_type: &str,
) -> String {
    first_non_empty([
        hint_name,
        id_label,
        drive
            .map(|drive| [drive.vendor, drive.model].join(" "))
            .unwrap_or_default(),
        device_path
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        filesystem_type.to_owned(),
    ])
    .unwrap_or_else(|| "Storage Device".to_owned())
}

fn first_non_empty(values: impl IntoIterator<Item = String>) -> Option<String> {
    values
        .into_iter()
        .map(|value| value.trim().to_owned())
        .find(|value| !value.is_empty())
}

fn path_from_udisks_bytes(bytes: Vec<u8>) -> Option<PathBuf> {
    let bytes = trim_nul_bytes(bytes);
    if bytes.is_empty() {
        None
    } else {
        Some(PathBuf::from(OsString::from_vec(bytes)))
    }
}

fn trim_nul_bytes(mut bytes: Vec<u8>) -> Vec<u8> {
    if let Some(index) = bytes.iter().position(|byte| *byte == 0) {
        bytes.truncate(index);
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn udisks_byte_paths_ignore_trailing_nul() {
        let path = path_from_udisks_bytes(b"/run/media/user/DISK\0ignored".to_vec());

        assert_eq!(path, Some(PathBuf::from("/run/media/user/DISK")));
    }

    #[test]
    fn label_prefers_hint_then_filesystem_label_then_drive_then_path() {
        let label = storage_device_label(
            "".to_owned(),
            "Photos".to_owned(),
            Some(DriveLabelParts {
                vendor: "Vendor".to_owned(),
                model: "Model".to_owned(),
            }),
            Some(Path::new("/dev/sdb1")),
            "vfat",
        );

        assert_eq!(label, "Photos");
    }

    #[test]
    fn label_falls_back_to_device_path() {
        let label = storage_device_label(
            String::new(),
            String::new(),
            None,
            Some(Path::new("/dev/sdb1")),
            "vfat",
        );

        assert_eq!(label, "sdb1");
    }

    #[test]
    fn provider_merge_keeps_both_successful_sources() {
        let local = StorageDevice {
            id: StorageDeviceId::UdisksObject("disk".to_owned()),
            uuid: None,
            label: "Disk".to_owned(),
            device_path: Some(PathBuf::from("/dev/sdb1")),
            filesystem_type: "vfat".to_owned(),
            size_bytes: 1,
            mount_state: StorageDeviceMountState::Unmounted,
            access: StorageDeviceAccess::LocalFilesystem,
            is_removable: true,
            can_mount: true,
            can_unmount: false,
            can_eject: false,
            can_power_off: false,
            removal: None,
        };
        let portable = StorageDevice {
            id: StorageDeviceId::GvfsVolume("activation:mtp://phone/".to_owned()),
            uuid: None,
            label: "Phone".to_owned(),
            device_path: None,
            filesystem_type: "GVfs".to_owned(),
            size_bytes: 0,
            mount_state: StorageDeviceMountState::Unmounted,
            access: StorageDeviceAccess::RemoteFilesystem,
            is_removable: true,
            can_mount: true,
            can_unmount: false,
            can_eject: true,
            can_power_off: false,
            removal: Some(StorageDeviceRemoval::Eject),
        };

        let snapshot = merge_storage_device_results(Ok(vec![local]), Ok(vec![portable]), vec![]);

        assert_eq!(snapshot.devices.len(), 2);
        assert!(snapshot.provider_failures.is_empty());
    }

    #[test]
    fn provider_merge_keeps_successful_devices_when_other_provider_fails() {
        let device = StorageDevice {
            id: StorageDeviceId::UdisksObject("disk".to_owned()),
            uuid: None,
            label: "Disk".to_owned(),
            device_path: Some(PathBuf::from("/dev/sdb1")),
            filesystem_type: "vfat".to_owned(),
            size_bytes: 1,
            mount_state: StorageDeviceMountState::Unmounted,
            access: StorageDeviceAccess::LocalFilesystem,
            is_removable: true,
            can_mount: true,
            can_unmount: false,
            can_eject: false,
            can_power_off: false,
            removal: None,
        };
        let snapshot = merge_storage_device_results(
            Ok(vec![device]),
            Err("GVfs backend unavailable".to_owned()),
            vec![],
        );

        assert_eq!(snapshot.devices.len(), 1);
        assert_eq!(snapshot.provider_failures.len(), 1);
        assert_eq!(
            snapshot.provider_failures[0].provider,
            StorageDeviceProvider::Gvfs
        );
    }

    #[test]
    fn provider_merge_keeps_both_provider_failures() {
        let snapshot = merge_storage_device_results(
            Err("UDisks unavailable".to_owned()),
            Err("GVfs unavailable".to_owned()),
            vec![],
        );

        assert!(snapshot.devices.is_empty());
        assert_eq!(snapshot.provider_failures.len(), 2);
    }

    #[tokio::test]
    async fn slow_gvfs_device_load_times_out_and_reports_provider_failure() {
        let mut deferred = false;
        let outcome = load_gvfs_storage_devices_with_timeout(
            Duration::from_millis(20),
            true,
            std::future::pending(),
            || deferred = true,
        )
        .await;
        assert!(
            outcome.is_err(),
            "timeout must be surfaced instead of silently returning an empty list"
        );
        assert!(
            deferred,
            "cold-start timeout during initialization should schedule a deferred refresh"
        );

        let local = StorageDevice {
            id: StorageDeviceId::new("/org/freedesktop/UDisks2/block_devices/sda1"),
            label: "Backup".to_owned(),
            device_path: Some(PathBuf::from("/dev/sda1")),
            filesystem_type: "ext4".to_owned(),
            size_bytes: 1_000,
            mount_state: StorageDeviceMountState::Mounted(vec![PathBuf::from("/run/media/backup")]),
            access: StorageDeviceAccess::LocalFilesystem,
            is_removable: true,
            can_mount: false,
            can_unmount: true,
            can_eject: false,
            can_power_off: false,
            removal: None,
        };
        let snapshot = merge_storage_device_results(Ok(vec![local.clone()]), outcome, Vec::new());
        assert_eq!(snapshot.devices, vec![local]);
        assert_eq!(snapshot.provider_failures.len(), 1);
        assert_eq!(
            snapshot.provider_failures[0].provider,
            StorageDeviceProvider::Gvfs
        );

        let mut ready_timeout_deferred = false;
        let ready_timeout = load_gvfs_storage_devices_with_timeout(
            Duration::from_millis(20),
            false,
            std::future::pending(),
            || ready_timeout_deferred = true,
        )
        .await;
        assert!(ready_timeout.is_err());
        assert!(
            !ready_timeout_deferred,
            "timeout after initialization is already ready must not schedule auto-retry"
        );

        let mut error_deferred = false;
        let failed = load_gvfs_storage_devices_with_timeout(
            Duration::from_millis(200),
            true,
            async { Err(gvfs_devices::GvfsDeviceError::ActionUnavailable("test")) },
            || error_deferred = true,
        )
        .await;
        assert!(failed.is_err());
        assert!(!error_deferred);
    }
}
