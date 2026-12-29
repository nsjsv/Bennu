//! 加密分区（UDisks `Encrypted` 接口，LUKS 等）：在设备列表里怎么成行，解锁、上锁，密码进钥匙串。
//!
//! 一个加密分区始终只占一行，身份是承载它的块设备：锁着时显示它自己，解锁后显示、挂载的是解锁出来的
//! 明文设备（和 GVfs `should_include_volume` 一样），明文设备本身不再单独成行。

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;

use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use udisks2::filesystem::FilesystemProxy;
use udisks2::zbus::names::OwnedInterfaceName;
use udisks2::zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue};
use udisks2::{standard_options, Client};

use crate::mount_users::programs_using;
use crate::secret_tool::{password_from_lookup_stdout, stderr_text, SECRET_TOOL};
use crate::storage_devices::{path_from_udisks_bytes, StorageDeviceError, FILESYSTEM_INTERFACE};

const ENCRYPTED_INTERFACE: &str = "org.freedesktop.UDisks2.Encrypted";
const BLOCK_INTERFACE: &str = "org.freedesktop.UDisks2.Block";
/// 和 GVfs 存加密分区密码的方案（`org.gnome.GVfs.Luks.Password`）互通：它只按这个属性找，
/// 不比方案名，所以在 GNOME 里记住的密码这里也能用，反过来也一样。
const PASSPHRASE_UUID_ATTRIBUTE: &str = "gvfs-luks-uuid";
const PASSPHRASE_SCHEMA: &str = "org.gnome.GVfs.Luks.Password";

pub(crate) type ManagedInterfaces = HashMap<OwnedInterfaceName, HashMap<String, OwnedValue>>;

/// 一个 UDisks 对象在设备列表里算什么。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum UdisksRowKind {
    /// 普通文件系统。
    Filesystem,
    /// 加密分区：锁着时 `cleartext` 为 None，解锁后是明文设备。
    Encrypted { cleartext: Option<OwnedObjectPath> },
    /// 不成行：既没有文件系统也不是加密分区，或者是加密分区解锁出来的明文设备（由承载它的那一行代表）。
    Skipped,
}

pub(crate) fn udisks_row_kind(interfaces: &ManagedInterfaces) -> UdisksRowKind {
    if let Some(encrypted) = interface(interfaces, ENCRYPTED_INTERFACE) {
        return UdisksRowKind::Encrypted {
            cleartext: object_path_property(encrypted, "CleartextDevice"),
        };
    }
    if interface(interfaces, FILESYSTEM_INTERFACE).is_none() {
        return UdisksRowKind::Skipped;
    }
    let unlocked_from_encrypted = interface(interfaces, BLOCK_INTERFACE)
        .and_then(|block| object_path_property(block, "CryptoBackingDevice"))
        .is_some();
    if unlocked_from_encrypted {
        UdisksRowKind::Skipped
    } else {
        UdisksRowKind::Filesystem
    }
}

pub(crate) fn has_filesystem(interfaces: &ManagedInterfaces) -> bool {
    interface(interfaces, FILESYSTEM_INTERFACE).is_some()
}

fn interface<'a>(
    interfaces: &'a ManagedInterfaces,
    name: &str,
) -> Option<&'a HashMap<String, OwnedValue>> {
    interfaces
        .iter()
        .find(|(key, _)| key.as_str() == name)
        .map(|(_, properties)| properties)
}

/// D-Bus 里对象路径属性的「没有」写成根路径 `/`。
fn object_path_property(
    properties: &HashMap<String, OwnedValue>,
    name: &str,
) -> Option<OwnedObjectPath> {
    let path = properties
        .get(name)?
        .downcast_ref::<ObjectPath<'_>>()
        .ok()?;
    (path.as_str() != "/").then(|| path.into())
}

