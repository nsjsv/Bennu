//! 局域网：像文件夹一样一层层看。整个局域网里是电脑（和工作组），一台电脑里是它的共享。
//!
//! 只用系统 GVfs 的 `network:///`：它汇总 Windows 网络浏览、WS-Discovery 和发行版带了的
//! mDNS，我们不自己发现。这些位置不是文件系统，挂上也没有本地路径：列出来的每一项要么还能
//! 往里看，要么是挂上就能打开的网络位置（共享、SFTP 服务器……）。

use std::hash::{Hash, Hasher};
use std::time::Duration;

use futures_util::stream::{self, Stream, StreamExt};
use gio::glib::{self, MainContext};
use gio::prelude::{FileEnumeratorExt, FileExt, FileExtManual, FileMonitorExt};
use tokio::sync::mpsc;

use super::uri::parse_network_uri;
use super::{mount_enclosing_volume, MountAnswers, NetworkLocation, NetworkMountError};
use crate::gio_runtime::run_on_gio_thread;

/// 发现一台电脑时 GVfs 连着报好几次变化；安静这么久才重列一次。
const CHANGE_SETTLE: Duration = Duration::from_millis(300);
const LISTED_ATTRIBUTES: &str = "standard::name,standard::display-name,standard::target-uri";

/// 局域网里能往里看的一处：整个局域网，或一台电脑、一个工作组。按地址认；名字只给人看
/// （局域网里列出来时 GVfs 给的电脑名，地址里常常只有 IP）。
#[derive(Debug, Clone)]
pub struct NetworkNeighborhood {
    uri: String,
    name: Option<String>,
}

impl PartialEq for NetworkNeighborhood {
    fn eq(&self, other: &Self) -> bool {
        self.uri == other.uri
    }
}

impl Eq for NetworkNeighborhood {}

impl Hash for NetworkNeighborhood {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.uri.hash(state);
    }
}

impl NetworkNeighborhood {
    pub fn whole_network() -> Self {
        Self {
            uri: "network:///".to_owned(),
            name: None,
        }
    }

    /// 只能浏览、挂不成文件夹的地址：`smb://电脑`（没写共享）、`smb://`（所有工作组）、
    /// `network://`，以及 GVfs 发现后端自己的 `wsdd://`、`dns-sd://`。
    pub fn parse(text: &str) -> Option<Self> {
        let parts = parse_network_uri(text).ok()?;
        let browsable = matches!(parts.scheme.as_str(), "smb" | "network" | "wsdd" | "dns-sd");
        (browsable && parts.path_segments.is_empty() && !parts.has_password).then(|| Self {
            uri: format!("{}://{}/", parts.scheme, parts.host),
            name: None,
        })
    }

    pub fn with_name(self, name: Option<String>) -> Self {
        Self { name, ..self }
    }

    pub fn uri(&self) -> &str {
        &self.uri
    }

    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    pub fn is_whole_network(&self) -> bool {
        *self == Self::whole_network()
    }

    /// 上一级：电脑、工作组都在整个局域网里。
    pub fn parent(&self) -> Option<Self> {
        (!self.is_whole_network()).then(Self::whole_network)
    }

    /// 电脑或工作组的名字；整个局域网、所有工作组没有。
    pub fn host(&self) -> Option<String> {
        parse_network_uri(&self.uri)
            .ok()
            .map(|parts| parts.host)
            .filter(|host| !host.is_empty())
    }

    fn backend_name(&self) -> &'static str {
        if self.uri.starts_with("smb:") {
            "gvfs-smb"
        } else {
            "gvfs"
        }
    }
}

/// 网络上能去的一处：还能往里看的，或挂上就能打开的。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworkTarget {
    Neighborhood(NetworkNeighborhood),
    Location(NetworkLocation),
}

impl NetworkTarget {
    /// 地址栏里打的、局域网里列出来的地址。两样都不是时给出当网络位置认的原因（协议不支持、
    /// 带了密码……）。
    pub fn parse(text: &str) -> Result<Self, NetworkMountError> {
        NetworkLocation::parse(text)
            .map(Self::Location)
            .or_else(|error| {
                NetworkNeighborhood::parse(text)
                    .map(Self::Neighborhood)
                    .ok_or(error)
            })
    }
}

/// 局域网里列出来的一项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkNeighbor {
    /// GVfs 给的名字（电脑名、共享名）。
    pub name: String,
    pub target: NetworkTarget,
}

/// 列出一处里的电脑或共享，按名字排。先挂上它（已经挂着就不用）：这里不回答提问，要登录
/// 时报 `LoginRequired`，界面问了用户再用 [`connect_network_neighborhood`] 连。
pub async fn list_network_neighborhood(
    place: NetworkNeighborhood,
) -> Result<Vec<NetworkNeighbor>, NetworkMountError> {
    run_on_gio_thread(move |_| async move {
        mount_enclosing_volume(&place.uri, place.backend_name(), MountAnswers::default()).await?;
        let listing_failed = |source| NetworkMountError::ListingFailed {
            uri: place.uri.clone(),
            source,
        };
        let folder = gio::File::for_uri(&place.uri);
        let children = folder
            .enumerate_children_future(
                LISTED_ATTRIBUTES,
                gio::FileQueryInfoFlags::NONE,
                glib::Priority::DEFAULT,
            )
            .await
            .map_err(listing_failed)?;
        let mut neighbors = Vec::new();
        loop {
            let infos = children
                .next_files_future(64, glib::Priority::DEFAULT)
                .await
                .map_err(listing_failed)?;
            if infos.is_empty() {
                break;
            }
            neighbors.extend(infos.iter().filter_map(|info| neighbor(&folder, info)));
        }
        neighbors.sort_by_cached_key(|neighbor| neighbor.name.to_lowercase());
        Ok(neighbors)
    })
    .await?
}

