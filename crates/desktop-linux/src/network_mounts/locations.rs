//! 网络位置：协议加地址。侧栏里保存的连接、地址栏里打的地址、局域网里点的共享都是它；挂载、
//! 卸载、列出正挂着的只有这一套。

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gio::prelude::{FileExt, MountExt, VolumeMonitorExt};

use super::answers::{mount_operation, MountAnswers};
use super::uri::parse_network_uri;
use super::{
    already_mounted_is_success, classify_mount_error, mount_uris,
    network_connection_label_from_uri, network_uris_match, normalize_network_connection_uri,
    server_mount_users_match, NetworkMountError, NetworkProtocol,
};
use crate::gio_runtime::run_on_gio_thread;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkLocation {
    pub protocol: NetworkProtocol,
    pub uri: String,
}

impl NetworkLocation {
    /// 地址栏、局域网里来的地址：按 scheme 认协议并规范化；地址里带密码的不收。
    pub fn parse(text: &str) -> Result<Self, NetworkMountError> {
        let parts = parse_network_uri(text)?;
        let protocol = NetworkProtocol::for_scheme(&parts.scheme).ok_or_else(|| {
            NetworkMountError::InvalidUri {
                uri: text.trim().to_owned(),
                message: format!("{}:// is not a network location", parts.scheme),
            }
        })?;
        Ok(Self {
            protocol,
            uri: normalize_network_connection_uri(protocol, text)?,
        })
    }

    pub fn label(&self) -> String {
        network_connection_label_from_uri(&self.uri)
    }

    /// 地址里写的用户名（`sftp://ym@box/`）。
    pub fn username(&self) -> Option<String> {
        parse_network_uri(&self.uri)
            .ok()
            .and_then(|parts| parts.username())
    }

    /// 某个挂载的地址是不是这个位置的：SFTP、FTP、NFS 整台服务器挂成一个挂载，同一台机器、
    /// 同一个用户就算；SMB、WebDAV 一个共享、一个网址一个挂载。
    pub(super) fn matches_mounted_uri(&self, mount_uri: &str) -> bool {
        if !self.protocol.mounts_whole_server() {
            return network_uris_match(&self.uri, mount_uri);
        }
        match (parse_network_uri(&self.uri), parse_network_uri(mount_uri)) {
            (Ok(location), Ok(mount)) => {
                location.canonical_scheme() == mount.canonical_scheme()
                    && location.host == mount.host
                    && server_mount_users_match(
                        location.username().as_deref(),
                        mount.username().as_deref(),
                    )
            }
            _ => false,
        }
    }

    /// 挂着时它在 GVfs FUSE 下的本地路径：GVfs 位置的 `File::path()` 就是（含 SMB 子目录、
    /// SFTP 远端路径），不扫 FUSE 目录、不轮询。
    pub(super) fn local_path(&self) -> Result<PathBuf, NetworkMountError> {
        gio::File::for_uri(&self.uri).path().ok_or_else(|| {
            NetworkMountError::MountPathUnavailable {
                uri: self.uri.clone(),
            }
        })
    }
}

/// 挂载并返回本地路径。没有回答的提问（要登录、问问题）原样放进错误，界面问了用户再带着
/// 回答重试。
pub async fn mount_network_location(
    location: NetworkLocation,
    answers: MountAnswers,
) -> Result<PathBuf, NetworkMountError> {
    run_on_gio_thread(move |_| async move {
        let file = gio::File::for_uri(&location.uri);
        let unanswered = Rc::new(RefCell::new(None));
        let operation = mount_operation(answers, unanswered.clone());
        file.mount_enclosing_volume_future(gio::MountMountFlags::NONE, Some(&operation))
            .await
            .or_else(already_mounted_is_success)
            .map_err(|error| classify_mount_error(&location, error, unanswered.take()))?;
        location.local_path()
    })
    .await?
}

pub async fn unmount_network_location(location: NetworkLocation) -> Result<(), NetworkMountError> {
    run_on_gio_thread(move |monitor| async move {
        let mount = monitor
            .mounts()
            .into_iter()
            .find(|mount| {
                mount_uris(mount)
                    .iter()
                    .any(|uri| location.matches_mounted_uri(uri))
            })
            .ok_or_else(|| NetworkMountError::NotMounted {
                uri: location.uri.clone(),
            })?;
        mount
            .unmount_with_operation_future(
                gio::MountUnmountFlags::NONE,
                None::<&gio::MountOperation>,
            )
            .await
            .map_err(|source| NetworkMountError::UnmountFailed {
                uri: location.uri.clone(),
                source,
            })
    })
    .await?
}

/// 正挂着的一个网络位置（谁挂的都算：地址栏、别的程序、侧栏里保存的连接）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MountedNetworkLocation {
    pub location: NetworkLocation,
    /// GVfs 给挂载起的名字（「nas 上的 photos」），按系统语言。
    pub label: String,
    pub path: PathBuf,
    /// 挂载默认打开的位置（WebDAV 等可能在根下面），认挂载归属时和根一起比。
    pub default_uri: String,
}

impl MountedNetworkLocation {
    /// 这个挂载是不是 `location` 的（根或默认位置对得上都算）。
    pub(super) fn belongs_to(&self, location: &NetworkLocation) -> bool {
        location.matches_mounted_uri(&self.location.uri)
            || location.matches_mounted_uri(&self.default_uri)
    }
}

pub async fn load_mounted_network_locations(
) -> Result<Vec<MountedNetworkLocation>, NetworkMountError> {
    run_on_gio_thread(move |monitor| async move {
        monitor
            .mounts()
            .into_iter()
            .filter_map(|mount| {
                let root = mount.root();
                let location = NetworkLocation::parse(&root.uri()).ok()?;
                let path = root.path()?;
                Some(MountedNetworkLocation {
                    location,
                    label: mount.name().to_string(),
                    path,
                    default_uri: mount.default_location().uri().to_string(),
                })
            })
            .collect()
    })
    .await
    .map_err(NetworkMountError::from)
}