/// 设备行在 UDisks 上对应的卷：普通文件系统，或者加密分区（解锁后带明文设备）。
pub(crate) enum UdisksVolume {
    Plain(udisks2::Object),
    Encrypted {
        encrypted: udisks2::Object,
        cleartext: Option<udisks2::Object>,
    },
}

impl UdisksVolume {
    pub(crate) async fn resolve(
        client: &Client,
        object_path: String,
    ) -> Result<Self, StorageDeviceError> {
        let object = client.object(object_path)?;
        let encrypted = match object.encrypted().await {
            Ok(encrypted) => encrypted,
            Err(udisks2::Error::Zbus(udisks2::zbus::Error::InterfaceNotFound)) => {
                return Ok(Self::Plain(object));
            }
            Err(error) => return Err(error.into()),
        };
        let cleartext = encrypted.cleartext_device().await?;
        let cleartext = if cleartext.as_str() == "/" {
            None
        } else {
            Some(client.object(cleartext)?)
        };
        Ok(Self::Encrypted {
            encrypted: object,
            cleartext,
        })
    }

    /// 这一行自己的块设备：普通分区，或加密分区的承载设备（找所在硬盘、弹出都用它）。
    pub(crate) fn device(&self) -> &udisks2::Object {
        match self {
            Self::Plain(object)
            | Self::Encrypted {
                encrypted: object, ..
            } => object,
        }
    }

    /// 要挂载的文件系统所在的块设备；锁着的加密分区没有。
    fn content(&self) -> Option<&udisks2::Object> {
        match self {
            Self::Plain(object) => Some(object),
            Self::Encrypted { cleartext, .. } => cleartext.as_ref(),
        }
    }

    /// 一块硬盘上所有的卷：断电、弹出要它们全都卸了、锁上。
    pub(crate) async fn on_drive(
        client: &Client,
        drive: &OwnedObjectPath,
    ) -> Result<Vec<Self>, StorageDeviceError> {
        let objects = client.object_manager().get_managed_objects().await?;
        let mut volumes = Vec::new();
        for (path, interfaces) in &objects {
            let on_drive = interface(interfaces, BLOCK_INTERFACE)
                .and_then(|block| object_path_property(block, "Drive"));
            if on_drive.as_ref() == Some(drive)
                && udisks_row_kind(interfaces) != UdisksRowKind::Skipped
            {
                volumes.push(Self::resolve(client, path.to_string()).await?);
            }
        }
        Ok(volumes)
    }

    pub(crate) async fn mount(&self) -> Result<PathBuf, StorageDeviceError> {
        let content = self.content().ok_or(StorageDeviceError::Locked)?;
        mount_if_filesystem(content)
            .await?
            .ok_or(StorageDeviceError::NoFilesystem)
    }

    /// 卸载文件系统；加密分区接着重新上锁——GVfs、Solid 卸载加密卷都这样，
    /// 不然拔盘前还得另找地方上锁。
    pub(crate) async fn unmount(&self) -> Result<(), StorageDeviceError> {
        if let Some(content) = self.content() {
            if let Some(filesystem) = optional_filesystem(content).await? {
                let mount_points = filesystem.mount_points().await?;
                if !mount_points.is_empty() {
                    match call_udisks(filesystem.inner(), "Unmount").await {
                        Err(StorageDeviceError::Busy { .. }) => {
                            let folders = mount_points
                                .into_iter()
                                .filter_map(path_from_udisks_bytes)
                                .collect();
                            return Err(StorageDeviceError::Busy {
                                programs: programs_using(folders).await,
                            });
                        }
                        unmounted => unmounted?,
                    }
                }
            }
        }
        if let Self::Encrypted {
            encrypted,
            cleartext: Some(_),
        } = self
        {
            call_udisks::<()>(encrypted.encrypted().await?.inner(), "Lock").await?;
        }
        Ok(())
    }