/// 列出来的项多是指向别处的快捷方式（`target-uri`）；没有时就是它自己。协议不支持的不列。
fn neighbor(folder: &gio::File, info: &gio::FileInfo) -> Option<NetworkNeighbor> {
    let uri = info
        .attribute_string(gio::FILE_ATTRIBUTE_STANDARD_TARGET_URI)
        .map(String::from)
        .unwrap_or_else(|| folder.child(info.name()).uri().into());
    let name: String = info.display_name().into();
    let target = match NetworkTarget::parse(&uri).ok()? {
        NetworkTarget::Neighborhood(place) => {
            NetworkTarget::Neighborhood(place.with_name(Some(name.clone())))
        }
        location => location,
    };
    Some(NetworkNeighbor { name, target })
}

/// 带着用户的回答连上一处（电脑要登录才给看共享时）。
pub async fn connect_network_neighborhood(
    place: NetworkNeighborhood,
    answers: MountAnswers,
) -> Result<(), NetworkMountError> {
    run_on_gio_thread(move |_| async move {
        mount_enclosing_volume(&place.uri, place.backend_name(), answers).await
    })
    .await?
}

/// 一处现在的列表，之后电脑、共享每变一次（发现了新电脑、有的离开了）再列一次。列不出来
/// 就只有这一项：界面让用户重新连。
pub fn network_neighborhood_listings(
    place: NetworkNeighborhood,
) -> impl Stream<Item = Result<Vec<NetworkNeighbor>, NetworkMountError>> + Send + 'static {
    stream::once(list_network_neighborhood(place.clone())).flat_map(move |first| {
        let updates = match first {
            Ok(_) => {
                let place = place.clone();
                neighborhood_changes(place.clone())
                    .then(move |()| list_network_neighborhood(place.clone()))
                    .boxed()
            }
            Err(_) => stream::empty().boxed(),
        };
        stream::once(async { first }).chain(updates)
    })
}

/// GVfs 报这处有变化时发一个 `()`，一阵变化只发一次。监视接上之前的变化看不到，所以接上后
/// 先发一个。电脑的共享列表 GVfs 不报变化，只有第一次。
fn neighborhood_changes(place: NetworkNeighborhood) -> impl Stream<Item = ()> + Send + 'static {
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let connected = run_on_gio_thread(move |_| async move {
        let monitor = match gio::File::for_uri(&place.uri)
            .monitor_directory(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
        {
            Ok(monitor) => monitor,
            Err(error) => {
                tracing::debug!(%error, uri = place.uri, "network neighborhood is not watched");
                return;
            }
        };
        let changed = sender.clone();
        monitor.connect_changed(move |_, _, _, _| {
            let _ = changed.send(());
        });
        let _ = sender.send(());
        // 监视器只能在 GIO 线程上用：留在这里，等流被丢弃（接收端关闭）再取消。
        MainContext::ref_thread_default().spawn_local(async move {
            sender.closed().await;
            monitor.cancel();
        });
    });
    let changes = stream::once(connected)
        .filter_map(|_| async { None::<()> })
        .chain(stream::poll_fn(move |context| receiver.poll_recv(context)))
        .boxed();
    stream::unfold(changes, |mut changes| async move {
        changes.next().await?;
        while let Ok(Some(())) = tokio::time::timeout(CHANGE_SETTLE, changes.next()).await {}
        Some(((), changes))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NetworkProtocol;

    #[test]
    fn only_addresses_that_list_computers_or_shares_are_neighborhoods() {
        for (text, uri) in [
            ("smb://NAS", "smb://nas/"),
            ("smb://nas/", "smb://nas/"),
            ("smb://ym@nas.local:445", "smb://nas.local:445/"),
            ("smb://", "smb:///"),
            ("network:///", "network:///"),
            ("wsdd:///", "wsdd:///"),
            ("dns-sd://local/", "dns-sd://local/"),
        ] {
            assert_eq!(
                NetworkNeighborhood::parse(text).map(|place| place.uri),
                Some(uri.to_owned()),
                "{text}"
            );
        }
        for text in [
            "smb://nas/photos",
            "smb://ym:secret@nas",
            "sftp://nas",
            "file:///home",
            "/home",
        ] {
            assert_eq!(NetworkNeighborhood::parse(text), None, "{text}");
        }
        assert!(NetworkNeighborhood::parse("network://")
            .unwrap()
            .is_whole_network());
        assert_eq!(
            NetworkNeighborhood::parse("smb://nas").unwrap().host(),
            Some("nas".to_owned())
        );
        assert_eq!(NetworkNeighborhood::whole_network().host(), None);
    }

    #[test]
    fn a_share_opens_and_a_computer_is_browsed() {
        assert!(matches!(
            NetworkTarget::parse("smb://nas/photos"),
            Ok(NetworkTarget::Location(location)) if location.protocol == NetworkProtocol::Smb
        ));
        assert!(matches!(
            NetworkTarget::parse("sftp://nas.local:22/"),
            Ok(NetworkTarget::Location(_))
        ));
        assert!(matches!(
            NetworkTarget::parse("smb://nas/"),
            Ok(NetworkTarget::Neighborhood(place)) if place.host().as_deref() == Some("nas")
        ));
        // 认不出时说的是当网络位置的原因。
        assert!(matches!(
            NetworkTarget::parse("afp://mac/share"),
            Err(NetworkMountError::InvalidUri { message, .. }) if message.contains("afp")
        ));
    }
}
