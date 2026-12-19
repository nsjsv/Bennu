use std::cell::RefCell;
use std::fmt;
use std::path::PathBuf;
use std::rc::Rc;

use gio::glib;
use gio::prelude::{FileExt, MountExt, VfsExt};
use thiserror::Error;

use crate::encrypted_volumes::PassphraseRetention;
use crate::gio_runtime::GioRuntimeError;

mod answers;
mod locations;
mod neighborhood;
mod uri;
use answers::{mount_operation, UnansweredPrompt};
pub use answers::{LoginPrompt, MountAnswers, MountLogin, MountQuestion, QuestionAnswer};
pub use locations::{
    load_mounted_network_locations, mount_network_location, unmount_network_location,
    MountedNetworkLocation, NetworkLocation,
};
pub use neighborhood::{
    connect_network_neighborhood, list_network_neighborhood, network_neighborhood_listings,
    NetworkNeighbor, NetworkNeighborhood, NetworkTarget,
};
use uri::parse_network_uri;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NetworkConnectionId(String);

impl NetworkConnectionId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for NetworkConnectionId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkProtocol {
    Smb,
    WebDav,
    Sftp,
    Ftp,
    Nfs,
}

impl NetworkProtocol {
    pub const ALL: [Self; 5] = [Self::Smb, Self::WebDav, Self::Sftp, Self::Ftp, Self::Nfs];