    /// 用密码解锁并挂载里面的文件系统；里面不是能直接挂载的文件系统（LVM 等）时返回
    /// None，也不再上锁（里面的卷照常出现在设备里）。已经被别处解锁了就直接挂载。
    async fn unlock_and_mount(
        &self,
        client: &Client,
        passphrase: &str,
    ) -> Result<Option<PathBuf>, StorageDeviceError> {
        let encrypted = match self {
            Self::Plain(_) => {
                return Err(StorageDeviceError::ActionUnavailable(
                    "device is not encrypted",
                ))
            }
            Self::Encrypted {
                cleartext: Some(cleartext),
                ..
            } => return mount_if_filesystem(cleartext).await,
            Self::Encrypted {
                encrypted,
                cleartext: None,
            } => encrypted,
        };
        let proxy = encrypted.encrypted().await?;
        let cleartext: OwnedObjectPath = proxy
            .inner()
            .call("Unlock", &(passphrase, standard_options(false)))
            .await
            .map_err(|error| match udisks_error(error) {
                StorageDeviceError::Refused(message) => StorageDeviceError::Unlock(message),
                error => error,
            })?;
        mount_if_filesystem(&client.object(cleartext)?).await
    }

    async fn uuid(&self) -> Result<String, StorageDeviceError> {
        Ok(self.device().block().await?.id_uuid().await?)
    }

    async fn device_name(&self) -> String {
        match self.device().block().await {
            Ok(block) => block
                .preferred_device()
                .await
                .ok()
                .map(|bytes| {
                    String::from_utf8_lossy(&bytes)
                        .trim_end_matches('\0')
                        .to_owned()
                })
                .unwrap_or_default(),
            Err(_) => String::new(),
        }
    }
}

async fn optional_filesystem(
    object: &udisks2::Object,
) -> Result<Option<FilesystemProxy<'static>>, StorageDeviceError> {
    match object.filesystem().await {
        Ok(filesystem) => Ok(Some(filesystem)),
        Err(udisks2::Error::Zbus(udisks2::zbus::Error::InterfaceNotFound)) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

async fn mount_if_filesystem(
    object: &udisks2::Object,
) -> Result<Option<PathBuf>, StorageDeviceError> {
    let Some(filesystem) = optional_filesystem(object).await? else {
        return Ok(None);
    };
    let path: String = call_udisks(filesystem.inner(), "Mount").await?;
    Ok(Some(PathBuf::from(path)))
}

/// 让 UDisks 做一件只带标准选项的事。直接调方法：udisks2 crate 把错误转成枚举时丢掉了原话，
/// 挂不上、弹不出的原因只有原话里有。
pub(crate) async fn call_udisks<Reply>(
    proxy: &udisks2::zbus::Proxy<'_>,
    method: &'static str,
) -> Result<Reply, StorageDeviceError>
where
    Reply: for<'d> udisks2::zbus::zvariant::DynamicDeserialize<'d>,
{
    proxy
        .call(method, &(standard_options(false),))
        .await
        .map_err(udisks_error)
}

fn udisks_error(error: udisks2::zbus::Error) -> StorageDeviceError {
    let udisks2::zbus::Error::MethodError(name, Some(message), _) = &error else {
        return StorageDeviceError::Dbus(error);
    };
    match name.strip_prefix("org.freedesktop.UDisks2.Error.") {
        Some("DeviceBusy") => StorageDeviceError::Busy {
            programs: Vec::new(),
        },
        Some("NotAuthorizedDismissed") => StorageDeviceError::Dismissed,
        Some("NotAuthorized" | "NotAuthorizedCanObtain") => StorageDeviceError::NotAuthorized,
        Some(_) => StorageDeviceError::Refused(message.clone()),
        None => StorageDeviceError::Dbus(error),
    }
}

/// 点锁着的分区时先试钥匙串里存的密码。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SavedPassphraseUnlock {
    /// 钥匙串里没存这个分区的密码。
    NotSaved,
    /// 用存的密码解开了：挂载点；里面没有能直接挂载的文件系统时为 None。
    Unlocked(Option<PathBuf>),
    /// 存的密码解不开（密码改过等），附 UDisks 的原话。
    Rejected(String),
    /// 钥匙串读不了（没有在跑、用户没给它解锁），附原因；自己输密码照样能解。
    KeyringUnavailable(String),
}

