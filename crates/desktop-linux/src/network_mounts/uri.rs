use super::{InvalidNetworkAddress, NetworkMountError};
use crate::gvfs_paths::percent_decode;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct NetworkUriParts {
    pub(super) scheme: String,
    pub(super) host: String,
    pub(super) path: String,
    pub(super) path_segments: Vec<String>,
    pub(super) has_password: bool,
    userinfo: Option<String>,
}

impl NetworkUriParts {
    pub(super) fn canonical_scheme(&self) -> &str {
        match self.scheme.as_str() {
            "http" => "dav",
            "https" => "davs",
            scheme => scheme,
        }
    }

    pub(super) fn to_uri(&self, scheme: &str) -> String {
        self.to_uri_with_encoded_userinfo(scheme, self.userinfo.as_deref())
    }

    pub(super) fn to_uri_with_username(&self, scheme: &str, username: Option<&str>) -> String {
        self.to_uri_with_encoded_userinfo(
            scheme,
            username
                .map(str::trim)
                .filter(|username| !username.is_empty())
                .map(percent_encode_userinfo)
                .as_deref(),
        )
    }

    pub(super) fn uri_without_username(&self, scheme: &str) -> String {
        self.uri_with_authority(scheme, &self.host)
    }

    pub(super) fn username(&self) -> Option<String> {
        self.userinfo
            .as_deref()
            .map(|userinfo| {
                userinfo
                    .split_once(':')
                    .map_or(userinfo, |(username, _)| username)
            })
            .filter(|username| !username.is_empty())
            .map(percent_decode)
    }

    /// 用户名也要一样：没写用户名的地址，在别人用账号挂的那个挂载里取不到本地路径。
    pub(super) fn is_on_the_same_server(&self, mount: &Self) -> bool {
        self.canonical_scheme() == mount.canonical_scheme()
            && self.host == mount.host
            && self.username() == mount.username()
    }

    /// GVfs 把共享名报成小写，中文和空格写成百分号编码；用户打的多半是原样。
    pub(super) fn names_the_same_share(&self, mount: &Self) -> bool {
        match (self.path_segments.first(), mount.path_segments.first()) {
            (Some(share), Some(mounted_share)) => {
                percent_decode(share).to_lowercase() == percent_decode(mounted_share).to_lowercase()
            }
            _ => false,
        }
    }

    /// 路径在 `mount` 的里面，或者就是它。
    pub(super) fn is_inside(&self, mount: &Self) -> bool {
        let mut segments = self.path_segments.iter();
        mount.path_segments.iter().all(|outer| {
            let inner = segments.next();
            inner.is_some_and(|inner| percent_decode(inner) == percent_decode(outer))
        })
    }

    fn to_uri_with_encoded_userinfo(&self, scheme: &str, userinfo: Option<&str>) -> String {
        let authority = match userinfo {
            Some(userinfo) => format!("{userinfo}@{}", self.host),
            None => self.host.clone(),
        };
        self.uri_with_authority(scheme, &authority)
    }

    fn uri_with_authority(&self, scheme: &str, authority: &str) -> String {
        let path = self.path.trim_end_matches('/');
        if path.is_empty() {
            format!("{scheme}://{authority}")
        } else {
            format!("{scheme}://{authority}{path}")
        }
    }
}

pub(super) fn parse_network_uri(uri: &str) -> Result<NetworkUriParts, NetworkMountError> {
    let uri = uri.trim();
    let (scheme, rest) = uri
        .split_once("://")
        .ok_or_else(|| NetworkMountError::InvalidUri {
            uri: uri.to_owned(),
            reason: InvalidNetworkAddress::NoScheme,
        })?;
    let scheme = scheme.to_ascii_lowercase();
    let (authority, path) = rest
        .split_once('/')
        .map_or((rest, ""), |(authority, path)| (authority, path));
    let (userinfo, host) = authority
        .rsplit_once('@')
        .map_or((None, authority), |(userinfo, host)| (Some(userinfo), host));
    let has_password = userinfo.is_some_and(|userinfo| userinfo.contains(':'));
    let path = format!("/{path}");
    let path_segments = path
        .split('/')
        .filter(|segment| !segment.is_empty())
        .map(ToOwned::to_owned)
        .collect::<Vec<_>>();

    Ok(NetworkUriParts {
        scheme,
        host: host.to_ascii_lowercase(),
        path,
        path_segments,
        has_password,
        userinfo: userinfo.map(ToOwned::to_owned),
    })
}

fn percent_encode_userinfo(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        match *byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                output.push(*byte as char)
            }
            _ => output.push_str(&format!("%{byte:02X}")),
        }
    }
    output
}