    /// 地址的 scheme 是哪种协议（地址栏、局域网里来的地址按它认）。
    pub fn for_scheme(scheme: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|protocol| protocol.mount_scheme(scheme).is_some())
    }

    pub fn from_config_value(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|protocol| protocol.config_value() == value)
    }

    pub fn config_value(self) -> &'static str {
        match self {
            Self::Smb => "smb",
            Self::WebDav => "webdav",
            Self::Sftp => "sftp",
            Self::Ftp => "ftp",
            Self::Nfs => "nfs",
        }
    }

    /// 界面上的协议名（不翻译）。
    pub fn label(self) -> &'static str {
        match self {
            Self::Smb => "SMB",
            Self::WebDav => "WebDAV",
            Self::Sftp => "SFTP",
            Self::Ftp => "FTP",
            Self::Nfs => "NFS",
        }
    }

    /// 新建连接时地址框里预填的开头。
    pub fn uri_prefix(self) -> &'static str {
        match self {
            Self::Smb => "smb://",
            Self::WebDav => "https://",
            Self::Sftp => "sftp://",
            Self::Ftp => "ftp://",
            Self::Nfs => "nfs://",
        }
    }

    /// 整台服务器挂成一个挂载（SFTP、FTP、NFS），还是一个共享、一个网址一个挂载（SMB、WebDAV）。
    pub(super) fn mounts_whole_server(self) -> bool {
        matches!(self, Self::Sftp | Self::Ftp | Self::Nfs)
    }

    fn mount_scheme(self, scheme: &str) -> Option<&'static str> {
        match self {
            Self::Smb if scheme == "smb" => Some("smb"),
            Self::WebDav => match scheme {
                "dav" | "http" => Some("dav"),
                "davs" | "https" => Some("davs"),
                _ => None,
            },
            Self::Sftp if scheme == "sftp" => Some("sftp"),
            Self::Ftp => match scheme {
                "ftp" => Some("ftp"),
                "ftps" => Some("ftps"),
                _ => None,
            },
            Self::Nfs if scheme == "nfs" => Some("nfs"),
            _ => None,
        }
    }

    fn backend_name(self) -> &'static str {
        match self {
            Self::Smb => "gvfs-smb",
            Self::WebDav => "gvfs-dav",
            Self::Sftp => "gvfs-sftp",
            Self::Ftp => "gvfs",
            Self::Nfs => "gvfs-nfs",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkConnection {
    pub id: NetworkConnectionId,
    pub label: String,
    pub protocol: NetworkProtocol,
    pub uri: String,
}

impl NetworkConnection {
    pub fn new(
        id: NetworkConnectionId,
        label: impl Into<String>,
        protocol: NetworkProtocol,
        uri: impl Into<String>,
    ) -> Result<Self, NetworkMountError> {
        let uri = normalize_network_connection_uri(protocol, &uri.into())?;
        Ok(Self {
            id,
            label: label.into(),
            protocol,
            uri,
        })
    }

    pub fn new_with_username(
        id: NetworkConnectionId,
        label: impl Into<String>,
        protocol: NetworkProtocol,
        uri: impl Into<String>,
        username: Option<String>,
    ) -> Result<Self, NetworkMountError> {
        let uri = normalize_network_connection_uri(protocol, &uri.into())?;
        let parts = parse_network_uri(&uri)?;
        Ok(Self {
            id,
            label: label.into(),
            protocol,
            uri: parts.to_uri_with_username(
                protocol
                    .mount_scheme(&parts.scheme)
                    .unwrap_or(parts.canonical_scheme()),
                username.as_deref(),
            ),
        })
    }

    pub fn label_or_default(&self) -> String {
        let label = self.label.trim();
        if label.is_empty() {
            network_connection_label_from_uri(&self.uri)
        } else {
            label.to_owned()
        }
    }

    pub fn username(&self) -> Option<String> {
        parse_network_uri(&self.uri)
            .ok()
            .and_then(|parts| parts.username())
    }

    pub fn location(&self) -> NetworkLocation {
        NetworkLocation {
            protocol: self.protocol,
            uri: self.uri.clone(),
        }
    }

    pub fn uri_without_username(&self) -> String {
        parse_network_uri(&self.uri)
            .map(|parts| parts.uri_without_username(parts.canonical_scheme()))
            .unwrap_or_else(|_| self.uri.clone())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworkMountState {
    Disconnected,
    Connecting,
    Mounted(PathBuf),
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MountedNetworkConnection {
    pub connection: NetworkConnection,
    pub mount_path: PathBuf,
}

#[derive(Clone, PartialEq, Eq)]
pub struct NetworkMountCredentials {
    pub username: Option<String>,
    pub password: String,
}

impl NetworkMountCredentials {
    pub fn new(username: Option<String>, password: impl Into<String>) -> Self {
        Self {
            username: username
                .map(|username| username.trim().to_owned())
                .filter(|username| !username.is_empty()),
            password: password.into(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.password.is_empty()
    }
}

impl fmt::Debug for NetworkMountCredentials {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("NetworkMountCredentials")
            .field("username", &self.username)
            .field(
                "password",
                if self.password.is_empty() {
                    &"<empty>"
                } else {
                    &"<redacted>"
                },
            )
            .finish()
    }
}

/// 挂载失败按 GIO 错误码分类，与系统界面语言无关；`source` 的消息由 GVfs 按系统语言给出，
/// 原样留给用户看。
#[derive(Debug, Error)]
pub enum NetworkMountError {
    #[error("invalid network URI {uri:?}: {message}")]
    InvalidUri { uri: String, message: String },
    #[error(transparent)]
    Runtime(#[from] GioRuntimeError),
    #[error("{uri:?} cannot be mounted: GVfs is not running for Bennu; install gvfs and start Bennu again")]
    GvfsNotRunning { uri: String },
    #[error("{backend} backend is unavailable for {uri:?}: {source}")]
    BackendUnavailable {
        uri: String,
        backend: &'static str,
        #[source]
        source: glib::Error,
    },
    #[error("could not sign in to {uri:?}: {source}")]
    AuthenticationFailed {
        uri: String,
        #[source]
        source: glib::Error,
    },
    #[error("{uri:?} needs a user name and password")]
    LoginRequired { uri: String, prompt: LoginPrompt },
    #[error("mounting {uri:?} asks: {}", question.message)]
    QuestionAsked {
        uri: String,
        question: MountQuestion,
    },
    #[error("could not mount {uri:?}: {source}")]
    MountFailed {
        uri: String,
        #[source]
        source: glib::Error,
    },
    #[error("could not list {uri:?}: {source}")]
    ListingFailed {
        uri: String,
        #[source]
        source: glib::Error,
    },
    #[error("{uri:?} is not mounted")]
    NotMounted { uri: String },
    #[error("could not unmount {uri:?}: {source}")]
    UnmountFailed {
        uri: String,
        #[source]
        source: glib::Error,
    },
    #[error("{uri:?} is mounted but has no local path; GVfs FUSE may not be running")]
    MountPathUnavailable { uri: String },
}

/// 网络挂载的现状：保存的连接各自挂没挂，以及正挂着、但不是哪个保存的连接的位置
/// （地址栏里连的、别的程序连的）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NetworkMounts {
    pub states: Vec<(NetworkConnectionId, NetworkMountState)>,
    pub unsaved: Vec<MountedNetworkLocation>,
}

pub async fn load_network_mounts(
    connections: Vec<NetworkConnection>,
) -> Result<NetworkMounts, NetworkMountError> {
    let mounted = load_mounted_network_locations().await?;
    let states = connections
        .iter()
        .map(|connection| {
            let location = connection.location();
            let state = match mounted.iter().find(|mounted| mounted.belongs_to(&location)) {
                // 连接的地址可能在挂载里面（SFTP 远端目录、SMB 子目录）：取它自己的路径。
                Some(_) => NetworkMountState::Mounted(location.local_path()?),
                None => NetworkMountState::Disconnected,
            };
            Ok((connection.id.clone(), state))
        })
        .collect::<Result<_, NetworkMountError>>()?;
    Ok(NetworkMounts {
        states,
        unsaved: unsaved_locations(mounted, &connections),
    })
}

fn unsaved_locations(
    mounted: Vec<MountedNetworkLocation>,
    connections: &[NetworkConnection],
) -> Vec<MountedNetworkLocation> {
    mounted
        .into_iter()
        .filter(|mounted| {
            !connections
                .iter()
                .any(|connection| mounted.belongs_to(&connection.location()))
        })
        .collect()
}

pub async fn mount_network_connection(
    connection: NetworkConnection,
) -> Result<MountedNetworkConnection, NetworkMountError> {
    mount_network_connection_with_credentials(connection, None).await
}

/// 侧栏里保存的连接：密码由我们自己存在钥匙串里（按连接），所以不让 GVfs 再存一份。
pub async fn mount_network_connection_with_credentials(
    connection: NetworkConnection,
    credentials: Option<NetworkMountCredentials>,
) -> Result<MountedNetworkConnection, NetworkMountError> {
    validate_network_connection_uri(connection.protocol, &connection.uri)?;
    let location = NetworkLocation {
        protocol: connection.protocol,
        uri: mount_uri_for_credentials(&connection, credentials.as_ref())?,
    };
    let answers = MountAnswers {
        login: credentials.map(|credentials| MountLogin::User {
            username: credentials.username,
            domain: None,
            password: credentials.password,
            retention: PassphraseRetention::Forget,
        }),
        question: None,
    };
    let mount_path = mount_network_location(location, answers).await?;
    Ok(MountedNetworkConnection {
        connection,
        mount_path,
    })
}

/// 挂上 `uri` 所在的卷，已经挂着也算成功。提问按 `answers` 回答，没回答的放进错误。
/// `backend` 是负责它的 GVfs 包，没装时报出来。只能在 GIO 线程上调用。
async fn mount_enclosing_volume(
    uri: &str,
    backend: &'static str,
    answers: MountAnswers,
) -> Result<(), NetworkMountError> {
    if !gvfs_serves_this_process() {
        return Err(NetworkMountError::GvfsNotRunning {
            uri: uri.to_owned(),
        });
    }
    let unanswered = Rc::new(RefCell::new(None));
    let operation = mount_operation(answers, unanswered.clone());
    gio::File::for_uri(uri)
        .mount_enclosing_volume_future(gio::MountMountFlags::NONE, Some(&operation))
        .await
        .or_else(already_mounted_is_success)
        .map_err(|error| classify_mount_error(uri, backend, error, unanswered.take()))
}

/// GIO 只在进程里第一次用到时选一次 VFS：那时会话总线连不上、或 GVfs 还没装（装了 gvfs-smb 才一起装上），
/// 这个进程就一直用本地 VFS，网络地址全成了挂不上的空文件，报的错和「后端没装」分不开（issue #36：装了
/// gvfs-smb 还说没装）。本地 VFS 认的地址和默认的一样多，就是没接上 GVfs。
fn gvfs_serves_this_process() -> bool {
    gio::Vfs::default().supported_uri_schemes() != gio::Vfs::local().supported_uri_schemes()
}

/// 位置已经挂载是幂等成功，直接取它的本地路径。
fn already_mounted_is_success(error: glib::Error) -> Result<(), glib::Error> {
    if error.matches(gio::IOErrorEnum::AlreadyMounted) {
        Ok(())
    } else {
        Err(error)
    }
}

/// 显式挂载网络位置时，`NotMounted` 指 GVfs 找不到对应后端，不是查询时的“尚未挂载”。
/// `FailedHandled` 表示提问被放弃，原因由 `unanswered` 给出。
fn classify_mount_error(
    uri: &str,
    backend: &'static str,
    source: glib::Error,
    unanswered: Option<UnansweredPrompt>,
) -> NetworkMountError {
    let uri = uri.to_owned();
    match source.kind::<gio::IOErrorEnum>() {
        Some(
            gio::IOErrorEnum::NotMounted
            | gio::IOErrorEnum::NotSupported
            | gio::IOErrorEnum::NotMountableFile,
        ) => NetworkMountError::BackendUnavailable {
            uri,
            backend,
            source,
        },
        Some(gio::IOErrorEnum::PermissionDenied) => {
            NetworkMountError::AuthenticationFailed { uri, source }
        }
        Some(gio::IOErrorEnum::FailedHandled) => match unanswered {
            Some(UnansweredPrompt::Login(prompt)) => {
                NetworkMountError::LoginRequired { uri, prompt }
            }
            Some(UnansweredPrompt::Question(question)) => {
                NetworkMountError::QuestionAsked { uri, question }
            }
            None => NetworkMountError::MountFailed { uri, source },
        },
        _ => NetworkMountError::MountFailed { uri, source },
    }
}

pub async fn unmount_network_connection(
    connection: NetworkConnection,
) -> Result<(), NetworkMountError> {
    validate_network_connection_uri(connection.protocol, &connection.uri)?;
    unmount_network_location(connection.location()).await
}

fn mount_uris(mount: &gio::Mount) -> [String; 2] {
    [
        mount.root().uri().to_string(),
        mount.default_location().uri().to_string(),
    ]
}

fn mount_uri_for_credentials(
    connection: &NetworkConnection,
    credentials: Option<&NetworkMountCredentials>,
) -> Result<String, NetworkMountError> {
    let parts = parse_network_uri(&connection.uri)?;
    let username = credentials
        .and_then(|credentials| credentials.username.as_deref())
        .map(str::to_owned)
        .or_else(|| parts.username());
    if credentials.is_some_and(|credentials| !credentials.password.is_empty()) && username.is_none()
    {
        return Err(NetworkMountError::InvalidUri {
            uri: connection.uri.clone(),
            message: "username is required when a password is provided".to_owned(),
        });
    }
    Ok(parts.to_uri_with_username(parts.canonical_scheme(), username.as_deref()))
}

pub fn validate_network_connection_uri(
    protocol: NetworkProtocol,
    uri: &str,
) -> Result<(), NetworkMountError> {
    normalize_network_connection_uri(protocol, uri).map(|_| ())
}

pub fn normalize_network_connection_uri(
    protocol: NetworkProtocol,
    uri: &str,
) -> Result<String, NetworkMountError> {
    let parts = parse_network_uri(uri)?;
    let Some(mount_scheme) = protocol.mount_scheme(&parts.scheme) else {
        return Err(NetworkMountError::InvalidUri {
            uri: uri.to_owned(),
            message: format!("scheme is not valid for {}", protocol.config_value()),
        });
    };
    if parts.host.is_empty() {
        return Err(NetworkMountError::InvalidUri {
            uri: uri.to_owned(),
            message: "host is empty".to_owned(),
        });
    }
    if parts.has_password {
        return Err(NetworkMountError::InvalidUri {
            uri: uri.to_owned(),
            message: "passwords must not be stored in network connection URIs".to_owned(),
        });
    }
    if protocol == NetworkProtocol::Smb && parts.path_segments.is_empty() {
        return Err(NetworkMountError::InvalidUri {
            uri: uri.to_owned(),
            message: "SMB URI must include a share name".to_owned(),
        });
    }
    Ok(parts.to_uri(mount_scheme))
}

fn network_connection_label_from_uri(uri: &str) -> String {
    parse_network_uri(uri)
        .map(|parts| match parts.path_segments.last() {
            Some(segment) => segment.clone(),
            None => parts.host,
        })
        .unwrap_or_else(|_| uri.to_owned())
}

fn network_uris_match(left: &str, right: &str) -> bool {
    match (parse_network_uri(left), parse_network_uri(right)) {
        (Ok(left), Ok(right)) => left.normalized() == right.normalized(),
        _ => false,
    }
}

fn server_mount_users_match(connection_user: Option<&str>, mount_user: Option<&str>) -> bool {
    match (connection_user, mount_user) {
        (Some(connection_user), Some(mount_user)) => connection_user == mount_user,
        (None, None) => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests;