/// 解锁框里勾没勾「记住密码」。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PassphraseRetention {
    Forget,
    Remember,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnlockedStorageDevice {
    /// 挂载点；里面没有能直接挂载的文件系统时为 None。
    pub mount_path: Option<PathBuf>,
    /// 解锁成功了但密码没存进钥匙串：原因。
    pub retention_failure: Option<String>,
}

pub(crate) async fn unlock_with_saved_passphrase(
    client: &Client,
    volume: &UdisksVolume,
) -> Result<SavedPassphraseUnlock, StorageDeviceError> {
    let passphrase = match lookup_passphrase(&volume.uuid().await?).await {
        Ok(Some(passphrase)) => passphrase,
        Ok(None) => return Ok(SavedPassphraseUnlock::NotSaved),
        Err(reason) => return Ok(SavedPassphraseUnlock::KeyringUnavailable(reason)),
    };
    match volume.unlock_and_mount(client, &passphrase).await {
        Ok(mount_path) => Ok(SavedPassphraseUnlock::Unlocked(mount_path)),
        Err(StorageDeviceError::Unlock(message)) => Ok(SavedPassphraseUnlock::Rejected(message)),
        Err(error) => Err(error),
    }
}

pub(crate) async fn unlock(
    client: &Client,
    volume: &UdisksVolume,
    passphrase: &str,
    retention: PassphraseRetention,
) -> Result<UnlockedStorageDevice, StorageDeviceError> {
    let mount_path = volume.unlock_and_mount(client, passphrase).await?;
    let retention_failure = match retention {
        PassphraseRetention::Forget => None,
        PassphraseRetention::Remember => {
            let label = format!("Encryption passphrase for {}", volume.device_name().await);
            match volume.uuid().await {
                Ok(uuid) => store_passphrase(&uuid, &label, passphrase).await.err(),
                Err(error) => Some(error.to_string()),
            }
        }
    };
    Ok(UnlockedStorageDevice {
        mount_path,
        retention_failure,
    })
}

async fn lookup_passphrase(uuid: &str) -> Result<Option<String>, String> {
    if uuid.is_empty() {
        return Ok(None);
    }
    let output = match Command::new(SECRET_TOOL)
        .args(["lookup", PASSPHRASE_UUID_ATTRIBUTE, uuid])
        .output()
        .await
    {
        Ok(output) => output,
        // 没装 `secret-tool`（可选的依赖）就从来没存过。
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    if !output.status.success() {
        // 没存过时 secret-tool 静默退出 1；有报错文字才是钥匙串本身出了问题。
        let stderr = stderr_text(&output);
        return if stderr.is_empty() {
            Ok(None)
        } else {
            Err(stderr)
        };
    }
    Ok(password_from_lookup_stdout(&output.stdout))
}

async fn store_passphrase(uuid: &str, label: &str, passphrase: &str) -> Result<(), String> {
    if uuid.is_empty() {
        return Err("the encrypted volume has no UUID".to_owned());
    }
    let mut child = Command::new(SECRET_TOOL)
        .args([
            "store",
            &format!("--label={label}"),
            "xdg:schema",
            PASSPHRASE_SCHEMA,
            PASSPHRASE_UUID_ATTRIBUTE,
            uuid,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| "secret-tool stdin was unavailable".to_owned())?;
    stdin
        .write_all(passphrase.as_bytes())
        .await
        .map_err(|error| error.to_string())?;
    drop(stdin);
    let output = child
        .wait_with_output()
        .await
        .map_err(|error| error.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        Err(stderr_text(&output))
    }
}

#[cfg(test)]
#[path = "encrypted_volumes_tests.rs"]
mod tests;
